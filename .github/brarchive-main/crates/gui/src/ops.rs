//! File operations behind the GUI. They mirror the behaviour of the CLI
//! (`encode`, `decode`, `list`) but return errors instead of exiting, and
//! report progress through a log callback so they can run on a worker thread.

use brarchive::SerializeOptions;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Name of the archive under `__brarchive/` that holds the files from the
/// pack's top-level directory (same constant the CLI uses).
pub const ROOT_ARCHIVE: &str = "__root__.brarchive";

pub type OpResult<T> = Result<T, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct EncodeOptions {
    pub recursive: bool,
    pub dedup: bool,
    pub delete_source: bool,
    pub skip_root: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DecodeOptions {
    pub recursive: bool,
    pub pretty: bool,
    pub overwrite: bool,
    pub delete_source: bool,
}

fn io_err(what: &str, path: &Path, err: impl std::fmt::Display) -> String {
    format!("{what} \"{}\": {err}", path.display())
}

/// Default output for `decode`: next to the archive (single file) or the pack
/// itself (recursive).
pub fn default_decode_out(path: &Path, recursive: bool) -> PathBuf {
    if recursive {
        return path.to_path_buf();
    }
    let stem = path
        .file_stem()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| "brarchive".into());
    match path.parent() {
        Some(parent) => parent.join(stem),
        None => PathBuf::from(stem),
    }
}

/// Default output for `encode`: a `.brarchive` next to the input (single) or
/// the pack itself (recursive, archives go to `<pack>/__brarchive/`).
pub fn default_encode_out(path: &Path, recursive: bool) -> PathBuf {
    if recursive {
        return path.to_path_buf();
    }
    let base = if path.is_dir() {
        path.file_name()
    } else {
        path.file_stem()
    };
    let name = base
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "brarchive".to_string());
    let file = format!("{name}.brarchive");
    match path.parent() {
        Some(parent) => parent.join(file),
        None => PathBuf::from(file),
    }
}

fn add_extension_if_missing(mut path: PathBuf, extension: &str) -> PathBuf {
    if path.extension().is_none() {
        path.set_extension(extension);
    }
    path
}

/// `<path>.brarchive`, always appending (so `textures.v2` becomes
/// `textures.v2.brarchive` instead of being left without the extension).
fn with_archive_suffix(path: PathBuf) -> PathBuf {
    let mut os = path.into_os_string();
    os.push(".brarchive");
    PathBuf::from(os)
}

fn read_dir_sorted(dir: &Path) -> OpResult<Vec<PathBuf>> {
    let mut paths = fs::read_dir(dir)
        .map_err(|e| io_err("No se pudo leer el directorio", dir, e))?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<Vec<PathBuf>, std::io::Error>>()
        .map_err(|e| io_err("No se pudo leer el directorio", dir, e))?;
    paths.sort();
    Ok(paths)
}

fn is_brarchive(path: &Path) -> bool {
    path.is_file() && path.extension().and_then(OsStr::to_str) == Some("brarchive")
}

// ---------------------------------------------------------------------------
// Encode
// ---------------------------------------------------------------------------

pub fn run_encode(
    path: &Path,
    out: &Path,
    opts: EncodeOptions,
    log: &mut dyn FnMut(Level, String),
) -> OpResult<()> {
    if opts.recursive {
        let archive_root = out.join("__brarchive");
        let mut count = 0usize;
        encode_recursive(path, path, &archive_root, opts, log, &mut count)?;
        log(
            Level::Ok,
            format!("Paquete codificado: {count} archivo(s) .brarchive creados."),
        );
        Ok(())
    } else {
        let out = add_extension_if_missing(out.to_path_buf(), "brarchive");
        encode_single(path, &out, opts, log)
    }
}

fn encode_single(
    path: &Path,
    out: &Path,
    opts: EncodeOptions,
    log: &mut dyn FnMut(Level, String),
) -> OpResult<()> {
    if !path.exists() {
        return Err(format!("La entrada \"{}\" no existe", path.display()));
    }
    if out.exists() {
        return Err(format!(
            "La salida \"{}\" ya existe (elige otro nombre o bórrala)",
            out.display()
        ));
    }

    let mut map: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    if path.is_dir() {
        for p in read_dir_sorted(path)? {
            if !p.is_file() {
                continue;
            }
            let name = p
                .file_name()
                .and_then(OsStr::to_str)
                .ok_or_else(|| format!("Nombre de archivo no UTF-8: \"{}\"", p.display()))?
                .to_string();
            let content = fs::read(&p).map_err(|e| io_err("No se pudo leer", &p, e))?;
            map.insert(name, content);
        }
    } else {
        let name = path
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or_else(|| format!("Nombre de archivo no UTF-8: \"{}\"", path.display()))?
            .to_string();
        let content = fs::read(path).map_err(|e| io_err("No se pudo leer", path, e))?;
        map.insert(name, content);
    }

    let entry_count = map.len();
    let archive = brarchive::serialize_with(map, SerializeOptions { dedup: opts.dedup })
        .map_err(|e| format!("Error al codificar: {e}"))?;

    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| io_err("No se pudo crear el directorio", parent, e))?;
        }
    }
    fs::write(out, &archive).map_err(|e| io_err("No se pudo escribir", out, e))?;
    log(
        Level::Info,
        format!(
            "Codificado \"{}\" ({entry_count} entradas, {} bytes)",
            out.display(),
            archive.len()
        ),
    );

    if opts.delete_source {
        let result = if path.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        };
        if let Err(e) = result {
            log(
                Level::Warn,
                io_err("No se pudo borrar el origen", path, e),
            );
        }
    }
    Ok(())
}

