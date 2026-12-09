//! [omniclip] Ritmo de frames al refresco del monitor (frame callbacks de Wayland).
//!
//! El temporizador de `FrameScheduler2` decide *cuándo* hace falta un frame (egui pide
//! "repinta ya" o "repinta dentro de X"), pero no sabe nada del refresco real del monitor: un
//! reloj propio de ~16,7 ms se desfasa del vblank y produce frames dobles y perdidos (judder),
//! aunque cada frame cueste 1 ms. Aquí el reloj es el compositor: tras presentar un frame se
//! pide `wl_surface.frame()` y el siguiente frame solo se dibuja cuando llega ese callback.
//!
//! Máquina de estados (solo hilo principal, sin atomics):
//!
//! - **Reposo** (`pendiente_desde == None`): no hay callback pedido. Si vence una petición de
//!   repintado se dibuja en el acto (latencia mínima tras estar quieto) y se pide callback.
//! - **Esperando callback**: una petición que vence ahora solo se anota (`pedido`); se dibuja al
//!   llegar el callback, alineada al refresco. Si el callback llega y nadie pidió nada, se vuelve
//!   a reposo y no se pide otro: en reposo el proceso no se despierta.
//! - **Respaldo**: si un callback no llega en `RESPALDO` (compositor que no lo manda, superficie
//!   que dejó de verse) y hay una petición, se dibuja igual para no congelar la ventana.
//!   No hay temporizador de respaldo: solo se evalúa cuando llega una petición, así que una
//!   ventana oculta que no pide nada no gasta nada.

use std::time::Duration;
use std::time::Instant;

/// Tiempo sin callback a partir del cual una petición se dibuja igual.
pub(crate) const RESPALDO: Duration = Duration::from_millis(500);

/// Qué hacer con un evento del ritmo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Accion {
    /// Dibujar ahora (y pedir el siguiente callback antes de presentar).
    Dibujar(Origen),
    /// No dibujar: o se espera al callback, o no hay nada que hacer.
    Nada,
}

/// De dónde salió un frame dibujado (para la instrumentación).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origen {
    /// Desde reposo: primera petición tras estar quieto.
    Reposo,
    /// Al llegar el frame callback del compositor (alineado al refresco).
    Callback,
    /// El callback no llegó en `RESPALDO`.
    Respaldo,
    /// Superficie sin ritmo vsync (el popup): frame por el temporizador de repintado.
    Temporizador,
}

