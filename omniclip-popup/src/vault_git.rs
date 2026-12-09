//! Time-machine local del vault vía `git2`.
//!
//! - Init silencioso de `{vault}/.git` si no existe.
//! - Commit atómico por cada save de nota (debe llamarse en thread aparte,
//!   nunca en el render loop).
//! - API de lectura para `log` y `show` por archivo.
//! - Restaurar una versión vieja → devuelve el contenido al llamador.
//!
//! Autor fijo: `OmniClip <omniclip@local>`. Evita pedirle al usuario setear
//! su git config global para que esto funcione.

use git2::{IndexAddOption, ObjectType, Repository, RepositoryInitOptions, Signature, Sort, Time};
use std::path::{Path, PathBuf};

const AUTHOR_NAME: &str = "OmniClip";
const AUTHOR_EMAIL: &str = "omniclip@local";

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub sha: String,
    pub short_sha: String,
    pub timestamp: i64, // unix secs
    pub message: String,
}

/// Abre el repo del vault, creándolo si no existe. Si el vault ya tenía un
/// `.git` con remote configurado, abortamos y devolvemos None — no queremos
/// pisar el repo real del usuario.
pub fn ensure_repo(vault: &Path) -> Option<Repository> {
    let git_dir = vault.join(".git");

    if git_dir.exists() {
        let repo = Repository::open(vault).ok()?;
        // Si hay remotes, probablemente el usuario usa este vault como un
        // repo "de verdad". No lo contaminamos con nuestros commits.
        let remotes = repo.remotes().ok()?;
        if !remotes.is_empty() {
            tracing::info!(
                "vault_git: el vault tiene remotes configurados; time-machine deshabilitado"
            );
            return None;
        }
        Some(repo)
    } else {
        let mut opts = RepositoryInitOptions::new();
        opts.initial_head("main");
        opts.no_reinit(true);
        let repo = Repository::init_opts(vault, &opts).ok()?;
        // .gitignore mínimo para no trackear archivos raros que meta el SO.
        let gitignore_path = vault.join(".gitignore");
        if !gitignore_path.exists() {
            let _ = std::fs::write(&gitignore_path, b".DS_Store\nThumbs.db\n*.swp\n*.tmp\n");
        }
        tracing::info!("vault_git: repo inicializado en {}", git_dir.display());
        Some(repo)
    }
}

/// Commitea la versión actual de `relative_path` dentro del vault.
/// Debe llamarse desde un thread; `git2` es sincrónico.
pub fn commit_note(vault: &Path, relative_path: &Path, message: &str) -> Result<(), String> {
    let repo = match ensure_repo(vault) {
        Some(r) => r,
        None => return Ok(()), // usuario con remote; silent skip
    };

    let sig = Signature::now(AUTHOR_NAME, AUTHOR_EMAIL).map_err(|e| format!("signature: {e}"))?;

    let mut index = repo.index().map_err(|e| format!("index: {e}"))?;
    // Sólo añadimos la nota modificada (no `git add -A` — evita commitear
    // todo el vault en cada save y mantener los commits atómicos por-nota).
    index
        .add_all([relative_path].iter(), IndexAddOption::DEFAULT, None)
        .map_err(|e| format!("index.add_all: {e}"))?;
    index.write().map_err(|e| format!("index.write: {e}"))?;

    let tree_id = index.write_tree().map_err(|e| format!("write_tree: {e}"))?;
    let tree = repo
        .find_tree(tree_id)
        .map_err(|e| format!("find_tree: {e}"))?;

    // Parent: HEAD si existe; None en el commit inicial.
    let parent_commit = repo
        .head()
        .ok()
        .and_then(|h| h.target())
        .and_then(|oid| repo.find_commit(oid).ok());

    let parents: Vec<&git2::Commit> = parent_commit.iter().collect();

    // Si no hay cambios respecto al parent, no commiteamos (evita ruido).
    if let Some(parent) = &parent_commit {
        if parent.tree_id() == tree_id {
            return Ok(());
        }
    }

    repo.commit(Some("HEAD"), &sig, &sig, message, &tree, parents.as_slice())
        .map_err(|e| format!("commit: {e}"))?;

    Ok(())
}