/// Encode every directory under `source_root` into its own archive below
/// `archive_root`, mirroring the directory tree. Files in `source_root`
/// itself go to `__root__.brarchive` unless `skip_root` is set.
fn encode_recursive(
    source_root: &Path,
    current: &Path,
    archive_root: &Path,
    opts: EncodeOptions,
    log: &mut dyn FnMut(Level, String),
    count: &mut usize,
) -> OpResult<()> {
    let is_root = current == source_root;
    let mut subdirs: Vec<PathBuf> = Vec::new();
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();

    for p in read_dir_sorted(current)? {
        if p.is_dir() {
            if p.file_name().and_then(OsStr::to_str) != Some("__brarchive") {
                subdirs.push(p);
            }
        } else if p.is_file() {
            let name = match p.file_name().and_then(OsStr::to_str) {
                Some(n) => n.to_string(),
                None => {
                    log(
                        Level::Warn,
                        format!("Se omite (nombre no UTF-8): \"{}\"", p.display()),
                    );
                    continue;
                }
            };
            match fs::read(&p) {
                Ok(content) => {
                    files.insert(name, content);
                }
                Err(e) => log(
                    Level::Warn,
                    io_err("Se omite archivo ilegible", &p, e),
                ),
            }
        }
    }

    if is_root && opts.skip_root {
        files.clear();
    }

    if !files.is_empty() {
        let archive_path = if is_root {
            archive_root.join(ROOT_ARCHIVE)
        } else {
            let relative = current.strip_prefix(source_root).unwrap_or(Path::new(""));
            with_archive_suffix(archive_root.join(relative))
        };

        if let Some(parent) = archive_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| io_err("No se pudo crear el directorio", parent, e))?;
        }

        let names: Vec<String> = files.keys().cloned().collect();
        let archive = brarchive::serialize_with(files, SerializeOptions { dedup: opts.dedup })
            .map_err(|e| format!("Error al codificar \"{}\": {e}", current.display()))?;
        fs::write(&archive_path, &archive)
            .map_err(|e| io_err("No se pudo escribir", &archive_path, e))?;
        *count += 1;
        log(
            Level::Info,
            format!("Codificado \"{}\"", archive_path.display()),
        );

        if opts.delete_source {
            for name in names {
                let file_path = current.join(&name);
                if let Err(e) = fs::remove_file(&file_path) {
                    log(
                        Level::Warn,
                        io_err("No se pudo borrar", &file_path, e),
                    );
                }
            }
        }
    }

    for subdir in subdirs {
        encode_recursive(source_root, &subdir, archive_root, opts, log, count)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Decode
// ---------------------------------------------------------------------------

pub fn run_decode(
    path: &Path,
    out: &Path,
    opts: DecodeOptions,
    log: &mut dyn FnMut(Level, String),
) -> OpResult<()> {
    if opts.recursive {
        let archive_root = path.join("__brarchive");
        if !archive_root.is_dir() {
            return Err(format!(
                "No se encontró la carpeta __brarchive/ dentro de \"{}\"",
                path.display()
            ));
        }
        let mut count = 0usize;
        decode_recursive(&archive_root, &archive_root, out, opts, log, &mut count)?;
        log(
            Level::Ok,
            format!("Paquete decodificado: {count} archivo(s) .brarchive procesados."),
        );
        Ok(())
    } else {
        decode_single(path, out, opts, log)
    }
}

/// An entry name is safe when it is a plain relative path (no `..`, no
/// absolute paths, no drive prefixes), so a crafted archive can't write
/// outside the output folder.
fn is_safe_entry_name(name: &str) -> bool {
    !name.is_empty()
        && Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Pretty-print `contents` if it parses as JSON; otherwise return it untouched
/// so binary entries (e.g. compiled MCB blobs) stay byte-for-byte identical.
fn prettify_json(contents: Vec<u8>) -> Vec<u8> {
    match serde_json::from_slice::<serde_json::Value>(&contents) {
        Ok(value) => serde_json::to_vec_pretty(&value).unwrap_or(contents),
        Err(_) => contents,
    }
}

fn decode_single(
    path: &Path,
    out: &Path,
    opts: DecodeOptions,
    log: &mut dyn FnMut(Level, String),
) -> OpResult<()> {
    if !path.is_file() {
        return Err(format!(
            "La entrada \"{}\" no es un archivo .brarchive (¿es una carpeta de paquete? activa el modo paquete)",
            path.display()
        ));
    }
    let data = fs::read(path).map_err(|e| io_err("No se pudo leer", path, e))?;
    let archive: BTreeMap<String, Vec<u8>> = brarchive::deserialize(&data)
        .map_err(|e| format!("Error al decodificar \"{}\": {e}", path.display()))?;

    if out.exists() && !out.is_dir() {
        return Err(format!(
            "La salida \"{}\" existe y no es una carpeta",
            out.display()
        ));
    }

    if let Some(bad) = archive.keys().find(|name| !is_safe_entry_name(name)) {
        return Err(format!(
            "El archivo \"{}\" contiene una ruta insegura ({bad:?}); no se extrajo nada",
            path.display()
        ));
    }

    if !opts.overwrite {
        let existing: Vec<PathBuf> = archive
            .keys()
            .map(|name| out.join(name))
            .filter(|p| p.exists())
            .collect();
        if !existing.is_empty() {
            let mut msg = format!(
                "{} archivo(s) ya existen en \"{}\" y no se sobrescribirán (activa \"Sobrescribir\"):",
                existing.len(),
                out.display()
            );
            for p in existing.iter().take(10) {
                msg.push_str(&format!("\n  {}", p.display()));
            }
            if existing.len() > 10 {
                msg.push_str(&format!("\n  ... y {} más", existing.len() - 10));
            }
            return Err(msg);
        }
    }

    fs::create_dir_all(out).map_err(|e| io_err("No se pudo crear la carpeta", out, e))?;

    let total = archive.len();
    for (name, contents) in archive {
        let dest = out.join(&name);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| io_err("No se pudo crear el directorio", parent, e))?;
        }
        let contents = if opts.pretty {
            prettify_json(contents)
        } else {
            contents
        };
        fs::write(&dest, contents).map_err(|e| io_err("No se pudo escribir", &dest, e))?;
        log(Level::Info, format!("Decodificado {name:?}"));
    }
    log(
        Level::Info,
        format!("\"{}\": {total} entrada(s) extraídas en \"{}\"", path.display(), out.display()),
    );

    if opts.delete_source {
        if let Err(e) = fs::remove_file(path) {
            log(
                Level::Warn,
                io_err("No se pudo borrar el origen", path, e),
            );
        }
    }
    Ok(())
}

