//! Run Project: the whole project started from its files on disk in the Design Player's
//! window (see [`crate::player_window`]), as Qt Design Studio's Run button does. Unlike
//! Live Preview, which shows the open file as edited, this starts the project's
//! `mainFile` (or the open file outside a project), and runs until stopped or closed.

use std::path::{Path, PathBuf};

/// What to start: the file and the folders to pass as import paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub file: PathBuf,
    pub dir: PathBuf,
    pub imports: Vec<PathBuf>,
}

/// The `importPaths` of a `.qmlproject`, relative to its folder.
fn import_paths(project_file: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(project_file) else {
        return Vec::new();
    };
    text.lines()
        .find_map(|line| {
            let rest = line.trim().strip_prefix("importPaths")?.trim_start();
            let list = rest.strip_prefix(':')?.trim();
            let list = list.strip_prefix('[')?.split(']').next()?;
            Some(
                list.split(',')
                    .map(|p| p.trim().trim_matches('"').to_string())
                    .filter(|p| !p.is_empty())
                    .collect(),
            )
        })
        .unwrap_or_default()
}

/// What Run starts for the open file at `path`: its project's main file with the
/// project's imports, or the file itself.
pub fn target(path: &Path) -> Target {
    match crate::handoff::find_project(path) {
        Some(project) => {
            let dir = project.parent().map(Path::to_path_buf).unwrap_or_default();
            Target {
                file: dir.join(crate::handoff::main_file(&project)),
                imports: import_paths(&project)
                    .into_iter()
                    .map(|p| dir.join(p))
                    .collect(),
                dir,
            }
        }
        None => Target {
            file: path.to_path_buf(),
            dir: path.parent().map(Path::to_path_buf).unwrap_or_default(),
            imports: Vec::new(),
        },
    }
}

/// Back and forward through the files shown, like a browser's history.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Visits {
    paths: Vec<PathBuf>,
    /// The index of the file shown now.
    at: usize,
}

impl Visits {
    /// Records that `path` is shown. Walking back and forward does not record.
    pub fn visit(&mut self, path: &Path) {
        if self.paths.get(self.at).is_some_and(|p| p == path) {
            return;
        }
        if !self.paths.is_empty() {
            self.paths.truncate(self.at + 1);
        }
        self.paths.push(path.to_path_buf());
        self.at = self.paths.len() - 1;
    }

    pub fn back(&self) -> Option<&Path> {
        self.at
            .checked_sub(1)
            .and_then(|i| self.paths.get(i))
            .map(PathBuf::as_path)
    }

    pub fn forward(&self) -> Option<&Path> {
        self.paths.get(self.at + 1).map(PathBuf::as_path)
    }

    /// Steps back (`-1`) or forward (`1`), returning the file to show.
    pub fn step(&mut self, by: isize) -> Option<PathBuf> {
        let next = self.at.checked_add_signed(by)?;
        let path = self.paths.get(next)?.clone();
        self.at = next;
        Some(path)
    }

    /// Forgets a file that was closed.
    pub fn forget(&mut self, path: &Path) {
        let before = self.paths[..self.at.min(self.paths.len())]
            .iter()
            .filter(|p| *p == path)
            .count();
        self.paths.retain(|p| p != path);
        self.at = self
            .at
            .saturating_sub(before)
            .min(self.paths.len().saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_starts_the_projects_main_file_with_its_imports() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("Demo.qmlproject"),
            "import QmlProject\n\nProject {\n    mainFile: \"content/App.qml\"\n    importPaths: [ \"imports\", \".\" ]\n}\n",
        )
        .unwrap();
        std::fs::create_dir(dir.path().join("content")).unwrap();
        let screen = dir.path().join("content/Screen01.ui.qml");
        std::fs::write(&screen, "import QtQuick\nItem {}\n").unwrap();
        let t = target(&screen);
        assert_eq!(t.file, dir.path().join("content/App.qml"));
        assert_eq!(t.dir, dir.path());
        assert_eq!(
            t.imports,
            vec![dir.path().join("imports"), dir.path().join(".")]
        );
        // Outside a project, the file runs on its own.
        let loose = tempfile::tempdir().unwrap();
        let file = loose.path().join("Loose.qml");
        assert_eq!(target(&file).file, file);
    }

    #[test]
    fn visits_go_back_and_forward() {
        let (a, b, c) = (
            Path::new("/a.qml"),
            Path::new("/b.qml"),
            Path::new("/c.qml"),
        );
        let mut visits = Visits::default();
        assert_eq!(visits.back(), None);
        visits.visit(a);
        visits.visit(b);
        visits.visit(c);
        assert_eq!(visits.back(), Some(b));
        assert_eq!(visits.step(-1).as_deref(), Some(b));
        assert_eq!(visits.forward(), Some(c));
        // Showing another file from the middle drops what was ahead.
        visits.visit(a);
        assert_eq!(visits.forward(), None);
        assert_eq!(visits.back(), Some(b));
        visits.forget(b);
        assert_eq!(visits.back(), Some(a));
        assert_eq!(visits.step(-1).as_deref(), Some(a));
        assert_eq!(visits.step(-1), None);
    }
}
