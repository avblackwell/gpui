//! Live Preview: runs the document in Qt's own QML runtime in a separate window, and
//! restarts it with the new text whenever the design changes.
//!
//! The runtime is `$QML_RUNTIME` if set, else the first of `qml6`, `qml`, `qmlscene6` and
//! `qmlscene` on the `PATH`, else in the usual Qt install folders (the online installer's
//! `~/Qt/6.x/<kit>/bin`, Homebrew, the Linux distributions' `qt6/bin`), newest Qt first.
//! The installed app needs that last step: started from the Finder, the Start menu or a
//! desktop launcher it gets a short `PATH` that rarely holds Qt. The text goes to a hidden file next to the document, so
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
    find_in(&dirs)
}

/// The first runtime in `dirs`, preferring the earlier names in [`RUNTIMES`].
fn find_in(dirs: &[PathBuf]) -> Option<PathBuf> {
    RUNTIMES.iter().find_map(|name| {
        dirs.iter().find_map(|dir| {
            let candidate = dir.join(name);
            let exe = candidate.with_extension(std::env::consts::EXE_EXTENSION);
            // On macOS Qt can build the tool as a bundle: bin/qml.app/Contents/MacOS/qml.
            let bundled = dir.join(format!("{name}.app/Contents/MacOS/{name}"));
            [candidate, exe, bundled].into_iter().find(|c| c.is_file())
        })
    })
}

/// The `bin` folders of Qt 6 installs in the usual places, newest version first.
pub fn qt_install_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = home {
        roots.push(home.join("Qt"));
    }
    if cfg!(windows) {
        roots.push(PathBuf::from(r"C:\Qt"));
    } else {
        roots.push(PathBuf::from("/opt/Qt"));
        roots.push(PathBuf::from("/Applications/Qt"));
    }
    let mut dirs = Vec::new();
    for root in roots {
        // ~/Qt/6.8.1/macos/bin, C:\Qt\6.8.1\msvc2022_64\bin, ~/Qt/6.8.1/gcc_64/bin…
        let mut versions: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(&root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let version: Vec<u32> = name
                    .split('.')
                    .map(|part| part.parse().ok())
                    .collect::<Option<_>>()?;
                (version.first() == Some(&6)).then(|| (version, entry.path()))
            })
            .collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, version_dir) in versions {
            let mut kits: Vec<PathBuf> = std::fs::read_dir(&version_dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path().join("bin"))
                .filter(|bin| bin.is_dir())
                .collect();
            kits.sort();
            dirs.extend(kits);
        }
    }
    if cfg!(target_os = "macos") {
        dirs.extend(
            [
                "/opt/homebrew/opt/qt/bin",
                "/opt/homebrew/bin",
                "/usr/local/opt/qt/bin",
                "/usr/local/bin",
            ]
            .map(PathBuf::from),
        );
    } else if !cfg!(windows) {
        dirs.extend(
            [
                "/usr/lib/qt6/bin",
                "/usr/lib/x86_64-linux-gnu/qt6/bin",
                "/usr/lib/aarch64-linux-gnu/qt6/bin",
                "/usr/lib64/qt6/bin",
                "/usr/local/bin",
            ]
            .map(PathBuf::from),
        );
    }
    dirs
}

pub fn system_runtime() -> Option<PathBuf> {
    if crate::platform::IS_WEB {
        return None;
    }
    find_runtime(std::env::var_os("QML_RUNTIME"), std::env::var_os("PATH")).or_else(|| {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        find_in(&qt_install_dirs(home.as_deref().map(Path::new)))
    })
}

/// What to say when no QML runtime was found.
pub fn no_runtime_message() -> String {
    if crate::platform::IS_WEB {
        crate::platform::WEB_UNAVAILABLE_QT.into()
    } else {
        "No QML runtime found. Install Qt 6 (Design Studio looks in ~/Qt and the usual install \
         folders), or set QML_RUNTIME to the qml program."
            .into()
    }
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
    /// Where the preview's output goes; discarded when unset.
    output: Option<crate::output::Sink>,
    /// Whether the running preview reports frame timing, for the performance monitor.
    timed: bool,
    /// The controls style the running preview was started with.
    style: Option<crate::controls_paint::Style>,
}

