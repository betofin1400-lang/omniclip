use omniclip_shared::{
    config::AppConfig,
    models::{ContentType, ItemSource, OmniItem},
    paths,
};
use rusqlite::{Connection, Result, params};
use tracing::info;
use uuid::Uuid;

/// Storage layer - SQLite para historial de clipboard
pub struct Storage {
    conn: Connection,
    config: AppConfig,
}

impl Storage {
    pub fn new(config: &AppConfig) -> Result<Self> {
        let db_path = paths::db_path();
        info!("Opening database: {:?}", db_path);

        // Crear el archivo con 0600 antes de que SQLite lo abra: si se dejara
        // a `Connection::open`, nacería con el modo del umask y habría una
        // ventana en la que otro usuario local podría leerlo.
        if !db_path.exists() {
            use std::os::unix::fs::OpenOptionsExt;
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&db_path);
        }

        let conn = Connection::open(&db_path)?;

        // Corregir el modo si la base ya existía de una versión anterior, y
        // los sidecars que SQLite haya podido crear.
        let _ = paths::ensure_private_file(&db_path);
        {
            let mut p = db_path.clone().into_os_string();
            p.push("-wal");
            let _ = paths::ensure_private_file(std::path::Path::new(&p));
            let mut p = db_path.clone().into_os_string();
            p.push("-shm");
            let _ = paths::ensure_private_file(std::path::Path::new(&p));
        }

        // Crear tablas si no existen
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS items (
                id TEXT PRIMARY KEY,
                content_type TEXT NOT NULL,
                source TEXT NOT NULL,
                content TEXT NOT NULL,
                file_path TEXT,
                thumbnail TEXT,
                title TEXT NOT NULL,
                tags TEXT NOT NULL,
                created_at TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                usage_count INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_items_created ON items(created_at DESC);
            CREATE INDEX IF NOT EXISTS idx_items_pinned ON items(pinned);
            CREATE INDEX IF NOT EXISTS idx_items_source ON items(source);

            -- FTS5 index externo: no duplica datos, sólo el inverted index.
            -- Un unicode61 remover diacritics hace la búsqueda case+accent
            -- insensitive (útil para 'migración' matchear 'migracion').
            CREATE VIRTUAL TABLE IF NOT EXISTS items_fts USING fts5(
                title,
                content,
                tags,
                content='items',
                content_rowid='rowid',
                tokenize='unicode61 remove_diacritics 2'
            );

            -- Triggers para mantener el índice FTS sincronizado con items.
            CREATE TRIGGER IF NOT EXISTS items_fts_ai AFTER INSERT ON items BEGIN
                INSERT INTO items_fts(rowid, title, content, tags)
                VALUES (new.rowid, new.title, new.content, new.tags);
            END;
            CREATE TRIGGER IF NOT EXISTS items_fts_ad AFTER DELETE ON items BEGIN
                INSERT INTO items_fts(items_fts, rowid, title, content, tags)
                VALUES ('delete', old.rowid, old.title, old.content, old.tags);
            END;
            CREATE TRIGGER IF NOT EXISTS items_fts_au AFTER UPDATE ON items BEGIN
                INSERT INTO items_fts(items_fts, rowid, title, content, tags)
                VALUES ('delete', old.rowid, old.title, old.content, old.tags);
                INSERT INTO items_fts(rowid, title, content, tags)
                VALUES (new.rowid, new.title, new.content, new.tags);
            END;
            ",
        )?;

        // Backfill inicial si el índice está vacío pero la tabla items no.
        // Sólo corre una vez en la vida del db (después de la migración).
        let fts_count: i64 = conn
            .query_row("SELECT count(*) FROM items_fts", [], |r| r.get(0))
            .unwrap_or(0);
        let items_count: i64 = conn
            .query_row("SELECT count(*) FROM items", [], |r| r.get(0))
            .unwrap_or(0);
        if fts_count == 0 && items_count > 0 {
            info!(
                "Backfilling FTS5 index with {} existing items...",
                items_count
            );
            conn.execute(
                "INSERT INTO items_fts(rowid, title, content, tags)
                 SELECT rowid, title, content, tags FROM items",
                [],
            )?;
            info!("FTS5 backfill complete");
        }

