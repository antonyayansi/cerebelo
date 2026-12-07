use super::{ignored_directory, read_note_text};
use crate::frontmatter;
use crate::synapses::{self, CatalogNote};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub id: String,
    pub folder: String,
    pub title: String,
    pub preview: String,
    pub modified_at: u64,
    pub tags: Vec<String>,
    pub priority: Option<String>,
    pub status: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub frontmatter_valid: bool,
    pub snippet: String,
}

pub fn sync(workspace: &Path) -> Result<(), String> {
    let conn = open(workspace)?;
    let mut seen = HashSet::new();
    let mut changed = Vec::new();
    walk_notes(workspace, workspace, &mut |id, path, modified_at| {
        seen.insert(id.clone());
        let stored: Option<i64> = conn
            .query_row(
                "SELECT modified_at FROM notes WHERE path = ?1",
                [&id],
                |row| row.get(0),
            )
            .ok();
        if stored != Some(modified_at as i64) {
            upsert_path(&conn, workspace, &id, path, modified_at)?;
            changed.push(id);
        }
        Ok(())
    })?;
    let existing = conn
        .prepare("SELECT path FROM notes")
        .map_err(sql_error)?
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(sql_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql_error)?;
    for path in existing {
        if !seen.contains(&path) {
            remove_path(&conn, &path)?;
        }
    }
    refresh_wikilinks(&conn, workspace, &changed)?;
    Ok(())
}

pub fn upsert_note(workspace: &Path, id: &str) -> Result<(), String> {
    let conn = open(workspace)?;
    let path = workspace.join(id);
    let modified_at = modified_secs(&path).unwrap_or(0);
    upsert_path(&conn, workspace, id, &path, modified_at)
}

pub fn remove_note(workspace: &Path, id: &str) -> Result<(), String> {
    let conn = open(workspace)?;
    remove_path(&conn, id)
}

pub fn rebuild(workspace: &Path) -> Result<(), String> {
    let database = database_path(workspace)?;
    if database.exists() {
        fs::remove_file(&database).map_err(|error| format!("No se pudo reconstruir el índice: {error}"))?;
    }
    sync(workspace)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteMeta {
    pub tags: Vec<String>,
    pub priority: Option<String>,
    pub status: Option<String>,
    pub created: Option<String>,
    pub updated: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SynapseRecord {
    pub id: String,
    pub source_id: String,
    pub target_id: String,
    pub relation_type: String,
    pub origin: String,
}

pub fn metadata_map(workspace: &Path) -> Result<HashMap<String, NoteMeta>, String> {
    let conn = open(workspace)?;
    let mut statement = conn
        .prepare("SELECT path, tags, priority, status, created, updated FROM notes")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        })
        .map_err(sql_error)?;
    let mut map = HashMap::new();
    for row in rows {
        let (path, tags, priority, status, created, updated) = row.map_err(sql_error)?;
        map.insert(
            path,
            NoteMeta {
                tags: serde_json::from_str(&tags).unwrap_or_default(),
                priority,
                status,
                created,
                updated,
            },
        );
    }
    Ok(map)
}

pub fn set_metadata(
    workspace: &Path,
    id: &str,
    tags: &[String],
    priority: &str,
    status: &str,
) -> Result<NoteMeta, String> {
    let conn = open(workspace)?;
    let tags = tags.iter().filter_map(|tag| frontmatter::normalize_tag(tag)).collect::<Vec<_>>();
    let mut seen = Vec::new();
    for tag in tags {
        if !seen.contains(&tag) {
            seen.push(tag);
        }
    }
    let priority = frontmatter::stored_priority(priority);
    let status = frontmatter::stored_status(status);
    let today = today();
    let created: Option<String> = conn
        .query_row("SELECT created FROM notes WHERE path = ?1", [id], |row| row.get(0))
        .unwrap_or(None);
    let created = created.unwrap_or_else(|| today.clone());
    let tags_json = serde_json::to_string(&seen).unwrap_or_else(|_| "[]".into());
    let updated = conn
        .execute(
            "UPDATE notes SET tags = ?2, priority = ?3, status = ?4, created = ?5, updated = ?6 WHERE path = ?1",
            params![id, tags_json, priority, status, created, today],
        )
        .map_err(sql_error)?;
    if updated == 0 {
        return Err("La nota todavía no está en el índice.".into());
    }
    conn.execute("DELETE FROM note_tags WHERE path = ?1", [id]).map_err(sql_error)?;
    for tag in &seen {
        conn.execute(
            "INSERT OR IGNORE INTO note_tags(path, tag) VALUES (?1, ?2)",
            params![id, tag],
        )
        .map_err(sql_error)?;
    }
    Ok(NoteMeta {
        tags: seen,
        priority,
        status,
        created: Some(created),
        updated: Some(today),
    })
}