impl LivePreview {
    /// Sends what the preview prints to `sink`.
    pub fn set_output(&mut self, sink: crate::output::Sink) {
        self.output = Some(sink);
    }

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
        let runtime = runtime.ok_or_else(no_runtime_message)?;
        let timed = crate::profiler::recording();
        let style = crate::controls_paint::current();
        if self.is_running()
            && self.shown.as_deref() == Some(text)
            && self.timed == timed
            && self.style == Some(style)
        {
            return Ok(());
        }
        self.stop();
        let file = preview_file(document);
        std::fs::write(&file, text)
            .map_err(|e| format!("Could not write {}: {e}", file.display()))?;
        let piped = || {
            if self.output.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            }
        };
        let mut command = Command::new(&runtime);
        // The style the canvas draws controls in, unless the environment sets one.
        if std::env::var_os("QT_QUICK_CONTROLS_STYLE").is_none() {
            command.env(
                "QT_QUICK_CONTROLS_STYLE",
                crate::controls_paint::current().name(),
            );
        }
        if timed {
            let (key, value) = crate::profiler::TIMING_ENV;
            command.env(key, value);
        }
        let mut child = command
            .arg(&file)
            .stdin(Stdio::null())
            .stdout(piped())
            .stderr(piped())
            .spawn()
            .map_err(|e| format!("Could not start {}: {e}", runtime.display()))?;
        if let Some(sink) = &self.output {
            sink.lock().unwrap().push(crate::output::Line {
                source: crate::output::Source::Preview,
                error: false,
                text: format!("Starting {} {}", runtime.display(), file.display()),
            });
            if let Some(out) = child.stdout.take() {
                crate::output::pipe(out, false, sink.clone());
            }
            if let Some(err) = child.stderr.take() {
                crate::output::pipe(err, true, sink.clone());
            }
        }
        self.child = Some(child);
        self.file = Some(file);
        self.shown = Some(text.to_string());
        self.timed = timed;
        self.style = Some(style);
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
        // A thread of another test forking while the script was being written can hold
        // it open for writing for a moment, which makes running it fail with "text file
        // busy". Try again briefly.
        let mut attempt = 0;
        while let Err(err) = preview.show(Some(runtime.clone()), Some(&doc), "Item {}") {
            attempt += 1;
            assert!(attempt < 50, "{err}");
            std::thread::sleep(web_time::Duration::from_millis(20));
        }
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
                std::thread::sleep(web_time::Duration::from_millis(20));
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

#[cfg(all(test, unix))]
mod output_tests {
    use super::*;
    use crate::output::{Sink, Source};
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn preview_output_reaches_the_sink() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = dir.path().join("fake-qml");
        std::fs::write(
            &runtime,
            "#!/bin/sh\necho \"loaded $(basename $1)\"\necho 'qml: oops' >&2\n",
        )
        .unwrap();
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sink = Sink::default();
        let mut preview = LivePreview::default();
        preview.set_output(sink.clone());
        let doc = dir.path().join("Screen.qml");
        preview.show(Some(runtime), Some(&doc), "Item {}").unwrap();
        let deadline = web_time::Instant::now() + web_time::Duration::from_secs(5);
        while sink.lock().unwrap().len() < 3 && web_time::Instant::now() < deadline {
            std::thread::sleep(web_time::Duration::from_millis(20));
        }
        let lines = sink.lock().unwrap().clone();
        assert!(lines[0].text.starts_with("Starting "), "{lines:?}");
        assert!(lines.iter().all(|l| l.source == Source::Preview));
        assert!(lines
            .iter()
            .any(|l| !l.error && l.text.starts_with("loaded ")));
        assert!(lines.iter().any(|l| l.error && l.text == "qml: oops"));
        preview.stop();
    }
}

#[cfg(test)]
mod install_tests {
    use super::*;

    #[test]
    fn finds_qt_in_the_online_installers_folder_newest_first() {
        let home = tempfile::tempdir().unwrap();
        let kit = if cfg!(windows) {
            "msvc2022_64"
        } else {
            "gcc_64"
        };
        for version in ["6.5.3", "6.10.1", "6.8.0", "5.15.2"] {
            std::fs::create_dir_all(home.path().join("Qt").join(version).join(kit).join("bin"))
                .unwrap();
        }
        // Not a version: the installer's own folders sit beside the versions.
        std::fs::create_dir_all(home.path().join("Qt/Tools/QtCreator/bin")).unwrap();
        let dirs = qt_install_dirs(Some(home.path()));
        let ours: Vec<_> = dirs.iter().filter(|d| d.starts_with(home.path())).collect();
        let bin = |v: &str| home.path().join("Qt").join(v).join(kit).join("bin");
        assert_eq!(ours, [&bin("6.10.1"), &bin("6.8.0"), &bin("6.5.3")]);

        let exe = bin("6.8.0").join(format!("qml{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&exe, "").unwrap();
        assert_eq!(find_in(&dirs), Some(exe));
    }

    #[test]
    fn finds_a_runtime_built_as_a_mac_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let inner = dir.path().join("qml.app/Contents/MacOS");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("qml"), "").unwrap();
        assert_eq!(
            find_in(&[dir.path().to_path_buf()]),
            Some(inner.join("qml"))
        );
    }
}