        Ok(Self {
            conn,
            config: config.clone(),
        })
    }

    /// Insertar un nuevo item
    pub fn insert(&mut self, item: &OmniItem) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO items
             (id, content_type, source, content, file_path, thumbnail, title, tags, created_at, pinned, usage_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                item.id.to_string(),
                serde_json::to_string(&item.content_type).unwrap_or_default(),
                serde_json::to_string(&item.source).unwrap_or_default(),
                item.content,
                item.file_path,
                item.thumbnail,
                item.title,
                serde_json::to_string(&item.tags).unwrap_or_default(),
                item.created_at.to_rfc3339(),
                if item.pinned { 1 } else { 0 },
                item.usage_count,
            ],
        )?;
        Ok(())
    }

    /// Insertar item. Si ya existe un clip con el mismo contenido, en lugar
    /// de crear un duplicado lo "revive": mueve su `created_at` al ahora e
    /// incrementa `usage_count`. Retorna `true` si se creó uno nuevo,
    /// `false` si se actualizó uno existente.
    pub fn insert_unique(&mut self, item: &OmniItem) -> Result<bool> {
        // Para items de clipboard, si ya existe contenido idéntico movemos
        // el existente al top + usage++. Evita ensuciar el historial al
        // re-copiar el mismo comando SQL, log o token varias veces.
        if item.source == ItemSource::Clipboard {
            let existing_id: Option<String> = self
                .conn
                .query_row(
                    "SELECT id FROM items WHERE source = ?1 AND content = ?2 LIMIT 1",
                    params![
                        serde_json::to_string(&ItemSource::Clipboard).unwrap_or_default(),
                        item.content,
                    ],
                    |row| row.get::<_, String>(0),
                )
                .ok();

            if let Some(id) = existing_id {
                self.conn.execute(
                    "UPDATE items SET created_at = ?1, usage_count = usage_count + 1 WHERE id = ?2",
                    params![item.created_at.to_rfc3339(), id],
                )?;
                return Ok(false);
            }
        }

        // Para vault, verificar por título y file_path
        if item.source == ItemSource::Vault {
            let exists = self.conn.query_row(
                "SELECT COUNT(*) FROM items WHERE source = ?1 AND title = ?2 AND file_path = ?3",
                params![
                    serde_json::to_string(&ItemSource::Vault).unwrap_or_default(),
                    item.title,
                    item.file_path,
                ],
                |row| row.get::<_, i32>(0),
            )?;

            if exists > 0 {
                return Ok(false);
            }
        }

        self.insert(item)?;
        Ok(true)
    }

    /// Obtener todos los items, ordenados por fecha (más reciente primero)
    pub fn get_all(&self) -> Result<Vec<OmniItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, content_type, source, content, file_path, thumbnail, title, tags, created_at, pinned, usage_count
             FROM items ORDER BY pinned DESC, created_at DESC"
        )?;

        let items = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let ct: String = row.get(1)?;
            let src: String = row.get(2)?;

            Ok(OmniItem {
                id: Uuid::parse_str(&id).unwrap_or_else(|_| Uuid::new_v4()),
                content_type: serde_json::from_str(&ct).unwrap_or(ContentType::PlainText),
                source: serde_json::from_str(&src).unwrap_or(ItemSource::Clipboard),
                content: row.get(3)?,
                file_path: row.get(4)?,
                thumbnail: row.get(5)?,
                title: row.get(6)?,
                tags: serde_json::from_str(&row.get::<_, String>(7)?).unwrap_or_default(),
                created_at: chrono::DateTime::parse_from_rfc3339(&row.get::<_, String>(8)?)
                    .map(|dt| dt.with_timezone(&chrono::Utc))
                    .unwrap_or_else(|_| chrono::Utc::now()),
                pinned: row.get::<_, i32>(9)? != 0,
                usage_count: row.get(10)?,
            })
        })?;

        items.collect()
    }

    /// Obtener un item por ID
    pub fn get_by_id(&self, id: &Uuid) -> Result<Option<OmniItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, content_type, source, content, file_path, thumbnail, title, tags, created_at, pinned, usage_count
             FROM items WHERE id = ?1"
        )?;

        let item = stmt.query_row(params![id.to_string()], |row| {
            let id_str: String = row.get(0)?;
            let ct: String = row.get(1)?;
            let src: String = row.get(2)?;

            Ok(OmniItem {
                id: Uuid::parse_str(&id_str).unwrap_or_else(|_| Uuid::new_v4()),
                content_type: serde_json::from_str(&ct).unwrap_or(ContentType::PlainText),
                source: serde_json::from_str(&src).unwrap_or(ItemSource::Clipboard),
                content: row.get(3)?,
                file_path: row.get(4)?,
                thumbnail: row.get(5)?,
                title: row.get(6)?,
                tags: serde_json::from_str(&row.get::<_, String>(7)?).unwrap_or_default(),
                created_at: chrono::DateTime::parse_from_rfc3339(&row.get::<_, String>(8)?)
                    .map(|dt| dt.with_timezone(&chrono::Utc))
                    .unwrap_or_else(|_| chrono::Utc::now()),
                pinned: row.get::<_, i32>(9)? != 0,
                usage_count: row.get(10)?,
            })
        });

        match item {
            Ok(item) => Ok(Some(item)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Incrementar uso de un item
    pub fn increment_usage(&mut self, id: &Uuid) -> Result<()> {
        self.conn.execute(
            "UPDATE items SET usage_count = usage_count + 1 WHERE id = ?1",
            params![id.to_string()],
        )?;
        Ok(())
    }

    /// Toggle pin de un item
    pub fn toggle_pin(&mut self, id: &Uuid) -> Result<bool> {
        let item = self.get_by_id(id)?;
        if let Some(mut item) = item {
            item.pinned = !item.pinned;
            self.conn.execute(
                "UPDATE items SET pinned = ?1 WHERE id = ?2",
                params![if item.pinned { 1 } else { 0 }, id.to_string()],
            )?;
            Ok(item.pinned)
        } else {
            Ok(false)
        }
    }

    /// Eliminar un item del historial
    pub fn delete(&mut self, id: &Uuid) -> Result<()> {
        // Si está pinned, no eliminar (o sí, el usuario decide)
        // Para ahora: permitir delete siempre
        self.conn
            .execute("DELETE FROM items WHERE id = ?1", params![id.to_string()])?;
        Ok(())
    }

    /// Borra todos los items provenientes del vault. Usado al cambiar de
    /// bóveda activa — los blocks del vault saliente se van; el watcher
    /// reescaneará la nueva bóveda y los repoblará.
    ///
    /// Clipboard items quedan intactos (clipboard es global, no per-vault).
    pub fn delete_vault_items(&mut self) -> Result<usize> {
        let vault_source = serde_json::to_string(&ItemSource::Vault).unwrap_or_default();
        let n = self
            .conn
            .execute("DELETE FROM items WHERE source = ?1", params![vault_source])?;
        Ok(n)
    }

    /// La configuración recargada (ReloadConfig): los límites siguientes salen de ella.
    pub fn set_config(&mut self, config: &AppConfig) {
        self.config = config.clone();
    }

    /// Enforce FIFO limits - eliminar items más viejos si exceden el límite.
    /// Texto e imágenes siguen `[clipboard] max_text_items` y `max_images` del config (antes
    /// estaban fijos en 100 y 5 y el config se ignoraba).
    pub fn enforce_limits(&mut self) -> Result<()> {
        let max_text = self.config.clipboard.max_text_items;
        let max_images = self.config.clipboard.max_images;
        let max_large_text = 20;
        let large_text_threshold = 200;

        let image_type = serde_json::to_string(&ContentType::Image).unwrap_or_default();
        let clipboard_source = serde_json::to_string(&ItemSource::Clipboard).unwrap_or_default();

        // 1. Eliminar textos gigantes (>200 chars) que excedan las últimas 20 copias
        // (Excluyendo pinned items y notas del vault)
        self.conn.execute(
            "DELETE FROM items WHERE id IN (
                SELECT id FROM items
                WHERE content_type != ?1 AND source = ?2 AND pinned = 0 AND length(content) > ?3
                ORDER BY created_at DESC
                LIMIT -1 OFFSET ?4
            )",
            params![
                image_type,
                clipboard_source,
                large_text_threshold,
                max_large_text
            ],
        )?;

        // 2. Eliminar texto regular que exceda `max_text_items`
        // (Excluyendo pinned items y notas del vault)
        self.conn.execute(
            "DELETE FROM items WHERE id IN (
                SELECT id FROM items
                WHERE content_type != ?1 AND source = ?2 AND pinned = 0
                ORDER BY created_at DESC
                LIMIT -1 OFFSET ?3
            )",
            params![image_type, clipboard_source, max_text],
        )?;

        // 3. Eliminar imágenes viejas que excedan `max_images`
        // (También borrar archivos del disco)
        let old_images = self.conn.prepare(
            "SELECT id, file_path FROM items
             WHERE content_type = ?1 AND source = ?2 AND pinned = 0
             ORDER BY created_at DESC
             LIMIT -1 OFFSET ?3",
        );

        if let Ok(mut stmt) = old_images {
            let rows = stmt.query_map(params![image_type, clipboard_source, max_images], |row| {
                let id: String = row.get(0)?;
                let path: String = row.get(1)?;
                Ok((id, path))
            });

            if let Ok(rows) = rows {
                for row in rows.flatten() {
                    let (id, path) = row;
                    // Borrar archivo
                    let _ = std::fs::remove_file(&path);
                    // Borrar de DB
                    let _ = self
                        .conn
                        .execute("DELETE FROM items WHERE id = ?1", params![id]);
                }
            }
        }

        Ok(())
    }

    /// Búsqueda unificada: intenta FTS5 primero (prefijo por palabra, AND
    /// entre ellas), si el query saneado queda vacío o FTS falla, cae a
    /// `LIKE`. FTS5 escala a cientos de miles de registros; LIKE hace
    /// table scan que se degrada notoriamente sobre ~5000 clips.
    pub fn search(&self, query: &str) -> Result<Vec<OmniItem>> {
        if query.is_empty() {
            return self.get_all();
        }

        if let Some(fts_query) = fts_sanitize(query) {
            if let Ok(items) = self.search_fts(&fts_query) {
                if !items.is_empty() {
                    return Ok(items);
                }
                // FTS no encontró nada: puede ser que el query tenga
                // patrones que FTS no indexa (símbolos, subcadenas de
                // palabras no-prefijo). Caemos a LIKE para no esconder
                // matches legítimos.
            }
        }

        self.search_like(query)
    }

    /// Búsqueda vía FTS5. Query ya sanitized: palabras entre comillas
    /// dobles con operador `*` de prefijo, unidas por AND.
    fn search_fts(&self, fts_query: &str) -> Result<Vec<OmniItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT i.id, i.content_type, i.source, i.content, i.file_path,
                    i.thumbnail, i.title, i.tags, i.created_at, i.pinned, i.usage_count
             FROM items i
             JOIN items_fts f ON i.rowid = f.rowid
             WHERE items_fts MATCH ?1
             ORDER BY i.pinned DESC, rank, i.usage_count DESC, i.created_at DESC",
        )?;

        let items = stmt.query_map(params![fts_query], |row| {
            let id: String = row.get(0)?;
            let ct: String = row.get(1)?;
            let src: String = row.get(2)?;
            Ok(OmniItem {
                id: Uuid::parse_str(&id).unwrap_or_else(|_| Uuid::new_v4()),
                content_type: serde_json::from_str(&ct).unwrap_or(ContentType::PlainText),
                source: serde_json::from_str(&src).unwrap_or(ItemSource::Clipboard),
                content: row.get(3)?,
                file_path: row.get(4)?,
                thumbnail: row.get(5)?,
                title: row.get(6)?,
                tags: serde_json::from_str(&row.get::<_, String>(7)?).unwrap_or_default(),
                created_at: chrono::DateTime::parse_from_rfc3339(&row.get::<_, String>(8)?)
                    .map(|dt| dt.with_timezone(&chrono::Utc))
                    .unwrap_or_else(|_| chrono::Utc::now()),
                pinned: row.get::<_, i32>(9)? != 0,
                usage_count: row.get(10)?,
            })
        })?;
        items.collect()
    }

    /// Fallback: substring match con LIKE. Lento pero encuentra subcadenas
    /// en medio de palabras, URLs con slashes, símbolos, etc. — donde FTS5
    /// no puede ayudar.
    fn search_like(&self, query: &str) -> Result<Vec<OmniItem>> {
        let pattern = format!("%{query}%");
        let mut stmt = self.conn.prepare(
            "SELECT id, content_type, source, content, file_path, thumbnail, title, tags, created_at, pinned, usage_count
             FROM items
             WHERE title LIKE ?1 OR content LIKE ?1 OR tags LIKE ?1
             ORDER BY pinned DESC, usage_count DESC, created_at DESC"
        )?;

        let items = stmt.query_map(params![pattern], |row| {
            let id: String = row.get(0)?;
            let ct: String = row.get(1)?;
            let src: String = row.get(2)?;

            Ok(OmniItem {
                id: Uuid::parse_str(&id).unwrap_or_else(|_| Uuid::new_v4()),
                content_type: serde_json::from_str(&ct).unwrap_or(ContentType::PlainText),
                source: serde_json::from_str(&src).unwrap_or(ItemSource::Clipboard),
                content: row.get(3)?,
                file_path: row.get(4)?,
                thumbnail: row.get(5)?,
                title: row.get(6)?,
                tags: serde_json::from_str(&row.get::<_, String>(7)?).unwrap_or_default(),
                created_at: chrono::DateTime::parse_from_rfc3339(&row.get::<_, String>(8)?)
                    .map(|dt| dt.with_timezone(&chrono::Utc))
                    .unwrap_or_else(|_| chrono::Utc::now()),
                pinned: row.get::<_, i32>(9)? != 0,
                usage_count: row.get(10)?,
            })
        })?;

        items.collect()
    }
}

/// Convierte un query libre del usuario en una expresión FTS5 segura.
/// Reemplaza caracteres no alfanuméricos por espacios, quotea cada palabra
/// y añade `*` para match por prefijo. Devuelve `None` si después de sanear
/// no queda nada que matchear (fuerza fallback a LIKE).
fn fts_sanitize(q: &str) -> Option<String> {
    let cleaned: String = q
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words: Vec<String> = cleaned
        .split_whitespace()
        // FTS5 no acepta tokens de 1 char útiles; evita ruido.
        .filter(|w| w.chars().count() >= 2)
        .map(|w| format!("\"{w}\"*"))
        .collect();
    if words.is_empty() {
        None
    } else {
        Some(words.join(" AND "))
    }
}