pub fn merge_lifted(
    workspace: &Path,
    id: &str,
    tags: &[String],
    priority: Option<&str>,
    status: Option<&str>,
    created: Option<&str>,
    updated: Option<&str>,
) -> Result<(), String> {
    let conn = open(workspace)?;
    let folder = folder_of(id);
    let tags_json = serde_json::to_string(tags).unwrap_or_else(|_| "[]".into());
    conn.execute(
        "INSERT INTO notes(path, title, folder, preview, modified_at, priority, status, created, updated, tags, frontmatter_valid)
         VALUES (?1, '', ?2, '', 0, ?3, ?4, ?5, ?6, ?7, 1)
         ON CONFLICT(path) DO UPDATE SET
            tags = CASE WHEN notes.tags IS NULL OR notes.tags = '[]' THEN excluded.tags ELSE notes.tags END,
            priority = COALESCE(notes.priority, excluded.priority),
            status = COALESCE(notes.status, excluded.status),
            created = COALESCE(notes.created, excluded.created),
            updated = COALESCE(notes.updated, excluded.updated)",
        params![id, folder, priority, status, created, updated, tags_json],
    )
    .map_err(sql_error)?;
    let count: i64 = conn
        .query_row("SELECT count(*) FROM note_tags WHERE path = ?1", [id], |row| row.get(0))
        .unwrap_or(0);
    if count == 0 {
        for tag in tags {
            conn.execute(
                "INSERT OR IGNORE INTO note_tags(path, tag) VALUES (?1, ?2)",
                params![id, tag],
            )
            .map_err(sql_error)?;
        }
    }
    Ok(())
}

pub fn rename_tag(workspace: &Path, from: &str, to: &str) -> Result<Vec<String>, String> {
    let conn = open(workspace)?;
    let mut statement = conn
        .prepare("SELECT path, tags FROM notes")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(sql_error)?;
    let mut changed = Vec::new();
    let today = today();
    for row in rows {
        let (path, tags_json) = row.map_err(sql_error)?;
        let mut tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
        if !tags.iter().any(|tag| tag == from) {
            continue;
        }
        tags = tags.into_iter().map(|tag| if tag == from { to.to_string() } else { tag }).collect();
        let mut seen = Vec::new();
        for tag in tags {
            if !seen.contains(&tag) {
                seen.push(tag);
            }
        }
        let next = serde_json::to_string(&seen).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "UPDATE notes SET tags = ?2, updated = ?3 WHERE path = ?1",
            params![path, next, today],
        )
        .map_err(sql_error)?;
        conn.execute("DELETE FROM note_tags WHERE path = ?1", [&path]).map_err(sql_error)?;
        for tag in &seen {
            conn.execute(
                "INSERT OR IGNORE INTO note_tags(path, tag) VALUES (?1, ?2)",
                params![path, tag],
            )
            .map_err(sql_error)?;
        }
        changed.push(path);
    }
    Ok(changed)
}

