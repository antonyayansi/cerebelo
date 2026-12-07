use notify::{Event, EventKind, RecursiveMode, Watcher};
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

mod agent;
mod frontmatter;
mod index;
mod synapses;

const NOTE_HEAD_BYTES: u64 = 16 * 1024;
const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;

struct WatchState {
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExternalEdit {
    Ignore,
    Reload,
    Ask,
}

#[cfg(test)]
fn decide_external_edit(
    editor: &str,
    acknowledged: &str,
    last_written: &str,
    disk: &str,
) -> ExternalEdit {
    if disk == editor || disk == acknowledged || disk == last_written {
        ExternalEdit::Ignore
    } else if editor == acknowledged {
        ExternalEdit::Reload
    } else {
        ExternalEdit::Ask
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NoteSummary {
    id: String,
    folder: String,
    title: String,
    preview: String,
    modified_at: u64,
    tags: Vec<String>,
    priority: Option<String>,
    status: Option<String>,
    created: Option<String>,
    updated: Option<String>,
    frontmatter_valid: bool,
    snippet: Option<String>,
}

fn resolve_workspace(workspace: &str) -> Result<PathBuf, String> {
    let path = Path::new(workspace)
        .canonicalize()
        .map_err(|error| format!("No se pudo abrir la carpeta: {error}"))?;
    if !path.is_dir() {
        return Err("La ruta seleccionada no es una carpeta.".into());
    }
    Ok(path)
}

fn resolve_folder_path(workspace: &Path, folder: &str) -> Result<PathBuf, String> {
    if folder.is_empty() {
        return Ok(workspace.to_path_buf());
    }
    if folder.starts_with('/') || folder.contains('\\') {
        return Err("La carpeta seleccionada no es válida.".into());
    }
    let mut path = workspace.to_path_buf();
    for segment in folder.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err("La carpeta seleccionada no es válida.".into());
        }
        path.push(segment);
        let metadata = fs::symlink_metadata(&path)
            .map_err(|error| format!("No se pudo abrir la carpeta: {error}"))?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err("La carpeta seleccionada no es válida.".into());
        }
    }
    Ok(path)
}

fn resolve_note_path(workspace: &Path, id: &str) -> Result<PathBuf, String> {
    let segments: Vec<_> = id.split('/').collect();
    if id.starts_with('/')
        || id.contains('\\')
        || segments
            .iter()
            .any(|segment| segment.is_empty() || *segment == "." || *segment == "..")
        || !segments
            .last()
            .is_some_and(|name| name.to_ascii_lowercase().ends_with(".md"))
    {
        return Err("El nombre de la nota no es válido.".into());
    }
    let mut path = workspace.to_path_buf();
    for (index, segment) in segments.iter().enumerate() {
        path.push(segment);
        if let Ok(metadata) = fs::symlink_metadata(&path) {
            let is_last = index == segments.len() - 1;
            if metadata.file_type().is_symlink()
                || (is_last && !metadata.is_file())
                || (!is_last && !metadata.is_dir())
            {
                return Err("La ruta de la nota no es válida.".into());
            }
        } else if index != segments.len() - 1 {
            return Err("La carpeta de la nota no existe.".into());
        }
    }
    Ok(path)
}

fn summarize(id: String, folder: String, content: &str, modified_at: u64) -> NoteSummary {
    let parsed = frontmatter::inspect(content);
    let source = if parsed.has_frontmatter && parsed.frontmatter_valid {
        parsed.body.as_str()
    } else {
        content
    };
    let title = source
        .lines()
        .find_map(|line| {
            line.strip_prefix('#')
                .filter(|heading| heading.starts_with(' '))
                .map(|heading| heading.trim().to_string())
                .filter(|heading| !heading.is_empty())
        })
        .or_else(|| parsed.title.clone())
        .unwrap_or_else(|| id.trim_end_matches(".md").to_string());
    let preview = source
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.chars().take(100).collect())
        .unwrap_or_default();
    NoteSummary {
        id,
        folder,
        title,
        preview,
        modified_at,
        tags: Vec::new(),
        priority: None,
        status: None,
        created: None,
        updated: None,
        frontmatter_valid: true,
        snippet: None,
    }
}