fn decode_recursive(
    archive_root: &Path,
    current: &Path,
    out_root: &Path,
    opts: DecodeOptions,
    log: &mut dyn FnMut(Level, String),
    count: &mut usize,
) -> OpResult<()> {
    for p in read_dir_sorted(current)? {
        if p.is_dir() {
            decode_recursive(archive_root, &p, out_root, opts, log, count)?;
        } else if is_brarchive(&p) {
            let relative = p.strip_prefix(archive_root).unwrap_or(&p);
            let out_dir = if relative == Path::new(ROOT_ARCHIVE) {
                out_root.to_path_buf()
            } else {
                out_root.join(relative.with_extension(""))
            };
            if out_dir.starts_with(archive_root) {
                log(
                    Level::Warn,
                    format!(
                        "Se omite \"{}\": la salida \"{}\" chocaría con __brarchive/",
                        p.display(),
                        out_dir.display()
                    ),
                );
                continue;
            }
            decode_single(&p, &out_dir, opts, log)?;
            *count += 1;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// List
// ---------------------------------------------------------------------------

pub fn run_list(
    path: &Path,
    recursive: bool,
    log: &mut dyn FnMut(Level, String),
) -> OpResult<()> {
    if recursive {
        let archive_root = path.join("__brarchive");
        if !archive_root.is_dir() {
            return Err(format!(
                "No se encontró la carpeta __brarchive/ dentro de \"{}\"",
                path.display()
            ));
        }
        list_recursive(&archive_root, &archive_root, log)
    } else {
        list_single(path, log).map(|_| ())
    }
}

fn list_single(path: &Path, log: &mut dyn FnMut(Level, String)) -> OpResult<usize> {
    if !path.is_file() {
        return Err(format!(
            "La entrada \"{}\" no es un archivo .brarchive (¿es una carpeta de paquete? activa el modo paquete)",
            path.display()
        ));
    }
    let data = fs::read(path).map_err(|e| io_err("No se pudo leer", path, e))?;
    let entries = brarchive::entries(&data)
        .map_err(|e| format!("Error al leer \"{}\": {e}", path.display()))?;
    let mut count = 0usize;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Error al leer \"{}\": {e}", path.display()))?;
        log(
            Level::Info,
            format!("  {}  ({} bytes)", entry.name, entry.range.len()),
        );
        count += 1;
    }
    log(Level::Ok, format!("{count} entrada(s)"));
    Ok(count)
}

fn list_recursive(
    archive_root: &Path,
    current: &Path,
    log: &mut dyn FnMut(Level, String),
) -> OpResult<()> {
    for p in read_dir_sorted(current)? {
        if p.is_dir() {
            list_recursive(archive_root, &p, log)?;
        } else if is_brarchive(&p) {
            let relative = p.strip_prefix(archive_root).unwrap_or(&p);
            log(Level::Info, format!("{}:", relative.display()));
            list_single(&p, log)?;
        }
    }
    Ok(())
}
