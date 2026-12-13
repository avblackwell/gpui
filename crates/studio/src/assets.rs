//! The project's assets: the images, fonts and other files in the folder of the open QML
//! file. Scanning, sorting files into kinds, reading image sizes and font family names,
//! and copying new files into the project. No GPUI dependency, so it is tested directly.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What kind of file an asset is, decided by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AssetKind {
    Image,
    Font,
    Sound,
    Video,
    Shader,
    Qml,
    Other,
}

impl AssetKind {
    pub fn from_path(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "svg" | "gif" | "webp" | "bmp" | "ico" | "hdr" | "ktx" => {
                Self::Image
            }
            "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2" => Self::Font,
            "wav" | "mp3" | "ogg" | "flac" | "m4a" => Self::Sound,
            "mp4" | "mov" | "webm" | "avi" | "mkv" => Self::Video,
            "frag" | "vert" | "glsl" | "qsb" => Self::Shader,
            "qml" => Self::Qml,
            _ => Self::Other,
        }
    }

    /// The folder new files of this kind are copied into.
    pub fn folder(self) -> &'static str {
        match self {
            Self::Image => "images",
            Self::Font => "fonts",
            Self::Sound => "sounds",
            Self::Video => "videos",
            Self::Shader => "shaders",
            Self::Qml | Self::Other => "assets",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Image => "Image",
            Self::Font => "Font",
            Self::Sound => "Sound",
            Self::Video => "Video",
            Self::Shader => "Shader",
            Self::Qml => "Component",
            Self::Other => "File",
        }
    }

    /// The item a dragged asset of this kind creates, if any.
    pub fn item_type(self) -> Option<&'static str> {
        match self {
            Self::Image => Some("Image"),
            Self::Font => Some("Text"),
            _ => None,
        }
    }
}

/// One file in the project.
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    /// The full path on disk.
    pub path: PathBuf,
    /// The path relative to the project folder with `/` separators, as QML refers to it.
    pub relative: String,
    pub kind: AssetKind,
    /// Pixel size, for images whose header could be read.
    pub size: Option<(u32, u32)>,
    /// The family name, for fonts that could be read.
    pub family: Option<String>,
}

impl Asset {
    pub fn file_name(&self) -> &str {
        self.relative.rsplit('/').next().unwrap_or(&self.relative)
    }

    /// The folder part of `relative`, empty at the project's top level.
    pub fn folder(&self) -> &str {
        self.relative
            .rsplit_once('/')
            .map_or("", |(folder, _)| folder)
    }
}

/// Folders that never hold assets: build output, version control and tool caches.
fn skipped(name: &str) -> bool {
    name.starts_with('.')
        || matches!(name, "target" | "node_modules" | "__pycache__")
        || name.starts_with("build")
}

const MAX_DEPTH: usize = 8;
const MAX_FILES: usize = 5000;

/// Lists the assets under `root`, sorted by folder and then name. The QML file being
/// edited is left out, as are hidden and build folders.
pub fn scan(root: &Path, exclude: Option<&Path>) -> Vec<Asset> {
    let mut assets = Vec::new();
    walk(root, root, 0, exclude, &mut assets);
    assets.sort_by(|a, b| {
        (a.folder(), a.file_name().to_lowercase()).cmp(&(b.folder(), b.file_name().to_lowercase()))
    });
    assets
}

fn walk(root: &Path, dir: &Path, depth: usize, exclude: Option<&Path>, out: &mut Vec<Asset>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if !skipped(&name) {
                walk(root, &path, depth + 1, exclude, out);
            }
        } else if kind.is_file() && !name.starts_with('.') {
            if exclude.is_some_and(|e| same_file(e, &path)) {
                continue;
            }
            if let Some(asset) = read_asset(root, &path) {
                out.push(asset);
                if out.len() >= MAX_FILES {
                    return;
                }
            }
        }
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Describes the file at `path`, which lies under `root`.
pub fn read_asset(root: &Path, path: &Path) -> Option<Asset> {
    let relative = path
        .strip_prefix(root)
        .ok()?
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    let kind = AssetKind::from_path(path);
    let size = match kind {
        AssetKind::Image => imagesize::size(path)
            .ok()
            .map(|s| (s.width as u32, s.height as u32)),
        _ => None,
    };
    let family = match kind {
        AssetKind::Font => fs::read(path).ok().and_then(|data| font_family(&data)),
        _ => None,
    };
    Some(Asset {
        path: path.to_path_buf(),
        relative,
        kind,
        size,
        family,
    })
}

/// The family name of the first face in a TrueType or OpenType font, preferring the
/// typographic family over the legacy one, as Qt does.
pub fn font_family(data: &[u8]) -> Option<String> {
    let face = ttf_parser::Face::parse(data, 0).ok()?;
    let names = face.names();
    let find = |id: u16| {
        names
            .into_iter()
            .filter(|n| n.name_id == id && n.is_unicode())
            .find_map(|n| n.to_string())
    };
    find(ttf_parser::name_id::TYPOGRAPHIC_FAMILY).or_else(|| find(ttf_parser::name_id::FAMILY))
}

/// Groups assets by folder, keeping the order of `scan`.
pub fn by_folder(assets: &[Asset]) -> BTreeMap<&str, Vec<&Asset>> {
    let mut groups: BTreeMap<&str, Vec<&Asset>> = BTreeMap::new();
    for asset in assets {
        groups.entry(asset.folder()).or_default().push(asset);
    }
    groups
}