fn file_modified_at(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn collect_folders(
    workspace: &Path,
    directory: &Path,
    folders: &mut Vec<String>,
) -> Result<(), String> {
    for entry in fs::read_dir(directory)
        .map_err(|error| format!("No se pudieron leer las carpetas: {error}"))?
    {
        let entry = entry.map_err(|error| format!("No se pudo leer una carpeta: {error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("No se pudo inspeccionar una carpeta: {error}"))?;
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name();
        if ignored_directory(&name.to_string_lossy()) {
            continue;
        }
        let path = entry.path();
        folders.push(
            path.strip_prefix(workspace)
                .map_err(|error| format!("No se pudo resolver una carpeta: {error}"))?
                .to_string_lossy()
                .replace('\\', "/"),
        );
        collect_folders(workspace, &path, folders)?;
    }
    Ok(())
}

fn collect_notes(
    workspace: &Path,
    directory: &Path,
    query: &str,
    notes: &mut Vec<NoteSummary>,
) -> Result<(), String> {
    for entry in fs::read_dir(directory)
        .map_err(|error| format!("No se pudieron leer las notas: {error}"))?
    {
        let entry = entry.map_err(|error| format!("No se pudo leer un archivo: {error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("No se pudo inspeccionar un archivo: {error}"))?;
        let path = entry.path();
        if file_type.is_dir() {
            if ignored_directory(&entry.file_name().to_string_lossy()) {
                continue;
            }
            collect_notes(workspace, &path, query, notes)?;
            continue;
        }
        if !file_type.is_file()
            || !path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            continue;
        }
        let id = path
            .strip_prefix(workspace)
            .map_err(|error| format!("No se pudo resolver una nota: {error}"))?
            .to_string_lossy()
            .replace('\\', "/");
        let folder = Path::new(&id)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        let content = read_note_text(&path, if query.is_empty() { Some(NOTE_HEAD_BYTES) } else { None })
            .map_err(|error| format!("No se pudo leer {id}: {error}"))?;
        if !query.is_empty()
            && !content.to_lowercase().contains(query)
            && !id.to_lowercase().contains(query)
        {
            continue;
        }
        let modified_at = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH)
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        notes.push(summarize(id, folder, &content, modified_at));
    }
    Ok(())
}

#[tauri::command]
fn list_notes(workspace: String, query: String) -> Result<Vec<NoteSummary>, String> {
    let workspace = resolve_workspace(&workspace)?;
    let mut notes = Vec::new();
    collect_notes(&workspace, &workspace, &query.to_lowercase(), &mut notes)?;
    notes.sort_by(|left, right| right.modified_at.cmp(&left.modified_at));
    overlay_metadata(&workspace, &mut notes);
    Ok(notes)
}

fn overlay_metadata(workspace: &Path, notes: &mut [NoteSummary]) {
    let Ok(metadata) = index::metadata_map(workspace) else {
        return;
    };
    for note in notes {
        let Some(meta) = metadata.get(&note.id) else {
            continue;
        };
        note.tags = meta.tags.clone();
        note.priority = meta.priority.clone();
        note.status = meta.status.clone();
        note.created = meta.created.clone();
        note.updated = meta.updated.clone();
    }
}

#[tauri::command]
fn list_folders(workspace: String) -> Result<Vec<String>, String> {
    let workspace = resolve_workspace(&workspace)?;
    let mut folders = Vec::new();
    collect_folders(&workspace, &workspace, &mut folders)?;
    folders.sort();
    Ok(folders)
}

#[tauri::command]
fn read_note(workspace: String, id: String) -> Result<String, String> {
    let workspace = resolve_workspace(&workspace)?;
    let path = resolve_note_path(&workspace, &id)?;
    read_note_text(&path, None)
}

#[tauri::command]
fn write_note(workspace: String, id: String, content: String) -> Result<(), String> {
    let workspace = resolve_workspace(&workspace)?;
    let path = resolve_note_path(&workspace, &id)?;
    atomic_write(&path, content.as_bytes())?;
    let _ = index::upsert_note(&workspace, &id);
    Ok(())
}

fn slugify_title(title: &str) -> String {
    let mut slug = String::new();
    let mut separator = false;
    for character in title.chars() {
        if character.is_alphanumeric() {
            if separator && !slug.is_empty() {
                slug.push('-');
            }
            slug.extend(character.to_lowercase());
            separator = false;
        } else {
            separator = true;
        }
    }
    if slug.is_empty() {
        slug.push_str("sin-titulo");
    }
    if matches!(
        slug.to_ascii_lowercase().as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    ) {
        slug.insert_str(0, "nota-");
    }
    slug
}

fn validate_folder_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.chars().any(char::is_control)
    {
        return Err("El nombre de la carpeta no es válido.".into());
    }
    Ok(())
}

#[tauri::command]
fn create_note(workspace: String, folder: String, title: String) -> Result<NoteSummary, String> {
    let workspace = resolve_workspace(&workspace)?;
    let folder_path = resolve_folder_path(&workspace, &folder)?;
    let title = title.trim();
    let note_title = if title.is_empty() {
        "Nueva nota"
    } else {
        title
    };
    let slug = slugify_title(note_title);
    let content = format!("# {note_title}\n\n");
    let mut suffix = 1_u64;
    loop {
        let id = if suffix == 1 {
            format!("{slug}.md")
        } else {
            format!("{slug}-{suffix}.md")
        };
        let path = folder_path.join(&id);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(content.as_bytes()) {
                    let _ = fs::remove_file(&path);
                    return Err(format!("No se pudo crear la nota: {error}"));
                }
                drop(file);
                let relative_id = if folder.is_empty() {
                    id
                } else {
                    format!("{folder}/{id}")
                };
                let _ = index::upsert_note(&workspace, &relative_id);
                return Ok(summarize(
                    relative_id,
                    folder,
                    &content,
                    file_modified_at(&path),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => suffix += 1,
            Err(error) => return Err(format!("No se pudo crear la nota: {error}")),
        }
    }
}

#[tauri::command]
fn create_folder(workspace: String, parent: String, name: String) -> Result<String, String> {
    let workspace = resolve_workspace(&workspace)?;
    let parent_path = resolve_folder_path(&workspace, &parent)?;
    let name = name.trim();
    validate_folder_name(name)?;
    fs::create_dir(parent_path.join(name))
        .map_err(|error| format!("No se pudo crear la carpeta: {error}"))?;
    if parent.is_empty() {
        Ok(name.to_string())
    } else {
        Ok(format!("{parent}/{name}"))
    }
}

#[tauri::command]
fn rename_folder(workspace: String, folder: String, name: String) -> Result<String, String> {
    let workspace = resolve_workspace(&workspace)?;
    if folder.is_empty() {
        return Err("No se puede renombrar la carpeta raíz del espacio de trabajo.".into());
    }
    let name = name.trim();
    validate_folder_name(name)?;
    let source_path = resolve_folder_path(&workspace, &folder)?;
    let parent = Path::new(&folder)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let parent_path = resolve_folder_path(&workspace, &parent)?;
    let target_path = parent_path.join(name);
    if target_path.exists() {
        return Err("Ya existe una carpeta con ese nombre.".into());
    }
    fs::rename(source_path, target_path)
        .map_err(|error| format!("No se pudo renombrar la carpeta: {error}"))?;
    if parent.is_empty() {
        Ok(name.to_string())
    } else {
        Ok(format!("{parent}/{name}"))
    }
}

#[tauri::command]
fn rename_note(workspace: String, id: String, title: String) -> Result<NoteSummary, String> {
    let workspace = resolve_workspace(&workspace)?;
    let title = title.trim();
    if title.is_empty() {
        return Err("El nombre de la nota no puede estar vacío.".into());
    }
    if title.chars().any(char::is_control) {
        return Err("El nombre de la nota no es válido.".into());
    }
    let source_path = resolve_note_path(&workspace, &id)?;
    let source_folder = Path::new(&id)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let filename = format!("{}.md", slugify_title(title));
    let target_id = if source_folder.is_empty() {
        filename.clone()
    } else {
        format!("{source_folder}/{filename}")
    };
    let target_path = resolve_folder_path(&workspace, &source_folder)?.join(filename);
    let content = fs::read_to_string(&source_path)
        .map_err(|error| format!("No se pudo leer la nota: {error}"))?;
    let first_line_end = content.find('\n').unwrap_or(content.len());
    let first_line = content[..first_line_end].trim_end_matches('\r');
    let updated_content = if first_line.starts_with("# ") {
        let line_ending = if content[..first_line_end].ends_with('\r') {
            "\r\n"
        } else if first_line_end < content.len() {
            "\n"
        } else {
            ""
        };
        let rest = content
            .get((first_line_end + usize::from(first_line_end < content.len()))..)
            .unwrap_or_default();
        format!("# {title}{line_ending}{rest}")
    } else {
        format!("# {title}\n\n{content}")
    };

    if target_path == source_path {
        atomic_write(&source_path, updated_content.as_bytes())
            .map_err(|error| error.replacen("No se pudo guardar la nota", "No se pudo cambiar el nombre de la nota", 1))?;
    } else {
        let mut target_file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target_path)
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    "Ya existe una nota con ese nombre.".to_string()
                } else {
                    format!("No se pudo cambiar el nombre de la nota: {error}")
                }
            })?;
        if let Err(error) = target_file.write_all(updated_content.as_bytes()) {
            let _ = fs::remove_file(&target_path);
            return Err(format!("No se pudo guardar la nota renombrada: {error}"));
        }
        if let Err(error) = fs::remove_file(&source_path) {
            let cleanup = fs::remove_file(&target_path);
            return Err(match cleanup {
                Ok(()) => format!("No se pudo eliminar el nombre anterior: {error}"),
                Err(cleanup_error) => {
                    format!(
                        "No se pudo finalizar el cambio ({error}); tampoco se pudo limpiar el archivo nuevo ({cleanup_error})."
                    )
                }
            });
        }
    }
    let _ = index::retarget_paths(&workspace, &[(id, target_id.clone())]);
    let _ = index::upsert_note(&workspace, &target_id);
    let mut note = summarize(
        target_id,
        source_folder,
        &updated_content,
        file_modified_at(&target_path),
    );
    overlay_metadata(&workspace, std::slice::from_mut(&mut note));
    Ok(note)
}