pub fn retarget_paths(workspace: &Path, moves: &[(String, String)]) -> Result<(), String> {
    if moves.is_empty() {
        return Ok(());
    }
    let conn = open(workspace)?;
    for (from, to) in moves {
        let folder = folder_of(to);
        let updated = conn
            .execute(
                "UPDATE notes SET path = ?2, folder = ?3 WHERE path = ?1",
                params![from, to, folder],
            )
            .map_err(sql_error)?;
        if updated == 0 {
            continue;
        }
        conn.execute("UPDATE note_tags SET path = ?2 WHERE path = ?1", params![from, to])
            .map_err(sql_error)?;
        conn.execute("DELETE FROM notes_fts WHERE path = ?1", [from]).map_err(sql_error)?;
        conn.execute("UPDATE synapses SET source_id = ?2 WHERE source_id = ?1", params![from, to])
            .map_err(sql_error)?;
        conn.execute("UPDATE synapses SET target_id = ?2 WHERE target_id = ?1", params![from, to])
            .map_err(sql_error)?;
        let file = workspace.join(to);
        if file.is_file() {
            let content = read_note_text(&file, None)?;
            let parsed = frontmatter::inspect(&content);
            let (title, preview) = title_and_preview(to, &parsed.body, None);
            let modified = modified_secs(&file).unwrap_or(0) as i64;
            conn.execute(
                "UPDATE notes SET title = ?2, preview = ?3, modified_at = ?4 WHERE path = ?1",
                params![to, title, preview, modified],
            )
            .map_err(sql_error)?;
            conn.execute(
                "INSERT INTO notes_fts(path, title, body) VALUES (?1, ?2, ?3)",
                params![to, title, parsed.body],
            )
            .map_err(sql_error)?;
        }
    }
    Ok(())
}

pub fn list_synapses(workspace: &Path) -> Result<Vec<SynapseRecord>, String> {
    sync(workspace)?;
    let conn = open(workspace)?;
    let mut statement = conn
        .prepare("SELECT id, source_id, target_id, relation_type, origin FROM synapses ORDER BY relation_type, source_id, target_id")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok(SynapseRecord {
                id: row.get(0)?,
                source_id: row.get(1)?,
                target_id: row.get(2)?,
                relation_type: row.get(3)?,
                origin: row.get(4)?,
            })
        })
        .map_err(sql_error)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(sql_error)
}

pub fn add_synapse(
    workspace: &Path,
    source: &str,
    target: &str,
    relation_type: &str,
) -> Result<SynapseRecord, String> {
    if source == target {
        return Err("Una nota no se enlaza consigo misma.".into());
    }
    if !relation_types().contains(&relation_type) {
        return Err("Ese tipo de relación no existe.".into());
    }
    let conn = open(workspace)?;
    let source_exists: i64 = conn
        .query_row("SELECT count(*) FROM notes WHERE path = ?1", [source], |row| row.get(0))
        .unwrap_or(0);
    let target_exists: i64 = conn
        .query_row("SELECT count(*) FROM notes WHERE path = ?1", [target], |row| row.get(0))
        .unwrap_or(0);
    if source_exists == 0 || target_exists == 0 {
        return Err("Las dos notas tienen que existir en el espacio.".into());
    }
    let id = format!("manual\u{1}{source}\u{1}{target}\u{1}{relation_type}");
    conn.execute(
        "INSERT OR IGNORE INTO synapses(id, source_id, target_id, relation_type, origin, created_at)
         VALUES (?1, ?2, ?3, ?4, 'manual', ?5)",
        params![id, source, target, relation_type, today()],
    )
    .map_err(sql_error)?;
    Ok(SynapseRecord {
        id,
        source_id: source.to_string(),
        target_id: target.to_string(),
        relation_type: relation_type.to_string(),
        origin: "manual".into(),
    })
}

pub fn remove_synapse(workspace: &Path, id: &str) -> Result<(), String> {
    let conn = open(workspace)?;
    let origin: String = conn
        .query_row("SELECT origin FROM synapses WHERE id = ?1", [id], |row| row.get(0))
        .map_err(|_| "No se encontró esa relación.".to_string())?;
    if origin != "manual" {
        return Err("Ese enlace está en el Markdown. Quítalo editando la nota.".into());
    }
    conn.execute("DELETE FROM synapses WHERE id = ?1", [id]).map_err(sql_error)?;
    Ok(())
}

fn relation_types() -> &'static [&'static str] {
    &[
        "connection",
        "semantic",
        "dependency",
        "inspiration",
        "contradiction",
        "hierarchy",
    ]
}

