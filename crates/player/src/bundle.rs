//! A design packed into one file, to run where its folder is not: in the browser, or
//! sent to someone. It holds every file of the design's project (its `.qml` files,
//! components, scripts, images and fonts) and which one to start.
//!
//! The format: the bytes `QMLBUNDLE1\n`, then the main file's path, then each file's
//! path and bytes. A path is a little-endian `u32` length and UTF-8 text, relative to the
//! project folder with `/` between names; a file's bytes are a little-endian `u64` length
//! and the bytes.

use std::path::{Path, PathBuf};

/// The suffix of bundle files.
pub const EXTENSION: &str = "qmlbundle";

const MAGIC: &[u8] = b"QMLBUNDLE1\n";

/// Where a bundle's files are put when it is opened, so their paths do not meet real ones.
pub const ROOT: &str = "/bundle";

/// Files by their paths, with their bytes.
pub type Files<P> = Vec<(P, Vec<u8>)>;

/// Files larger than this are left out: they are not part of a design.
const LARGEST: u64 = 64 << 20;

/// The files of the project that `main` belongs to, by their paths relative to the
/// project folder, and `main`'s path among them. Hidden folders and build folders are
/// left out.
pub fn collect(main: &Path) -> std::io::Result<(String, Files<String>)> {
    let dir = main.parent().unwrap_or(Path::new("."));
    let root = scene::components::project_root(dir);
    let relative = |path: &Path| -> Option<String> {
        let rest = path.strip_prefix(&root).ok()?;
        let parts: Vec<_> = rest
            .components()
            .map(|c| c.as_os_str().to_str().map(str::to_string))
            .collect::<Option<_>>()?;
        Some(parts.join("/"))
    };
    let main_path = relative(main).ok_or_else(|| {
        std::io::Error::other(format!("{} is not in its project folder", main.display()))
    })?;
    let mut files = Vec::new();
    let mut stack = vec![(root.clone(), 0)];
    while let Some((folder, depth)) = stack.pop() {
        for entry in std::fs::read_dir(&folder)?.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < 8 && !name.starts_with("build") && name != "target" {
                    stack.push((path, depth + 1));
                }
            } else if entry.metadata().is_ok_and(|m| m.len() <= LARGEST)
                && path.extension().is_none_or(|e| e != EXTENSION)
            {
                if let (Some(rel), Ok(bytes)) = (relative(&path), std::fs::read(&path)) {
                    files.push((rel, bytes));
                }
            }
        }
    }
    files.sort();
    Ok((main_path, files))
}

/// `files` and the main file's path as a bundle.
pub fn write(main: &str, files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let path = |out: &mut Vec<u8>, path: &str| {
        out.extend((path.len() as u32).to_le_bytes());
        out.extend(path.as_bytes());
    };
    path(&mut out, main);
    for (name, bytes) in files {
        path(&mut out, name);
        out.extend((bytes.len() as u64).to_le_bytes());
        out.extend(bytes);
    }
    out
}

/// Reads a bundle a piece at a time.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.0.len() < n {
            return Err("the bundle is cut short".into());
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    fn path(&mut self) -> Result<PathBuf, String> {
        let n = u32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")) as usize;
        let text = std::str::from_utf8(self.take(n)?).map_err(|_| "a path is not text")?;
        if text.split('/').any(|part| part == ".." || part.is_empty()) {
            return Err(format!("{text} is not a path in the bundle"));
        }
        Ok(Path::new(ROOT).join(text))
    }
}

/// The main file's path and the files in a bundle, placed under [`ROOT`].
pub fn read(bytes: &[u8]) -> Result<(PathBuf, Files<PathBuf>), String> {
    let rest = bytes
        .strip_prefix(MAGIC)
        .ok_or("this is not a design bundle")?;
    let mut cursor = Cursor(rest);
    let main = cursor.path()?;
    let mut files = Vec::new();
    while !cursor.0.is_empty() {
        let name = cursor.path()?;
        let n = u64::from_le_bytes(cursor.take(8)?.try_into().expect("8 bytes")) as usize;
        files.push((name, cursor.take(n)?.to_vec()));
    }
    Ok((main, files))
}

/// Opens a bundle: its files become readable (see [`scene::files`]) and the main file's
/// path is returned.
pub fn open(bytes: &[u8]) -> Result<PathBuf, String> {
    let (main, files) = read(bytes)?;
    scene::files::provide(files);
    Ok(main)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundles_hold_a_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(
            root.join("App.qmlproject"),
            "Project { mainFile: \"content/App.qml\" }",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("content/images")).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "x").unwrap();
        std::fs::write(root.join("content/App.qml"), "import QtQuick\nItem {}\n").unwrap();
        std::fs::write(root.join("content/images/a.png"), [0u8, 1, 2]).unwrap();
        let (main, files) = collect(&root.join("content/App.qml")).unwrap();
        assert_eq!(main, "content/App.qml");
        let names: Vec<_> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            ["App.qmlproject", "content/App.qml", "content/images/a.png"]
        );

        let bytes = write(&main, &files);
        let (main, read) = read(&bytes).unwrap();
        assert_eq!(main, Path::new(ROOT).join("content/App.qml"));
        assert_eq!(read.len(), 3);
        assert_eq!(
            read[2],
            (Path::new(ROOT).join("content/images/a.png"), vec![0, 1, 2])
        );
        assert!(super::read(b"nope").is_err());
        assert!(super::read(&bytes[..bytes.len() - 1]).is_err());
    }
}