#[tauri::command]
fn move_note(workspace: String, id: String, folder: String) -> Result<NoteSummary, String> {
    let workspace = resolve_workspace(&workspace)?;
    let source_path = resolve_note_path(&workspace, &id)?;
    let target_folder = resolve_folder_path(&workspace, &folder)?;
    let source_folder = Path::new(&id)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let filename = Path::new(&id)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "El nombre de la nota no es válido.".to_string())?;
    if source_folder == folder {
        let content = fs::read_to_string(&source_path)
            .map_err(|error| format!("No se pudo leer la nota: {error}"))?;
        return Ok(summarize(
            id,
            folder,
            &content,
            file_modified_at(&source_path),
        ));
    }
    let target_path = target_folder.join(filename);
    if target_path.exists() {
        return Err("Ya existe una nota con ese nombre en la carpeta de destino.".into());
    }
    let target_id = if folder.is_empty() {
        filename.to_string()
    } else {
        format!("{folder}/{filename}")
    };
    let content = fs::read_to_string(&source_path)
        .map_err(|error| format!("No se pudo leer la nota: {error}"))?;
    fs::rename(source_path, &target_path)
        .map_err(|error| format!("No se pudo mover la nota: {error}"))?;
    let _ = index::retarget_paths(&workspace, &[(id, target_id.clone())]);
    let _ = index::upsert_note(&workspace, &target_id);
    let mut note = summarize(
        target_id,
        folder,
        &content,
        file_modified_at(&target_path),
    );
    overlay_metadata(&workspace, std::slice::from_mut(&mut note));
    Ok(note)
}

#[tauri::command]
fn delete_note(workspace: String, id: String) -> Result<(), String> {
    let workspace = resolve_workspace(&workspace)?;
    let path = resolve_note_path(&workspace, &id)?;
    fs::remove_file(path).map_err(|error| format!("No se pudo eliminar la nota: {error}"))?;
    let _ = index::remove_note(&workspace, &id);
    Ok(())
}

#[tauri::command]
fn delete_folder(workspace: String, folder: String) -> Result<(), String> {
    let workspace = resolve_workspace(&workspace)?;
    if folder.is_empty() {
        return Err("No se puede eliminar la carpeta raíz del espacio de trabajo.".into());
    }
    let path = resolve_folder_path(&workspace, &folder)?;
    fs::remove_dir_all(path).map_err(|error| format!("No se pudo eliminar la carpeta: {error}"))?;
    let _ = index::sync(&workspace);
    Ok(())
}

fn ignored_directory(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules"
}