impl Origen {
    pub(crate) fn nombre(self) -> &'static str {
        match self {
            Origen::Reposo => "reposo",
            Origen::Callback => "callback",
            Origen::Respaldo => "respaldo",
            Origen::Temporizador => "temporizador",
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct RitmoVsync {
    /// Desde cuándo hay un frame callback pedido y sin llegar.
    pendiente_desde: Option<Instant>,
    /// Alguien pidió repintar mientras se esperaba el callback.
    pedido: bool,
}

impl RitmoVsync {
    /// Venció una petición de repintado (temporizador de egui, `request_frame`, configure).
    pub(crate) fn al_vencer(&mut self, ahora: Instant) -> Accion {
        match self.pendiente_desde {
            None => Accion::Dibujar(Origen::Reposo),
            Some(desde) if ahora.saturating_duration_since(desde) >= RESPALDO => {
                Accion::Dibujar(Origen::Respaldo)
            }
            Some(_) => {
                self.pedido = true;
                Accion::Nada
            }
        }
    }

    /// Llegó el frame callback del compositor.
    pub(crate) fn al_callback(&mut self) -> Accion {
        self.pendiente_desde = None;
        if std::mem::take(&mut self.pedido) {
            Accion::Dibujar(Origen::Callback)
        } else {
            Accion::Nada
        }
    }

    /// Se presentó un frame con un callback pedido justo antes. Las peticiones anteriores
    /// quedan satisfechas por este frame; las que egui haga durante o después llegan como
    /// `al_vencer` y esperan al callback.
    pub(crate) fn presentado(&mut self, ahora: Instant) {
        self.pendiente_desde = Some(ahora);
        self.pedido = false;
    }

    /// Olvida el callback pendiente (p. ej. la ventana sale de `suspended`: el compositor pudo
    /// no mandarlo nunca). Lo pedido se conserva.
    pub(crate) fn olvidar_callback(&mut self) {
        self.pendiente_desde = None;
    }

    #[cfg(test)]
    fn esperando(&self) -> bool {
        self.pendiente_desde.is_some()
    }
}

/// `OMNICLIP_FRAMES=1`: registra a stderr cada frame presentado y un resumen por ráfaga.
pub(crate) fn instrumentacion_activa() -> bool {
    static ACTIVA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ACTIVA.get_or_init(|| {
        std::env::var_os("OMNICLIP_FRAMES").is_some_and(|v| !v.is_empty() && v != "0")
    })
}

/// Estadística de una ráfaga de frames (de reposo a reposo).
#[derive(Debug, Default)]
pub(crate) struct Medidor {
    ultimo: Option<Instant>,
    intervalos_ms: Vec<f32>,
    por_callback: u32,
    otros: u32,
}

/// Una ráfaga se da por cerrada si pasa esto sin frames.
const FIN_RAFAGA: Duration = Duration::from_millis(250);

impl Medidor {
    /// Anota un frame presentado. Devuelve el intervalo con el anterior (ms) si son de la misma
    /// ráfaga, y el resumen de la ráfaga anterior si esta empieza una nueva.
    pub(crate) fn frame(
        &mut self,
        ahora: Instant,
        origen: Origen,
    ) -> (Option<f32>, Option<String>) {
        let mut resumen = None;
        let intervalo = match self.ultimo {
            Some(u) if ahora.saturating_duration_since(u) < FIN_RAFAGA => {
                let ms = ahora.saturating_duration_since(u).as_secs_f32() * 1000.0;
                self.intervalos_ms.push(ms);
                Some(ms)
            }
            _ => {
                resumen = self.cerrar();
                None
            }
        };
        if origen == Origen::Callback {
            self.por_callback += 1;
        } else {
            self.otros += 1;
        }
        self.ultimo = Some(ahora);
        (intervalo, resumen)
    }

    /// Resumen de la ráfaga en curso (y la reinicia). `None` si no hubo intervalos.
    pub(crate) fn cerrar(&mut self) -> Option<String> {
        let iv = std::mem::take(&mut self.intervalos_ms);
        let (cb, otros) = (self.por_callback, self.otros);
        self.por_callback = 0;
        self.otros = 0;
        if iv.is_empty() {
            return None;
        }
        let n = iv.len() as f32;
        let media = iv.iter().sum::<f32>() / n;
        let desv = (iv.iter().map(|x| (x - media).powi(2)).sum::<f32>() / n).sqrt();
        let max = iv.iter().cloned().fold(0.0f32, f32::max);
        // "lentos": intervalos de más de 1,5 refrescos de la media (frame perdido)
        let lentos = iv.iter().filter(|&&x| x > media * 1.5).count();
        Some(format!(
            "ráfaga: {} frames ({} por callback, {} otros) · intervalo medio {:.2} ms · desv {:.2} ms · máx {:.2} ms · {} lentos (>1,5× media)",
            iv.len() + 1,
            cb,
            otros,
            media,
            desv,
            max,
            lentos
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }

    #[test]
    fn desde_reposo_se_dibuja_en_el_acto() {
        let mut r = RitmoVsync::default();
        assert_eq!(r.al_vencer(t0()), Accion::Dibujar(Origen::Reposo));
    }

    #[test]
    fn en_reposo_un_callback_sin_peticion_no_dibuja_ni_agenda() {
        let mut r = RitmoVsync::default();
        let t = t0();
        r.presentado(t);
        assert!(r.esperando());
        // llega el callback y nadie pidió nada: reposo, sin pedir otro
        assert_eq!(r.al_callback(), Accion::Nada);
        assert!(!r.esperando());
        // un callback suelto (tardío) tampoco dibuja
        assert_eq!(r.al_callback(), Accion::Nada);
    }

    #[test]
    fn animacion_dibuja_solo_en_callbacks_y_vuelve_a_reposo() {
        let mut r = RitmoVsync::default();
        let mut t = t0();
        // reposo -> primer frame inmediato
        assert_eq!(r.al_vencer(t), Accion::Dibujar(Origen::Reposo));
        r.presentado(t);
        for _ in 0..10 {
            // egui pide otro frame durante la animación: se espera al callback
            t += Duration::from_millis(1);
            assert_eq!(r.al_vencer(t), Accion::Nada);
            // varias peticiones en el mismo refresco se funden en un frame
            assert_eq!(r.al_vencer(t), Accion::Nada);
            t += Duration::from_micros(15_600);
            assert_eq!(r.al_callback(), Accion::Dibujar(Origen::Callback));
            r.presentado(t);
        }
        // fin de la animación: el último callback no dibuja y queda en reposo
        assert_eq!(r.al_callback(), Accion::Nada);
        assert!(!r.esperando());
        // y la siguiente petición vuelve a ser inmediata
        assert_eq!(
            r.al_vencer(t + RESPALDO * 4),
            Accion::Dibujar(Origen::Reposo)
        );
    }

    #[test]
    fn presentar_satisface_las_peticiones_previas() {
        let mut r = RitmoVsync::default();
        let t = t0();
        r.presentado(t);
        assert_eq!(r.al_vencer(t), Accion::Nada); // pedido
        assert_eq!(r.al_callback(), Accion::Dibujar(Origen::Callback));
        r.presentado(t); // ese frame cubre lo pedido
        assert_eq!(r.al_callback(), Accion::Nada);
    }

    #[test]
    fn sin_callback_en_respaldo_se_dibuja_igual() {
        let mut r = RitmoVsync::default();
        let t = t0();
        r.presentado(t);
        assert_eq!(r.al_vencer(t + RESPALDO / 2), Accion::Nada);
        assert_eq!(r.al_vencer(t + RESPALDO), Accion::Dibujar(Origen::Respaldo));
    }

    #[test]
    fn olvidar_callback_vuelve_a_reposo_sin_perder_lo_pedido() {
        let mut r = RitmoVsync::default();
        let t = t0();
        r.presentado(t);
        assert_eq!(r.al_vencer(t), Accion::Nada);
        r.olvidar_callback();
        assert_eq!(r.al_vencer(t), Accion::Dibujar(Origen::Reposo));
    }

    #[test]
    fn medidor_resume_una_rafaga() {
        let mut m = Medidor::default();
        let mut t = t0();
        assert_eq!(m.frame(t, Origen::Reposo), (None, None));
        for _ in 0..4 {
            t += Duration::from_micros(16_667);
            let (iv, res) = m.frame(t, Origen::Callback);
            assert!((iv.unwrap() - 16.667).abs() < 0.01);
            assert!(res.is_none());
        }
        // pausa larga: empieza otra ráfaga y sale el resumen de la anterior
        t += Duration::from_secs(1);
        let (iv, res) = m.frame(t, Origen::Reposo);
        assert!(iv.is_none());
        let res = res.unwrap();
        assert!(res.contains("5 frames"), "{res}");
        assert!(res.contains("4 por callback"), "{res}");
        assert!(res.contains("0 lentos"), "{res}");
    }

    #[test]
    fn medidor_cuenta_frames_perdidos() {
        let mut m = Medidor::default();
        let mut t = t0();
        m.frame(t, Origen::Reposo);
        for ms in [16.7, 16.7, 33.4, 16.7, 16.7] {
            t += Duration::from_secs_f32(ms / 1000.0);
            m.frame(t, Origen::Callback);
        }
        let res = m.cerrar().unwrap();
        assert!(res.contains("1 lentos"), "{res}");
    }
}
