//! Reading the files a design uses: its `.qml` files, components, scripts and images.
//! They come from disk, or from files handed over in memory first, as the browser
//! player has them from a bundle.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::SystemTime;

fn memory() -> &'static RwLock<BTreeMap<PathBuf, Arc<[u8]>>> {
    static FILES: OnceLock<RwLock<BTreeMap<PathBuf, Arc<[u8]>>>> = OnceLock::new();
    FILES.get_or_init(Default::default)
}

fn not_found(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("{} not found", path.display()),
    )
}

/// Makes `files` readable at their paths, in place of anything on disk there.
pub fn provide(files: impl IntoIterator<Item = (PathBuf, Vec<u8>)>) {
    let mut memory = memory().write().expect("files lock");
    for (path, bytes) in files {
        memory.insert(path, bytes.into());
    }
}

/// A file's bytes.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    if let Some(bytes) = memory().read().expect("files lock").get(path) {
        return Ok(bytes.to_vec());
    }
    std::fs::read(path)
}

/// A file's text.
pub fn read_to_string(path: &Path) -> io::Result<String> {
    if let Some(bytes) = memory().read().expect("files lock").get(path) {
        return String::from_utf8(bytes.to_vec())
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err));
    }
    std::fs::read_to_string(path)
}

/// When a file last changed, for caches: `None` for files in memory, which do not.
pub fn modified(path: &Path) -> Option<SystemTime> {
    if memory().read().expect("files lock").contains_key(path) {
        return None;
    }
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Whether `path` is a file.
pub fn is_file(path: &Path) -> bool {
    memory().read().expect("files lock").contains_key(path) || path.is_file()
}

/// Whether `path` is a folder: one on disk, or one that files in memory are in.
pub fn is_dir(path: &Path) -> bool {
    path.is_dir()
        || memory()
            .read()
            .expect("files lock")
            .keys()
            .any(|file| file.starts_with(path) && file != path)
}

/// The files and folders in `dir`, by their full paths, sorted.
pub fn read_dir(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out: Vec<PathBuf> = Vec::new();
    for file in memory().read().expect("files lock").keys() {
        let Ok(rest) = file.strip_prefix(dir) else {
            continue;
        };
        if let Some(first) = rest.components().next() {
            out.push(dir.join(first));
        }
    }
    let disk = std::fs::read_dir(dir);
    if out.is_empty() {
        disk.as_ref().map_err(|_| not_found(dir))?;
    }
    if let Ok(entries) = disk {
        out.extend(entries.flatten().map(|entry| entry.path()));
    }
    out.sort();
    out.dedup();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_in_memory_read_and_list() {
        let dir = PathBuf::from("/in-memory-test/design");
        provide([
            (dir.join("Main.qml"), b"Item {}".to_vec()),
            (dir.join("images/logo.png"), vec![1, 2, 3]),
        ]);
        assert_eq!(read_to_string(&dir.join("Main.qml")).unwrap(), "Item {}");
        assert_eq!(read(&dir.join("images/logo.png")).unwrap(), [1, 2, 3]);
        assert_eq!(
            read_dir(&dir).unwrap(),
            [dir.join("Main.qml"), dir.join("images")]
        );
        assert!(is_dir(&dir.join("images")) && is_file(&dir.join("Main.qml")));
        assert!(read_dir(&dir.join("nothing")).is_err());
        assert_eq!(modified(&dir.join("Main.qml")), None);
    }
}