fn read_note_text(path: &Path, limit: Option<u64>) -> Result<String, String> {
    let mut file = fs::File::open(path)
        .map_err(|error| format!("No se pudo abrir la nota: {error}"))?;
    let mut bytes = Vec::new();
    if let Some(limit) = limit {
        file.take(limit)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("No se pudo leer la nota: {error}"))?;
        if bytes.len() as u64 == limit {
            while !bytes.is_empty() && std::str::from_utf8(&bytes).is_err() {
                bytes.pop();
            }
        }
    } else {
        file.read_to_end(&mut bytes)
            .map_err(|error| format!("No se pudo leer la nota: {error}"))?;
    }
    String::from_utf8(bytes)
        .map_err(|_| "el archivo no está en UTF-8.".to_string())
}

fn atomic_write(path: &Path, content: &[u8]) -> Result<(), String> {
    if let Ok(metadata) = fs::metadata(path) {
        if metadata.permissions().readonly() {
            return Err("No se pudo guardar la nota: el archivo es de solo lectura.".into());
        }
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "No se pudo guardar la nota: el nombre no es válido.".to_string())?;
    let parent = path.parent().ok_or_else(|| {
        "No se pudo guardar la nota: la carpeta de destino no existe.".to_string()
    })?;
    let tmp_path = parent.join(format!(
        ".{file_name}.{}.{}.cerebelo-tmp",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)?;
        file.write_all(content)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("No se pudo guardar la nota: {error}"));
    }
    if let Err(error) = replace_file(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("No se pudo guardar la nota: {error}"));
    }
    Ok(())
}

fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) if to.exists() => {
            fs::remove_file(to)?;
            fs::rename(from, to)
        }
        Err(error) => Err(error),
    }
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    fn value(byte: u8) -> Result<u8, String> {
        match byte {
            b'A'..=b'Z' => Ok(byte - b'A'),
            b'a'..=b'z' => Ok(byte - b'a' + 26),
            b'0'..=b'9' => Ok(byte - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("La imagen no es válida.".into()),
        }
    }
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if bytes.is_empty() || bytes.len() % 4 != 0 {
        return Err("La imagen no es válida.".into());
    }
    let mut decoded = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks_exact(4) {
        let (c, d) = (chunk[2], chunk[3]);
        if (c == b'=') != (d == b'=') && d != b'=' {
            return Err("La imagen no es válida.".into());
        }
        if c == b'=' && d != b'=' {
            return Err("La imagen no es válida.".into());
        }
        let first = value(chunk[0])?;
        let second = value(chunk[1])?;
        let third = if c == b'=' { 0 } else { value(c)? };
        let fourth = if d == b'=' { 0 } else { value(d)? };
        decoded.push((first << 2) | (second >> 4));
        if c != b'=' {
            decoded.push(((second & 0x0f) << 4) | (third >> 2));
        }
        if d != b'=' {
            decoded.push(((third & 0x03) << 6) | fourth);
        }
    }
    if decoded.len() > MAX_ATTACHMENT_BYTES {
        return Err("La imagen supera el tamaño permitido.".into());
    }
    Ok(decoded)
}

fn ensure_real_directory(path: &Path) -> Result<(), String> {
    if path.exists() {
        let metadata = fs::symlink_metadata(path)
            .map_err(|error| format!("No se pudo abrir la carpeta de imágenes: {error}"))?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err("La carpeta de imágenes no es válida.".into());
        }
        return Ok(());
    }
    fs::create_dir(path).map_err(|error| format!("No se pudo crear la carpeta de imágenes: {error}"))
}

fn relative_from(from_dir: &Path, target: &Path) -> String {
    let from: Vec<_> = from_dir.components().collect();
    let to: Vec<_> = target.components().collect();
    let mut shared = 0;
    while shared < from.len() && shared < to.len() && from[shared] == to[shared] {
        shared += 1;
    }
    let mut parts = Vec::new();
    for _ in shared..from.len() {
        parts.push("..".to_string());
    }
    for component in &to[shared..] {
        parts.push(component.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

fn attachment_file_name(raw: &str) -> Result<String, String> {
    let raw = Path::new(raw.trim());
    if raw
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err("El nombre de la imagen no es válido.".into());
    }
    let extension = raw
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg"
    ) {
        return Err("El archivo no es una imagen compatible.".into());
    }
    let stem = raw
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| !stem.is_empty())
        .unwrap_or("imagen");
    Ok(format!("{}.{extension}", slugify_title(stem)))
}

#[tauri::command]
fn create_workspace(parent: String, name: String) -> Result<String, String> {
    let parent = resolve_workspace(&parent)?;
    let name = name.trim();
    validate_folder_name(name)?;
    let path = parent.join(name);
    fs::create_dir(&path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::AlreadyExists {
            "Ya existe una carpeta con ese nombre.".to_string()
        } else {
            format!("No se pudo crear el espacio: {error}")
        }
    })?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
fn save_attachment(
    workspace: String,
    note_id: String,
    file_name: String,
    bytes_base64: String,
    overwrite: bool,
) -> Result<String, String> {
    let workspace = resolve_workspace(&workspace)?;
    let note_path = resolve_note_path(&workspace, &note_id)?;
    let safe_name = attachment_file_name(&file_name)?;
    let bytes = decode_base64(&bytes_base64)?;
    if bytes.is_empty() {
        return Err("La imagen está vacía.".into());
    }
    let resources = workspace.join("Resources");
    let images = resources.join("Images");
    ensure_real_directory(&resources)?;
    ensure_real_directory(&images)?;
    let destination = images.join(&safe_name);
    if !destination.starts_with(&images) {
        return Err("La ruta de la imagen no es válida.".into());
    }
    if destination.exists() && !overwrite {
        return Err("Ya existe un adjunto con ese nombre.".into());
    }
    atomic_write(&destination, &bytes)?;
    let note_dir = note_path.parent().unwrap_or(&workspace);
    Ok(relative_from(note_dir, &destination))
}

