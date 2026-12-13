//! Recent projects: the projects (or, outside a project, the files) opened lately, newest
//! first, kept in the config folder for the Welcome page.

use std::path::{Path, PathBuf};

use crate::panels::files::{project_file, project_root};

/// How many entries are kept.
pub const LIMIT: usize = 10;

pub struct RecentProjects {
    file: Option<PathBuf>,
    entries: Vec<PathBuf>,
}

/// The default file, or `None` if there is no home folder.
pub fn default_path() -> Option<PathBuf> {
    crate::dock::workspaces::default_path().map(|p| p.with_file_name("recent.json"))
}

/// What to remember for an opened file: its project file, or the file itself.
pub fn entry_for(file: &Path) -> PathBuf {
    project_root(file)
        .and_then(|root| project_file(&root))
        .unwrap_or_else(|| file.to_path_buf())
}

/// The name and folder shown for an entry.
pub fn describe(entry: &Path) -> (String, String) {
    let name = if entry.extension().is_some_and(|e| e == "qmlproject") {
        entry.file_stem()
    } else {
        entry.file_name()
    }
    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let folder = entry
        .parent()
        .map_or_else(String::new, |p| p.display().to_string());
    (name, folder)
}

impl RecentProjects {
    /// Reads the list from `file`; a missing or unreadable file gives an empty list. With
    /// `None`, nothing is read or written.
    pub fn load(file: Option<PathBuf>) -> Self {
        let entries = file
            .as_deref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|text| serde_json::from_str::<Vec<PathBuf>>(&text).ok())
            .unwrap_or_default();
        Self { file, entries }
    }

    pub fn entries(&self) -> &[PathBuf] {
        &self.entries
    }

    /// Puts `entry` first and saves the list.
    pub fn record(&mut self, entry: PathBuf) {
        if self.entries.first() == Some(&entry) {
            return;
        }
        self.entries.retain(|e| *e != entry);
        self.entries.insert(0, entry);
        self.entries.truncate(LIMIT);
        self.save();
    }

    /// Drops `entry`, such as a project that no longer exists, and saves the list.
    pub fn remove(&mut self, entry: &Path) {
        self.entries.retain(|e| e != entry);
        self.save();
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(&self.entries) {
            let _ = std::fs::write(file, text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_entries_are_newest_first_unique_limited_and_saved() {
        let dir = std::env::temp_dir().join(format!("studio-recent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("recent.json");
        let mut recent = RecentProjects::load(Some(file.clone()));
        assert!(recent.entries().is_empty());
        for i in 0..12 {
            recent.record(PathBuf::from(format!("/p/{i}.qml")));
        }
        recent.record(PathBuf::from("/p/5.qml"));
        assert_eq!(recent.entries().len(), LIMIT);
        assert_eq!(recent.entries()[0], PathBuf::from("/p/5.qml"));
        assert_eq!(recent.entries()[1], PathBuf::from("/p/11.qml"));
        recent.remove(Path::new("/p/11.qml"));
        let back = RecentProjects::load(Some(file));
        assert_eq!(back.entries(), recent.entries());
        assert_eq!(
            describe(Path::new("/a/Demo/Demo.qmlproject")),
            ("Demo".to_string(), "/a/Demo".to_string())
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
