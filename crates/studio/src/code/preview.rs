//! Live Preview: runs the document in Qt's own QML runtime in a separate window, and
//! restarts it with the new text whenever the design changes.
//!
//! The runtime is `$QML_RUNTIME` if set, else the first of `qml6`, `qml`, `qmlscene6` and
//! `qmlscene` on the `PATH`. The text goes to a hidden file next to the document, so
//! images and imports relative to it still resolve.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const RUNTIMES: &[&str] = &["qml6", "qml", "qmlscene6", "qmlscene"];

/// The QML runtime to use: `override_path` if given, else the first runtime found in
/// `path_var`.
pub fn find_runtime(
    override_path: Option<OsString>,
    path_var: Option<OsString>,
) -> Option<PathBuf> {
    if let Some(path) = override_path.filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let dirs: Vec<PathBuf> = std::env::split_paths(&path_var?).collect();
    RUNTIMES.iter().find_map(|name| {
        dirs.iter().find_map(|dir| {
            let candidate = dir.join(name);
            let exe = candidate.with_extension(std::env::consts::EXE_EXTENSION);
            [candidate, exe].into_iter().find(|c| c.is_file())
        })
    })
}

pub fn system_runtime() -> Option<PathBuf> {
    find_runtime(std::env::var_os("QML_RUNTIME"), std::env::var_os("PATH"))
}

/// The file the preview runs: hidden, beside the document, or in the temp folder for a
/// document not saved yet.
pub fn preview_file(document: Option<&Path>) -> PathBuf {
    match document {
        Some(path) => {
            let name = path.file_name().map_or_else(
                || "document.qml".into(),
                |n| n.to_string_lossy().into_owned(),
            );
            path.with_file_name(format!(".{name}.preview.qml"))
        }
        None => {
            std::env::temp_dir().join(format!("design-studio-preview-{}.qml", std::process::id()))
        }
    }
}

#[derive(Default)]
pub struct LivePreview {
    child: Option<Child>,
    file: Option<PathBuf>,
    /// The text the running preview shows.
    shown: Option<String>,
}

impl LivePreview {
    pub fn is_running(&mut self) -> bool {
        match &mut self.child {
            Some(child) => match child.try_wait() {
                Ok(None) => true,
                // Closed by the user, or it failed to start the document.
                _ => {
                    self.child = None;
                    false
                }
            },
            None => false,
        }
    }

    /// Starts the preview of `text`, or restarts it if the text changed. Errors say what
    /// is missing.
    pub fn show(
        &mut self,
        runtime: Option<PathBuf>,
        document: Option<&Path>,
        text: &str,
    ) -> Result<(), String> {
        let runtime = runtime.ok_or_else(|| {
            "No QML runtime found. Install Qt 6 and put qml on the PATH, or set QML_RUNTIME."
                .to_string()
        })?;
        if self.is_running() && self.shown.as_deref() == Some(text) {
            return Ok(());
        }
        self.stop();
        let file = preview_file(document);
        std::fs::write(&file, text)
            .map_err(|e| format!("Could not write {}: {e}", file.display()))?;
        let child = Command::new(&runtime)
            .arg(&file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not start {}: {e}", runtime.display()))?;
        self.child = Some(child);
        self.file = Some(file);
        self.shown = Some(text.to_string());
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            child.kill().ok();
            child.wait().ok();
        }
        if let Some(file) = self.file.take() {
            std::fs::remove_file(file).ok();
        }
        self.shown = None;
    }
}

impl Drop for LivePreview {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn runs_restarts_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log");
        let runtime = dir.path().join("qml");
        std::fs::write(
            &runtime,
            format!("#!/bin/sh\ncat \"$1\" >> {}\nsleep 30\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            find_runtime(None, Some(dir.path().into())),
            Some(runtime.clone())
        );
        assert_eq!(
            find_runtime(Some("/x/qml".into()), None),
            Some("/x/qml".into())
        );

        let doc = dir.path().join("Screen.ui.qml");
        let mut preview = LivePreview::default();
        preview
            .show(Some(runtime.clone()), Some(&doc), "Item {}")
            .unwrap();
        assert!(preview.is_running());
        assert!(dir.path().join(".Screen.ui.qml.preview.qml").exists());
        let wait_for = |part: &str| {
            for _ in 0..100 {
                if std::fs::read_to_string(&log)
                    .unwrap_or_default()
                    .contains(part)
                {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        };
        wait_for("Item {}");
        // The same text keeps the running preview.
        preview
            .show(Some(runtime.clone()), Some(&doc), "Item {}")
            .unwrap();
        preview
            .show(Some(runtime.clone()), Some(&doc), "Item { width: 2 }")
            .unwrap();
        wait_for("width");
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "Item {}Item { width: 2 }"
        );
        preview.stop();
        assert!(!preview.is_running());
        assert!(!dir.path().join(".Screen.ui.qml.preview.qml").exists());
        assert!(preview.show(None, None, "Item {}").is_err());
    }
}
