//! Vigía de los archivos abiertos en el lector de markdown.
//!
//! Un solo `notify::RecommendedWatcher` (inotify, sin sondeo) para todo el
//! proceso. Se vigila el **directorio** de cada archivo y no el archivo: quien
//! guarda reemplazando (escribir a un temporal y `rename` encima, como hacen
//! muchos editores) deja huérfano un watch sobre el inodo viejo, y el del
//! directorio sigue viendo el nombre.
//!
//! Los eventos se agrupan: una ráfaga (truncar + escribir + cerrar) dispara un
//! solo aviso tras `ESPERA`, con todas las rutas tocadas. El watcher se suelta
//! —y con él su hilo— cuando no queda ningún archivo vigilado.

use notify::event::{AccessKind, AccessMode, ModifyKind};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Cuánto se espera a que termine una ráfaga de escrituras antes de releer.
const ESPERA: Duration = Duration::from_millis(120);

type Aviso = Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>;

pub struct Vigia {
    watcher: Option<notify::RecommendedWatcher>,
    /// Archivos que interesan; el callback filtra con esto.
    archivos: Arc<Mutex<HashSet<PathBuf>>>,
    /// Directorio vigilado → cuántos archivos abiertos viven en él.
    dirs: HashMap<PathBuf, usize>,
    aviso: Aviso,
}

impl Vigia {
    /// `aviso` recibe, desde otro hilo, las rutas que cambiaron.
    pub fn new(aviso: impl Fn(Vec<PathBuf>) + Send + Sync + 'static) -> Self {
        Self {
            watcher: None,
            archivos: Arc::new(Mutex::new(HashSet::new())),
            dirs: HashMap::new(),
            aviso: Arc::new(aviso),
        }
    }

    /// Empieza a vigilar `ruta` (absoluta y canónica).
    pub fn vigilar(&mut self, ruta: &Path) -> notify::Result<()> {
        let Some(dir) = ruta.parent().map(Path::to_path_buf) else {
            return Ok(());
        };
        if !self.archivos.lock().unwrap().insert(ruta.to_path_buf()) {
            return Ok(()); // ya vigilado
        }
        if self.watcher.is_none() {
            self.watcher = Some(self.crear_watcher()?);
        }
        let n = self.dirs.entry(dir.clone()).or_insert(0);
        *n += 1;
        if *n == 1
            && let Some(w) = self.watcher.as_mut()
            && let Err(e) = w.watch(&dir, RecursiveMode::NonRecursive)
        {
            self.dirs.remove(&dir);
            self.archivos.lock().unwrap().remove(ruta);
            if self.dirs.is_empty() {
                self.watcher = None;
            }
            return Err(e);
        }
        Ok(())
    }

    /// Deja de vigilar `ruta`. Sin archivos, suelta el watcher.
    pub fn soltar(&mut self, ruta: &Path) {
        if !self.archivos.lock().unwrap().remove(ruta) {
            return;
        }
        if let Some(dir) = ruta.parent()
            && let Some(n) = self.dirs.get_mut(dir)
        {
            *n -= 1;
            if *n == 0 {
                self.dirs.remove(dir);
                if let Some(w) = self.watcher.as_mut() {
                    let _ = w.unwatch(dir);
                }
            }
        }
        if self.dirs.is_empty() {
            self.watcher = None;
        }
    }

    fn crear_watcher(&self) -> notify::Result<notify::RecommendedWatcher> {
        let archivos = self.archivos.clone();
        let aviso = self.aviso.clone();
        let pendientes: Arc<Mutex<HashSet<PathBuf>>> = Arc::new(Mutex::new(HashSet::new()));
        notify::recommended_watcher(move |res: notify::Result<Event>| {
            let Ok(ev) = res else { return };
            if !es_relevante(&ev.kind) {
                return;
            }
            let tocados: Vec<PathBuf> = {
                let archivos = archivos.lock().unwrap();
                ev.paths
                    .into_iter()
                    .filter(|p| archivos.contains(p))
                    .collect()
            };
            if tocados.is_empty() {
                return;
            }
            let mut pend = pendientes.lock().unwrap();
            let arrancar = pend.is_empty();
            pend.extend(tocados);
            if arrancar {
                // Primer evento de la ráfaga: un hilo efímero espera a que
                // termine y avisa una sola vez.
                let pendientes = pendientes.clone();
                let aviso = aviso.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(ESPERA);
                    let rutas: Vec<PathBuf> = pendientes.lock().unwrap().drain().collect();
                    if !rutas.is_empty() {
                        aviso(rutas);
                    }
                });
            }
        })
    }
}

/// ¿Este evento puede haber cambiado el contenido del archivo?
///
/// Fuera los `Access` de apertura: inotify los emite también cuando el propio
/// lector abre el archivo para releerlo, y tomarlos por cambios sería un bucle
/// (releer → evento → releer). Fuera también los cambios solo de metadatos
/// (`touch`, permisos): el contenido no cambió.
pub fn es_relevante(kind: &EventKind) -> bool {
    match kind {
        EventKind::Create(_) | EventKind::Remove(_) => true,
        EventKind::Modify(ModifyKind::Metadata(_)) => false,
        EventKind::Modify(_) => true,
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Access(_) | EventKind::Any | EventKind::Other => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, DataChange, MetadataKind, RenameMode};

    #[test]
    fn escrituras_y_reemplazos_cuentan() {
        assert!(es_relevante(&EventKind::Modify(ModifyKind::Data(
            DataChange::Any
        ))));
        assert!(es_relevante(&EventKind::Modify(ModifyKind::Name(
            RenameMode::To
        ))));
        assert!(es_relevante(&EventKind::Create(CreateKind::File)));
        assert!(es_relevante(&EventKind::Access(AccessKind::Close(
            AccessMode::Write
        ))));
        assert!(es_relevante(&EventKind::Remove(
            notify::event::RemoveKind::File
        )));
    }

    #[test]
    fn abrir_para_leer_y_touch_no_cuentan() {
        assert!(!es_relevante(&EventKind::Access(AccessKind::Open(
            AccessMode::Any
        ))));
        assert!(!es_relevante(&EventKind::Access(AccessKind::Close(
            AccessMode::Read
        ))));
        assert!(!es_relevante(&EventKind::Modify(ModifyKind::Metadata(
            MetadataKind::Any
        ))));
    }

    /// Integración real con inotify en un directorio temporal: escribir el
    /// archivo vigilado avisa; escribir otro del mismo directorio, no.
    #[test]
    fn avisa_solo_del_archivo_vigilado() {
        let dir = std::env::temp_dir().join(format!("omniclip-vigia-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let ruta = dir.join("a.md");
        let otro = dir.join("b.md");
        std::fs::write(&ruta, "uno").unwrap();

        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let mut vigia = Vigia::new(move |rutas| {
            let _ = tx.lock().unwrap().send(rutas);
        });
        vigia.vigilar(&ruta).unwrap();

        std::fs::write(&otro, "x").unwrap();
        std::fs::write(&ruta, "dos").unwrap();
        let rutas = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(rutas, vec![ruta.clone()]);

        vigia.soltar(&ruta);
        assert!(vigia.watcher.is_none());
        std::fs::write(&ruta, "tres").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