/// Whether `asset` matches a filter typed in the Assets view: every word must appear in
/// its path or kind, ignoring case.
pub fn matches(asset: &Asset, filter: &str) -> bool {
    let haystack = format!("{} {}", asset.relative, asset.kind.label()).to_lowercase();
    filter
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

/// Copies files into the project folder: each into the folder for its kind (`images/`,
/// `fonts/` and so on) unless it is already inside the project. A name that is taken gets a
/// number. Returns the assets now in the project, in the order given.
pub fn import(root: &Path, files: &[PathBuf]) -> io::Result<Vec<Asset>> {
    let mut imported = Vec::new();
    for file in files {
        if !file.is_file() {
            continue;
        }
        let inside = file
            .canonicalize()
            .ok()
            .zip(root.canonicalize().ok())
            .is_some_and(|(f, r)| f.starts_with(r));
        let target = if inside {
            file.clone()
        } else {
            let folder = root.join(AssetKind::from_path(file).folder());
            fs::create_dir_all(&folder)?;
            let target = free_name(&folder, file);
            fs::copy(file, &target)?;
            target
        };
        let root = if inside {
            root.canonicalize()?
        } else {
            root.to_path_buf()
        };
        let target = if inside {
            target.canonicalize()?
        } else {
            target
        };
        if let Some(asset) = read_asset(&root, &target) {
            imported.push(asset);
        }
    }
    Ok(imported)
}

/// A path in `folder` with `file`'s name, numbered (`logo-2.png`) when the name is taken.
fn free_name(folder: &Path, file: &Path) -> PathBuf {
    let name = file.file_name().unwrap_or_default();
    let candidate = folder.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let ext = file
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| folder.join(format!("{stem}-{n}{ext}")))
        .find(|p| !p.exists())
        .expect("a free name")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The smallest valid PNG header: an 8-byte signature and an IHDR chunk of 3 × 2.
    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut data = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        data.extend_from_slice(&13u32.to_be_bytes());
        data.extend_from_slice(b"IHDR");
        data.extend_from_slice(&width.to_be_bytes());
        data.extend_from_slice(&height.to_be_bytes());
        data.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        data
    }

    #[test]
    fn scans_kinds_folders_and_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("images/icons")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("build-debug")).unwrap();
        fs::write(root.join("images/logo.png"), png(3, 2)).unwrap();
        fs::write(root.join("images/icons/b.svg"), "<svg/>").unwrap();
        fs::write(root.join("click.wav"), "").unwrap();
        fs::write(root.join("Screen01.qml"), "Item {}").unwrap();
        fs::write(root.join("Button.qml"), "Item {}").unwrap();
        fs::write(root.join(".git/HEAD"), "").unwrap();
        fs::write(root.join("build-debug/x.png"), "").unwrap();

        let assets = scan(root, Some(&root.join("Screen01.qml")));
        let names: Vec<_> = assets.iter().map(|a| a.relative.as_str()).collect();
        assert_eq!(
            names,
            [
                "Button.qml",
                "click.wav",
                "images/logo.png",
                "images/icons/b.svg"
            ]
        );
        assert_eq!(assets[2].kind, AssetKind::Image);
        assert_eq!(assets[2].size, Some((3, 2)));
        assert_eq!(assets[2].file_name(), "logo.png");
        assert_eq!(assets[2].folder(), "images");
        assert_eq!(assets[1].kind, AssetKind::Sound);
        assert_eq!(assets[0].kind, AssetKind::Qml);

        let groups = by_folder(&assets);
        assert_eq!(
            groups.keys().copied().collect::<Vec<_>>(),
            ["", "images", "images/icons"]
        );

        assert!(matches(&assets[2], "LOGO"));
        assert!(matches(&assets[2], "images png"));
        assert!(matches(&assets[1], "sound"));
        assert!(!matches(&assets[1], "logo"));
    }

    #[test]
    fn imports_into_kind_folders_and_numbers_clashes() {
        let project = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let logo = outside.path().join("logo.png");
        fs::write(&logo, png(10, 20)).unwrap();
        let font = outside.path().join("Brand.ttf");
        fs::write(&font, b"not a font").unwrap();

        let first = import(project.path(), &[logo.clone(), font]).unwrap();
        assert_eq!(first[0].relative, "images/logo.png");
        assert_eq!(first[0].size, Some((10, 20)));
        assert_eq!(first[1].relative, "fonts/Brand.ttf");
        assert_eq!(first[1].family, None);

        let second = import(project.path(), &[logo]).unwrap();
        assert_eq!(second[0].relative, "images/logo-2.png");

        // A file already in the project is not copied again.
        let inside = project.path().join("images/logo.png");
        let again = import(project.path(), &[inside]).unwrap();
        assert_eq!(again[0].relative, "images/logo.png");
        assert_eq!(
            fs::read_dir(project.path().join("images")).unwrap().count(),
            2
        );
    }

    #[test]
    fn reads_font_family_names() {
        // Any system font will do; skip quietly where none is installed.
        let candidates = [
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
        ];
        let Some(data) = candidates.iter().find_map(|p| fs::read(p).ok()) else {
            return;
        };
        let family = font_family(&data).unwrap();
        assert!(family == "DejaVu Sans" || family == "Arial", "{family}");
        assert_eq!(font_family(b"junk"), None);
    }
}