/// Historial (más reciente primero) de `relative_path`. Máx `limit` entradas.
pub fn history(vault: &Path, relative_path: &Path, limit: usize) -> Vec<HistoryEntry> {
    let Some(repo) = ensure_repo(vault) else {
        return Vec::new();
    };
    let Ok(mut revwalk) = repo.revwalk() else {
        return Vec::new();
    };
    if revwalk.push_head().is_err() {
        return Vec::new();
    }
    let _ = revwalk.set_sorting(Sort::TIME);

    let mut out = Vec::new();
    for oid in revwalk.flatten() {
        let Ok(commit) = repo.find_commit(oid) else {
            continue;
        };
        // ¿Este commit tocó el archivo?
        if !commit_touches_path(&repo, &commit, relative_path) {
            continue;
        }
        let sha = oid.to_string();
        let short_sha = sha.chars().take(7).collect();
        out.push(HistoryEntry {
            sha,
            short_sha,
            timestamp: commit.time().seconds(),
            message: commit.message().unwrap_or("").trim().to_string(),
        });
        if out.len() >= limit {
            break;
        }
    }
    out
}

fn commit_touches_path(repo: &Repository, commit: &git2::Commit, rel: &Path) -> bool {
    let tree = match commit.tree() {
        Ok(t) => t,
        Err(_) => return false,
    };
    let parent_tree = commit.parents().next().and_then(|p| p.tree().ok());

    // Commit inicial: si el archivo está en el tree, cuenta como "creación".
    let Ok(diff) = repo.diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), None) else {
        return false;
    };
    let mut found = false;
    let _ = diff.foreach(
        &mut |delta, _| {
            let old_matches = delta.old_file().path() == Some(rel);
            let new_matches = delta.new_file().path() == Some(rel);
            if old_matches || new_matches {
                found = true;
                return false; // abort walk
            }
            true
        },
        None,
        None,
        None,
    );
    found
}

/// Lee el contenido de `relative_path` tal como estaba en el commit `sha`.
pub fn show_at(vault: &Path, relative_path: &Path, sha: &str) -> Option<String> {
    let repo = ensure_repo(vault)?;
    let oid = git2::Oid::from_str(sha).ok()?;
    let commit = repo.find_commit(oid).ok()?;
    let tree = commit.tree().ok()?;
    let entry = tree.get_path(relative_path).ok()?;
    let obj = entry.to_object(&repo).ok()?;
    let blob = obj.peel_to_blob().ok()?;
    let content = std::str::from_utf8(blob.content()).ok()?.to_string();
    Some(content)
}

/// Azúcar: `HistoryEntry::timestamp` → "hace X minutos" style en español.
pub fn human_time_ago(ts: i64) -> String {
    let now = chrono::Utc::now().timestamp();
    let delta = now - ts;
    if delta < 60 {
        format!("hace {}s", delta.max(0))
    } else if delta < 3600 {
        format!("hace {}m", delta / 60)
    } else if delta < 86400 {
        format!("hace {}h", delta / 3600)
    } else if delta < 86400 * 30 {
        format!("hace {}d", delta / 86400)
    } else {
        let dt = chrono::DateTime::<chrono::Utc>::from_timestamp(ts, 0).unwrap_or_default();
        dt.format("%Y-%m-%d").to_string()
    }
}

/// Wrapper ergónomico: computa `relative_path` a partir del absoluto y del
/// vault root. Devuelve None si no es descendiente.
pub fn relative_in_vault(vault: &Path, absolute: &Path) -> Option<PathBuf> {
    absolute.strip_prefix(vault).ok().map(|p| p.to_path_buf())
}