fn refresh_wikilinks(conn: &Connection, workspace: &Path, changed: &[String]) -> Result<(), String> {
    let ready: Option<String> = conn
        .query_row(
            "SELECT value FROM index_meta WHERE key = 'wikilinks'",
            [],
            |row| row.get(0),
        )
        .ok();
    let catalog = catalog(conn)?;
    let sources: Vec<String> = if ready.as_deref() == Some("1") {
        changed.to_vec()
    } else {
        catalog.iter().map(|note| note.id.clone()).collect()
    };
    for source in &sources {
        conn.execute(
            "DELETE FROM synapses WHERE origin = 'wikilink' AND source_id = ?1",
            [source],
        )
        .map_err(sql_error)?;
        let Some(note) = catalog.iter().find(|note| &note.id == source) else {
            continue;
        };
        let path = workspace.join(source);
        let Ok(content) = read_note_text(&path, None) else {
            continue;
        };
        let body = frontmatter::inspect(&content).body;
        for target in synapses::outgoing_links(source, &note.folder, &body, &catalog) {
            let id = format!("wikilink\u{1}{source}\u{1}{target}");
            conn.execute(
                "INSERT OR IGNORE INTO synapses(id, source_id, target_id, relation_type, origin, created_at)
                 VALUES (?1, ?2, ?3, 'connection', 'wikilink', ?4)",
                params![id, source, target, today()],
            )
            .map_err(sql_error)?;
        }
    }
    conn.execute(
        "INSERT INTO index_meta(key, value) VALUES ('wikilinks', '1')
         ON CONFLICT(key) DO UPDATE SET value = '1'",
        [],
    )
    .map_err(sql_error)?;
    Ok(())
}

fn catalog(conn: &Connection) -> Result<Vec<CatalogNote>, String> {
    let mut statement = conn
        .prepare("SELECT path, folder, title FROM notes")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([], |row| {
            Ok(CatalogNote {
                id: row.get(0)?,
                folder: row.get(1)?,
                title: row.get(2)?,
            })
        })
        .map_err(sql_error)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(sql_error)
}

fn today() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 86_400;
    let z = days as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let month_part = (5 * doy + 2) / 153;
    let day = doy - (153 * month_part + 2) / 5 + 1;
    let month = if month_part < 10 { month_part + 3 } else { month_part - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn search(
    workspace: &Path,
    query: &str,
    tags: &[String],
    priority: &str,
) -> Result<Vec<SearchHit>, String> {
    if let Err(error) = sync(workspace) {
        let _ = rebuild(workspace).map_err(|_| error.clone())?;
    }
    let conn = open(workspace)?;
    let tags = tags
        .iter()
        .filter_map(|tag| frontmatter::normalize_tag(tag))
        .collect::<Vec<_>>();
    let mut paths = matching_paths(&conn, query)?;
    if !tags.is_empty() {
        for tag in &tags {
            let tagged = tag_paths(&conn, tag)?;
            paths.retain(|path| tagged.contains(path));
        }
    }
    if !priority.is_empty() {
        let allowed = priority_paths(&conn, priority)?;
        paths.retain(|path| allowed.contains(path));
    }
    let mut hits = Vec::new();
    for path in paths {
        if let Some(hit) = load_hit(&conn, &path, query)? {
            hits.push(hit);
        }
        if hits.len() == 80 {
            break;
        }
    }
    Ok(hits)
}

fn open(workspace: &Path) -> Result<Connection, String> {
    let database = database_path(workspace)?;
    let conn = Connection::open(database).map_err(sql_error)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE IF NOT EXISTS notes (
            path TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            folder TEXT NOT NULL,
            preview TEXT NOT NULL,
            modified_at INTEGER NOT NULL,
            priority TEXT,
            status TEXT,
            created TEXT,
            updated TEXT,
            tags TEXT NOT NULL,
            frontmatter_valid INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS note_tags (
            path TEXT NOT NULL,
            tag TEXT NOT NULL,
            PRIMARY KEY(path, tag)
         );
         CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(
            path UNINDEXED,
            title,
            body,
            tokenize = 'unicode61'
         );
         CREATE TABLE IF NOT EXISTS synapses (
            id TEXT PRIMARY KEY,
            source_id TEXT NOT NULL,
            target_id TEXT NOT NULL,
            relation_type TEXT NOT NULL,
            origin TEXT NOT NULL,
            created_at TEXT NOT NULL,
            UNIQUE(source_id, target_id, relation_type, origin)
         );
         CREATE INDEX IF NOT EXISTS synapses_source ON synapses(source_id);
         CREATE INDEX IF NOT EXISTS synapses_target ON synapses(target_id);
         CREATE INDEX IF NOT EXISTS synapses_type ON synapses(relation_type);
         CREATE TABLE IF NOT EXISTS index_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
         );",
    )
    .map_err(sql_error)?;
    Ok(conn)
}

