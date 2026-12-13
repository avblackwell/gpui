//! Run Project: the whole project started in the QML runtime from its files on disk, as
//! Qt Design Studio's Run button does. Unlike Live Preview, which shows the open file as
//! edited, this starts the project's `mainFile` (or the open file outside a project) with
//! the project's import paths, and runs until stopped or closed.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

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

#[derive(Default)]
pub struct Runner {
    child: Option<Child>,
}

impl Runner {
    pub fn is_running(&mut self) -> bool {
        match &mut self.child {
            Some(child) => match child.try_wait() {
                Ok(None) => true,
                _ => {
                    self.child = None;
                    false
                }
            },
            None => false,
        }
    }

    /// Starts `target` in `runtime`, sending what it prints to `sink`.
    pub fn start(
        &mut self,
        runtime: Option<PathBuf>,
        target: &Target,
        sink: crate::output::Sink,
    ) -> Result<(), String> {
        let runtime = runtime.ok_or_else(|| {
            "No QML runtime found. Install Qt 6 and put qml on the PATH, or set QML_RUNTIME."
                .to_string()
        })?;
        if !target.file.is_file() {
            return Err(format!(
                "The project's main file {} does not exist.",
                target.file.display()
            ));
        }
        self.stop();
        let mut command = Command::new(&runtime);
        if std::env::var_os("QT_QUICK_CONTROLS_STYLE").is_none() {
            command.env(
                "QT_QUICK_CONTROLS_STYLE",
                crate::controls_paint::current().name(),
            );
        }
        for import in &target.imports {
            command.arg("-I").arg(import);
        }
        let mut child = command
            .arg(&target.file)
            .current_dir(&target.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Could not start {}: {e}", runtime.display()))?;
        sink.lock().unwrap().push(crate::output::Line {
            source: crate::output::Source::Preview,
            error: false,
            text: format!("Running {} {}", runtime.display(), target.file.display()),
        });
        if let Some(out) = child.stdout.take() {
            crate::output::pipe(out, false, sink.clone());
        }
        if let Some(err) = child.stderr.take() {
            crate::output::pipe(err, true, sink.clone());
        }
        self.child = Some(child);
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            child.kill().ok();
            child.wait().ok();
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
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
        // A missing runtime or main file says so.
        let mut runner = Runner::default();
        let sink = crate::output::Sink::default();
        assert!(runner
            .start(None, &t, sink.clone())
            .unwrap_err()
            .contains("runtime"));
        assert!(runner
            .start(Some("qml".into()), &t, sink)
            .unwrap_err()
            .contains("does not exist"));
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