#[tauri::command]
fn move_folder(workspace: String, folder: String, destination: String) -> Result<String, String> {
    let workspace = resolve_workspace(&workspace)?;
    if folder.is_empty() {
        return Err("No se puede mover la carpeta raíz del espacio de trabajo.".into());
    }
    if destination == folder || destination.starts_with(&format!("{folder}/")) {
        return Err("No se puede mover una carpeta dentro de sí misma.".into());
    }
    let source = resolve_folder_path(&workspace, &folder)?;
    let parent = resolve_folder_path(&workspace, &destination)?;
    let name = Path::new(&folder)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "El nombre de la carpeta no es válido.".to_string())?;
    let target = parent.join(name);
    if target.exists() {
        return Err("Ya existe una carpeta con ese nombre en el destino.".into());
    }
    fs::rename(&source, &target)
        .map_err(|error| format!("No se pudo mover la carpeta: {error}"))?;
    let renamed = if destination.is_empty() {
        name.to_string()
    } else {
        format!("{destination}/{name}")
    };
    let moves = index::metadata_map(&workspace)
        .unwrap_or_default()
        .into_keys()
        .filter(|path| path.starts_with(&format!("{folder}/")))
        .map(|path| {
            let rest = path.strip_prefix(&folder).unwrap_or("").to_string();
            (path, format!("{renamed}{rest}"))
        })
        .collect::<Vec<_>>();
    let _ = index::retarget_paths(&workspace, &moves);
    let _ = index::sync(&workspace);
    if destination.is_empty() {
        Ok(name.to_string())
    } else {
        Ok(format!("{destination}/{name}"))
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct LiftedNote {
    id: String,
    content: String,
}

#[tauri::command]
fn set_note_metadata(
    workspace: String,
    id: String,
    tags: Vec<String>,
    priority: String,
    status: String,
) -> Result<NoteSummary, String> {
    let workspace = resolve_workspace(&workspace)?;
    let path = resolve_note_path(&workspace, &id)?;
    let content = read_note_text(&path, None)?;
    index::upsert_note(&workspace, &id)?;
    let meta = index::set_metadata(&workspace, &id, &tags, &priority, &status)?;
    let mut note = summarize(id, folder_of_id(&path, &workspace), &content, file_modified_at(&path));
    note.tags = meta.tags;
    note.priority = meta.priority;
    note.status = meta.status;
    note.created = meta.created;
    note.updated = meta.updated;
    Ok(note)
}

fn folder_of_id(path: &Path, workspace: &Path) -> String {
    path.parent()
        .and_then(|parent| parent.strip_prefix(workspace).ok())
        .map(|parent| parent.to_string_lossy().replace('\\', "/"))
        .filter(|folder| folder != ".")
        .unwrap_or_default()
}

fn lift_in_directory(
    workspace: &Path,
    directory: &Path,
    skip: &str,
    changed: &mut Vec<LiftedNote>,
) -> Result<(), String> {
    for entry in fs::read_dir(directory).map_err(|error| format!("No se pudieron leer las notas: {error}"))? {
        let entry = entry.map_err(|error| format!("No se pudo leer una nota: {error}"))?;
        let file_type = entry
            .file_type()
            .map_err(|error| format!("No se pudo inspeccionar una nota: {error}"))?;
        let path = entry.path();
        if file_type.is_dir() {
            if ignored_directory(&entry.file_name().to_string_lossy()) {
                continue;
            }
            lift_in_directory(workspace, &path, skip, changed)?;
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
            .map_err(|error| format!("No se pudo resolver una nota: {error}"))?
            .to_string_lossy()
            .replace('\\', "/");
        if !skip.is_empty() && id == skip {
            continue;
        }
        let content = read_note_text(&path, None)?;
        let Some(lifted) = frontmatter::lift_organizational(&content) else {
            continue;
        };
        atomic_write(&path, lifted.content.as_bytes())?;
        let _ = index::merge_lifted(
            workspace,
            &id,
            &lifted.tags,
            lifted.priority.as_deref(),
            lifted.status.as_deref(),
            lifted.created.as_deref(),
            lifted.updated.as_deref(),
        );
        changed.push(LiftedNote { id, content: lifted.content });
    }
    Ok(())
}

#[tauri::command]
fn lift_note_metadata(workspace: String, skip: String) -> Result<Vec<LiftedNote>, String> {
    let workspace = resolve_workspace(&workspace)?;
    let mut changed = Vec::new();
    lift_in_directory(&workspace, &workspace, &skip, &mut changed)?;
    Ok(changed)
}

#[tauri::command]
fn search_notes(
    workspace: String,
    query: String,
    tags: Vec<String>,
    priority: String,
) -> Result<Vec<index::SearchHit>, String> {
    let workspace = resolve_workspace(&workspace)?;
    index::search(&workspace, &query, &tags, &priority)
}

#[tauri::command]
fn sync_index(workspace: String) -> Result<(), String> {
    let workspace = resolve_workspace(&workspace)?;
    index::sync(&workspace)
}

#[tauri::command]
fn rebuild_index(workspace: String) -> Result<(), String> {
    let workspace = resolve_workspace(&workspace)?;
    index::rebuild(&workspace)
}

#[tauri::command]
fn rename_tag(workspace: String, from: String, to: String) -> Result<Vec<String>, String> {
    let workspace = resolve_workspace(&workspace)?;
    let from = frontmatter::normalize_tag(&from)
        .ok_or_else(|| "El nombre de la etiqueta no es válido.".to_string())?;
    let to = frontmatter::normalize_tag(&to)
        .ok_or_else(|| "El nombre de la etiqueta no es válido.".to_string())?;
    if from == to {
        return Ok(Vec::new());
    }
    index::rename_tag(&workspace, &from, &to)
}

#[tauri::command]
fn list_synapses(workspace: String) -> Result<Vec<index::SynapseRecord>, String> {
    let workspace = resolve_workspace(&workspace)?;
    index::list_synapses(&workspace)
}

#[tauri::command]
fn add_synapse(
    workspace: String,
    source: String,
    target: String,
    relation_type: String,
) -> Result<index::SynapseRecord, String> {
    let workspace = resolve_workspace(&workspace)?;
    index::add_synapse(&workspace, &source, &target, &relation_type)
}

#[tauri::command]
fn remove_synapse(workspace: String, id: String) -> Result<(), String> {
    let workspace = resolve_workspace(&workspace)?;
    index::remove_synapse(&workspace, &id)
}

fn ignored_watch_path(relative: &str) -> bool {
    relative.split(['/', '\\']).any(|segment| {
        segment.starts_with('.') || segment == "node_modules" || segment.ends_with(".cerebelo-tmp")
    })
}

#[tauri::command]
fn watch_workspace(
    app: AppHandle,
    state: tauri::State<WatchState>,
    workspace: String,
) -> Result<(), String> {
    let root = resolve_workspace(&workspace)?;
    let mut slot = state
        .watcher
        .lock()
        .map_err(|_| "No se pudo observar la carpeta.".to_string())?;
    *slot = None;
    let emit_root = root.clone();
    let mut watcher = notify::recommended_watcher(move |result: Result<Event, notify::Error>| {
        let Ok(event) = result else {
            return;
        };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        let paths: Vec<String> = event
            .paths
            .iter()
            .filter_map(|path| {
                let relative = path.strip_prefix(&emit_root).ok()?;
                let relative = relative.to_string_lossy().replace('\\', "/");
                if relative.is_empty() || ignored_watch_path(&relative) {
                    None
                } else {
                    Some(relative)
                }
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        let _ = app.emit("workspace-files-changed", paths);
    })
    .map_err(|error| format!("No se pudo observar la carpeta: {error}"))?;
    watcher
        .watch(&root, RecursiveMode::Recursive)
        .map_err(|error| format!("No se pudo observar la carpeta: {error}"))?;
    *slot = Some(watcher);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            app.manage(WatchState {
                watcher: Mutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_notes,
            list_folders,
            read_note,
            write_note,
            create_note,
            create_folder,
            rename_folder,
            rename_note,
            move_note,
            move_folder,
            delete_note,
            delete_folder,
            create_workspace,
            save_attachment,
            watch_workspace,
            set_note_metadata,
            lift_note_metadata,
            search_notes,
            sync_index,
            rebuild_index,
            rename_tag,
            list_synapses,
            add_synapse,
            remove_synapse,
            agent::ai_settings,
            agent::save_ai_settings,
            agent::clear_ai_key,
            agent::run_agent
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TestWorkspace(PathBuf);

    impl TestWorkspace {
        fn new() -> Self {
            static NEXT_ID: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "cerebelo-test-{}-{}-{}",
                std::process::id(),
                NEXT_ID.fetch_add(1, Ordering::Relaxed),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn as_string(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }

    impl Drop for TestWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn markdown_notes_support_create_search_edit_and_delete() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();

        let first = create_note(path.clone(), String::new(), "Mi Nota".into()).unwrap();
        let second = create_note(path.clone(), String::new(), "Mi Nota".into()).unwrap();
        assert_eq!(first.id, "mi-nota.md");
        assert_eq!(second.id, "mi-nota-2.md");
        assert_eq!(
            read_note(path.clone(), first.id.clone()).unwrap(),
            "# Mi Nota\n\n"
        );

        write_note(
            path.clone(),
            first.id.clone(),
            "# Mi Nota\n\nContenido de búsqueda".into(),
        )
        .unwrap();
        let results = list_notes(path.clone(), "BÚSQUEDA".into()).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, first.id);

        delete_note(path.clone(), first.id).unwrap();
        assert_eq!(list_notes(path, String::new()).unwrap().len(), 1);
    }

    #[test]
    fn note_operations_reject_paths_outside_the_workspace() {
        let workspace = TestWorkspace::new();
        assert!(read_note(workspace.as_string(), "../outside.md".into()).is_err());
    }

    #[test]
    fn notes_can_be_created_and_listed_in_nested_folders() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();
        let parent = create_folder(path.clone(), String::new(), "Proyectos".into()).unwrap();
        let folder = create_folder(path.clone(), parent, "Cerebelo".into()).unwrap();
        let note = create_note(path.clone(), folder.clone(), "Ideas".into()).unwrap();

        assert_eq!(note.id, "Proyectos/Cerebelo/ideas.md");
        assert_eq!(note.folder, folder);
        assert_eq!(
            read_note(path.clone(), note.id.clone()).unwrap(),
            "# Ideas\n\n"
        );
        assert_eq!(
            list_folders(path.clone()).unwrap(),
            vec!["Proyectos", "Proyectos/Cerebelo"]
        );
        assert_eq!(list_notes(path, String::new()).unwrap()[0].id, note.id);
    }

    #[test]
    fn folders_are_removed_only_when_the_delete_command_is_invoked() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();
        let folder = create_folder(path.clone(), String::new(), "Temporal".into()).unwrap();
        let note = create_note(path.clone(), folder.clone(), "Nota".into()).unwrap();

        assert!(delete_folder(path.clone(), String::new()).is_err());
        assert_eq!(
            read_note(path.clone(), note.id.clone()).unwrap(),
            "# Nota\n\n"
        );

        delete_folder(path.clone(), folder).unwrap();
        assert!(read_note(path.clone(), note.id).is_err());
        assert!(list_folders(path).unwrap().is_empty());
    }

    #[test]
    fn notes_and_folders_can_be_renamed_and_notes_moved() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();
        let note = create_note(path.clone(), String::new(), "Idea inicial".into()).unwrap();
        let renamed = rename_note(path.clone(), note.id.clone(), "Idea nueva".into()).unwrap();
        assert_eq!(renamed.id, "idea-nueva.md");
        assert_eq!(renamed.title, "Idea nueva");
        assert_eq!(
            read_note(path.clone(), renamed.id.clone()).unwrap(),
            "# Idea nueva\n\n"
        );
        assert!(read_note(path.clone(), note.id).is_err());

        let folder = create_folder(path.clone(), String::new(), "Borradores".into()).unwrap();
        let moved = move_note(path.clone(), renamed.id.clone(), folder.clone()).unwrap();
        assert_eq!(moved.id, "Borradores/idea-nueva.md");
        assert_eq!(
            read_note(path.clone(), moved.id.clone()).unwrap(),
            "# Idea nueva\n\n"
        );

        let renamed_folder = rename_folder(path.clone(), folder, "Publicadas".into()).unwrap();
        assert_eq!(renamed_folder, "Publicadas");
        assert_eq!(list_folders(path.clone()).unwrap(), vec!["Publicadas"]);
        assert!(read_note(path, "Publicadas/idea-nueva.md".into()).is_ok());
    }

    #[test]
    fn writes_are_atomic_and_readonly_files_stay_unchanged() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();
        let note = create_note(path.clone(), String::new(), "Borrador".into()).unwrap();
        write_note(path.clone(), note.id.clone(), "# Borrador\n\nOriginal".into()).unwrap();
        assert_eq!(
            read_note(path.clone(), note.id.clone()).unwrap(),
            "# Borrador\n\nOriginal"
        );
        let file = workspace.0.join(&note.id);
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();
        assert!(write_note(path, note.id.clone(), "# Borrador\n\nNuevo".into()).is_err());
        let mut restored = fs::metadata(&file).unwrap().permissions();
        restored.set_readonly(false);
        fs::set_permissions(&file, restored).unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "# Borrador\n\nOriginal"
        );
        assert!(fs::read_dir(&workspace.0).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("cerebelo-tmp")
        }));
    }

    #[test]
    fn listings_skip_hidden_tool_directories_and_still_search_full_text() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();
        let visible = create_note(path.clone(), String::new(), "Visible".into()).unwrap();
        fs::create_dir(workspace.0.join(".secret")).unwrap();
        fs::write(workspace.0.join(".secret/hidden.md"), "# Oculta\n").unwrap();
        fs::create_dir_all(workspace.0.join("node_modules/pkg")).unwrap();
        fs::write(
            workspace.0.join("node_modules/pkg/readme.md"),
            "# Dependencia\n",
        )
        .unwrap();
        fs::write(workspace.0.join("notas.txt"), "esto no es markdown").unwrap();
        let mut long = String::from("# Visible\n\nInicio\n");
        long.push_str(&"x".repeat(20_000));
        long.push_str("\npalabra-lejana\n");
        write_note(path.clone(), visible.id.clone(), long).unwrap();

        let listed = list_notes(path.clone(), String::new()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, visible.id);
        assert_eq!(listed[0].title, "Visible");
        assert_eq!(listed[0].preview, "Inicio");
        assert!(list_folders(path.clone()).unwrap().is_empty());
        let found = list_notes(path, "palabra-lejana".into()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, visible.id);
    }

    #[test]
    fn external_edit_policy_reloads_clean_notes_and_asks_when_dirty() {
        assert_eq!(decide_external_edit("a", "a", "a", "a"), ExternalEdit::Ignore);
        assert_eq!(
            decide_external_edit("a-edit", "a", "a", "a"),
            ExternalEdit::Ignore
        );
        assert_eq!(decide_external_edit("b", "a", "b", "b"), ExternalEdit::Ignore);
        assert_eq!(
            decide_external_edit("ABC", "A", "AB", "AB"),
            ExternalEdit::Ignore
        );
        assert_eq!(decide_external_edit("a", "a", "a", "b"), ExternalEdit::Reload);
        assert_eq!(
            decide_external_edit("a-edit", "a", "a", "b"),
            ExternalEdit::Ask
        );
    }

    #[test]
    fn a_new_workspace_is_an_empty_folder() {
        let parent = TestWorkspace::new();
        let created = create_workspace(parent.as_string(), "Nuevo espacio".into()).unwrap();
        let created_path = PathBuf::from(&created);
        assert!(created_path.is_dir());
        assert!(fs::read_dir(&created_path).unwrap().next().is_none());
        assert!(create_workspace(parent.as_string(), "../fuera".into()).is_err());
        let _ = fs::remove_dir(&created_path);
    }

    #[test]
    fn attachments_stay_inside_the_workspace_and_do_not_overwrite() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();
        let folder = create_folder(path.clone(), String::new(), "Notas".into()).unwrap();
        let note = create_note(path.clone(), folder, "Idea".into()).unwrap();
        let relative = save_attachment(
            path.clone(),
            note.id.clone(),
            "Foto de prueba.png".into(),
            "aGVsbG8=".into(),
            false,
        )
        .unwrap();
        assert_eq!(relative, "../Resources/Images/foto-de-prueba.png");
        assert_eq!(
            fs::read(workspace.0.join("Resources/Images/foto-de-prueba.png")).unwrap(),
            b"hello"
        );
        assert!(save_attachment(
            path.clone(),
            note.id.clone(),
            "Foto de prueba.png".into(),
            "aGVsbG8=".into(),
            false,
        )
        .is_err());
        let replaced = save_attachment(
            path.clone(),
            note.id.clone(),
            "Foto de prueba.png".into(),
            "YQ==".into(),
            true,
        )
        .unwrap();
        assert_eq!(replaced, "../Resources/Images/foto-de-prueba.png");
        assert_eq!(
            fs::read(workspace.0.join("Resources/Images/foto-de-prueba.png")).unwrap(),
            b"a"
        );
        assert!(save_attachment(path, note.id, "../secret.png".into(), "YQ==".into(), true).is_err());
        assert!(!workspace.0.join("secret.png").exists());
    }

    #[test]
    fn folders_can_move_without_entering_themselves() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();
        let parent = create_folder(path.clone(), String::new(), "Archivo".into()).unwrap();
        let folder = create_folder(path.clone(), parent, "Notas".into()).unwrap();
        let note = create_note(path.clone(), folder.clone(), "Suelta".into()).unwrap();
        let destination = create_folder(path.clone(), String::new(), "Destino".into()).unwrap();
        assert!(move_folder(path.clone(), folder.clone(), folder.clone()).is_err());
        assert!(move_folder(path.clone(), folder.clone(), format!("{folder}/hijo")).is_err());
        let moved = move_folder(path.clone(), folder, destination).unwrap();
        assert_eq!(moved, "Destino/Notas");
        assert_eq!(
            read_note(path, "Destino/Notas/suelta.md".into()).unwrap(),
            "# Suelta\n\n"
        );
        assert_eq!(note.id, "Archivo/Notas/suelta.md");
    }

    #[test]
    fn search_index_is_derived_and_can_be_rebuilt() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();
        let note = create_note(path.clone(), String::new(), "Indice".into()).unwrap();
        write_note(
            path.clone(),
            note.id.clone(),
            "# Indice\n\nuna palabra-unica-del-indice".into(),
        )
        .unwrap();
        let hits = search_notes(path.clone(), "palabra-unica-del-indice".into(), Vec::new(), String::new())
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, note.id);
        assert!(hits[0].snippet.contains("palabra-unica-del-indice") || hits[0].preview.contains("palabra-unica"));
        fs::remove_file(workspace.0.join(".cerebelo/index.db")).unwrap();
        let rebuilt = search_notes(path.clone(), "palabra-unica-del-indice".into(), Vec::new(), String::new())
            .unwrap();
        assert_eq!(rebuilt.len(), 1);
        assert_eq!(
            read_note(path, note.id).unwrap(),
            "# Indice\n\nuna palabra-unica-del-indice"
        );
    }

    #[test]
    fn metadata_stays_in_the_index_and_frontmatter_is_lifted() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();
        let note = create_note(path.clone(), String::new(), "Etiqueta".into()).unwrap();
        let original = read_note(path.clone(), note.id.clone()).unwrap();
        let stored = set_note_metadata(
            path.clone(),
            note.id.clone(),
            vec!["Vieja".into()],
            "urgent".into(),
            String::new(),
        )
        .unwrap();
        assert_eq!(stored.tags, vec!["vieja".to_string()]);
        assert_eq!(read_note(path.clone(), note.id.clone()).unwrap(), original);
        let changed = rename_tag(path.clone(), "vieja".into(), "nueva".into()).unwrap();
        assert_eq!(changed, vec![note.id.clone()]);
        assert_eq!(read_note(path.clone(), note.id.clone()).unwrap(), original);
        let listed = list_notes(path.clone(), String::new()).unwrap();
        assert_eq!(listed[0].tags, vec!["nueva".to_string()]);
        assert_eq!(listed[0].priority.as_deref(), Some("urgent"));

        write_note(
            path.clone(),
            note.id.clone(),
            "---\ntags:\n- aplicación\ncreated: 2026-12-06\nupdated: 2026-12-06\n---\n# Etiqueta\n\nCuerpo\n".into(),
        )
        .unwrap();
        let lifted = lift_note_metadata(path.clone(), String::new()).unwrap();
        assert_eq!(lifted.len(), 1);
        assert_eq!(lifted[0].content, "# Etiqueta\n\nCuerpo\n");
        assert_eq!(
            read_note(path, note.id).unwrap(),
            "# Etiqueta\n\nCuerpo\n"
        );
    }

    #[test]
    fn wikilinks_become_synapses_and_manual_links_survive_a_rebuild() {
        let workspace = TestWorkspace::new();
        let path = workspace.as_string();
        let idea = create_note(path.clone(), String::new(), "Idea".into()).unwrap();
        let other = create_note(path.clone(), String::new(), "Otra".into()).unwrap();
        write_note(path.clone(), idea.id.clone(), "# Idea\n\nVer [[Otra]].\n".into()).unwrap();
        let synapses = list_synapses(path.clone()).unwrap();
        assert_eq!(synapses.len(), 1);
        assert_eq!(synapses[0].origin, "wikilink");
        assert_eq!(synapses[0].relation_type, "connection");
        assert_eq!(synapses[0].target_id, other.id);
        let manual = add_synapse(
            path.clone(),
            idea.id.clone(),
            other.id.clone(),
            "dependency".into(),
        )
        .unwrap();
        assert_eq!(manual.origin, "manual");
        fs::remove_file(workspace.0.join(".cerebelo/index.db")).unwrap();
        let rebuilt = list_synapses(path.clone()).unwrap();
        assert_eq!(rebuilt.len(), 1);
        assert_eq!(rebuilt[0].origin, "wikilink");
        assert!(remove_synapse(path, rebuilt[0].id.clone()).is_err());
    }
}