fn database_path(workspace: &Path) -> Result<PathBuf, String> {
    let dir = workspace.join(".cerebelo");
    if dir.symlink_metadata().is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err("La carpeta .cerebelo no es válida.".into());
    }
    if !dir.exists() {
        fs::create_dir(&dir).map_err(|error| format!("No se pudo crear el índice: {error}"))?;
    }
    if !dir.is_dir() {
        return Err("La carpeta .cerebelo no es válida.".into());
    }
    Ok(dir.join("index.db"))
}

fn upsert_path(
    conn: &Connection,
    workspace: &Path,
    id: &str,
    path: &Path,
    modified_at: u64,
) -> Result<(), String> {
    let content = read_note_text(path, None)?;
    let parsed = frontmatter::inspect(&content);
    let (title, preview) = title_and_preview(id, &parsed.body, None);
    let folder = folder_of(id);
    conn.execute(
        "INSERT INTO notes(path, title, folder, preview, modified_at, priority, status, created, updated, tags, frontmatter_valid)
         VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, NULL, '[]', 1)
         ON CONFLICT(path) DO UPDATE SET
            title = excluded.title,
            folder = excluded.folder,
            preview = excluded.preview,
            modified_at = excluded.modified_at",
        params![id, title, folder, preview, modified_at as i64],
    )
    .map_err(sql_error)?;
    conn.execute("DELETE FROM notes_fts WHERE path = ?1", [id])
        .map_err(sql_error)?;
    conn.execute(
        "INSERT INTO notes_fts(path, title, body) VALUES (?1, ?2, ?3)",
        params![id, title, parsed.body],
    )
    .map_err(sql_error)?;
    let _ = workspace;
    Ok(())
}

fn remove_path(conn: &Connection, id: &str) -> Result<(), String> {
    conn.execute(
        "DELETE FROM synapses WHERE source_id = ?1 OR target_id = ?1",
        [id],
    )
    .map_err(sql_error)?;
    conn.execute("DELETE FROM notes_fts WHERE path = ?1", [id])
        .map_err(sql_error)?;
    conn.execute("DELETE FROM note_tags WHERE path = ?1", [id])
        .map_err(sql_error)?;
    conn.execute("DELETE FROM notes WHERE path = ?1", [id])
        .map_err(sql_error)?;
    Ok(())
}

fn matching_paths(conn: &Connection, query: &str) -> Result<Vec<String>, String> {
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    if let Some(match_query) = fts_query(query) {
        let mut statement = conn
            .prepare("SELECT path FROM notes_fts WHERE notes_fts MATCH ?1 ORDER BY rank LIMIT 80")
            .map_err(sql_error)?;
        let rows = statement
            .query_map([match_query], |row| row.get::<_, String>(0))
            .map_err(sql_error)?;
        for row in rows {
            let path = row.map_err(sql_error)?;
            if seen.insert(path.clone()) {
                paths.push(path);
            }
        }
    }
    let needle = query.trim().to_lowercase();
    if !needle.is_empty() {
        let mut statement = conn
            .prepare("SELECT path FROM notes WHERE instr(lower(path), ?1) > 0 OR instr(lower(title), ?1) > 0 LIMIT 80")
            .map_err(sql_error)?;
        let rows = statement
            .query_map([&needle], |row| row.get::<_, String>(0))
            .map_err(sql_error)?;
        for row in rows {
            let path = row.map_err(sql_error)?;
            if seen.insert(path.clone()) {
                paths.push(path);
            }
        }
    }
    Ok(paths)
}

fn tag_paths(conn: &Connection, tag: &str) -> Result<HashSet<String>, String> {
    let mut statement = conn
        .prepare("SELECT path FROM note_tags WHERE tag = ?1")
        .map_err(sql_error)?;
    let rows = statement
        .query_map([tag], |row| row.get::<_, String>(0))
        .map_err(sql_error)?;
    rows.collect::<Result<HashSet<_>, _>>().map_err(sql_error)
}

fn priority_paths(conn: &Connection, priority: &str) -> Result<HashSet<String>, String> {
    let mut statement = conn
        .prepare(
            "SELECT path FROM notes
             WHERE priority = ?1 OR (?1 = 'normal' AND (priority IS NULL OR priority = ''))",
        )
        .map_err(sql_error)?;
    let rows = statement
        .query_map([priority], |row| row.get::<_, String>(0))
        .map_err(sql_error)?;
    rows.collect::<Result<HashSet<_>, _>>().map_err(sql_error)
}

fn load_hit(conn: &Connection, id: &str, query: &str) -> Result<Option<SearchHit>, String> {
    let row = conn.query_row(
        "SELECT title, folder, preview, modified_at, priority, status, created, updated, tags, frontmatter_valid
         FROM notes WHERE path = ?1",
        [id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, i64>(9)?,
            ))
        },
    );
    let Ok((title, folder, preview, modified_at, priority, status, created, updated, tags, valid)) = row else {
        return Ok(None);
    };
    let snippet = snippet_for(conn, id).unwrap_or_else(|| preview.clone());
    let _ = query;
    let tags = serde_json::from_str(&tags).unwrap_or_default();
    Ok(Some(SearchHit {
        id: id.to_string(),
        folder,
        title,
        preview,
        modified_at: modified_at.max(0) as u64,
        tags,
        priority,
        status,
        created,
        updated,
        frontmatter_valid: valid != 0,
        snippet,
    }))
}

fn snippet_for(conn: &Connection, id: &str) -> Option<String> {
    conn.query_row(
        "SELECT snippet(notes_fts, 2, '«', '»', '…', 18) FROM notes_fts WHERE path = ?1",
        [id],
        |row| row.get(0),
    )
    .ok()
    .filter(|snippet: &String| !snippet.is_empty())
}

fn fts_query(query: &str) -> Option<String> {
    let terms = query
        .split(|character: char| !character.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .map(|term| term.to_lowercase())
        .map(|term| format!("\"{term}\"*"))
        .collect::<Vec<_>>();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" AND "))
    }
}

fn title_and_preview(id: &str, body: &str, frontmatter_title: Option<&str>) -> (String, String) {
    let title = body
        .lines()
        .find_map(|line| {
            line.strip_prefix('#')
                .filter(|heading| heading.starts_with(' '))
                .map(|heading| heading.trim().to_string())
                .filter(|heading| !heading.is_empty())
        })
        .or_else(|| frontmatter_title.map(str::to_string))
        .unwrap_or_else(|| id.trim_end_matches(".md").to_string());
    let preview = body
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.chars().take(100).collect())
        .unwrap_or_default();
    (title, preview)
}

fn folder_of(id: &str) -> String {
    Path::new(id)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default()
}

fn walk_notes(
    workspace: &Path,
    directory: &Path,
    visit: &mut dyn FnMut(String, &Path, u64) -> Result<(), String>,
) -> Result<(), String> {
    for entry in fs::read_dir(directory).map_err(|error| format!("No se pudo leer el índice: {error}"))? {
        let entry = entry.map_err(|error| format!("No se pudo leer el índice: {error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("No se pudo leer el índice: {error}"))?;
        let path = entry.path();
        if file_type.is_dir() {
            if ignored_directory(&entry.file_name().to_string_lossy()) {
                continue;
            }
            walk_notes(workspace, &path, visit)?;
            continue;
        }
        if !file_type.is_file()
            || path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_none_or(|extension| !extension.eq_ignore_ascii_case("md"))
        {
            continue;
        }
        let id = path
            .strip_prefix(workspace)
            .map_err(|error| format!("No se pudo indexar una nota: {error}"))?
            .to_string_lossy()
            .replace('\\', "/");
        visit(id, &path, modified_secs(&path).unwrap_or(0))?;
    }
    Ok(())
}

fn modified_secs(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
}

fn sql_error(error: impl ToString) -> String {
    format!("No se pudo usar el índice: {}", error.to_string())
}
