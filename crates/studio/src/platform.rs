//! What differs between the desktop app and the browser build.

/// Why the AI Assistant cannot send requests in the browser build.
pub const WEB_UNAVAILABLE_AI: &str =
    "The AI Assistant needs the desktop app: the browser build cannot reach the Anthropic API.";

/// Why Live Preview, Run and the debugger cannot start in the browser build.
pub const WEB_UNAVAILABLE_QT: &str =
    "Live Preview, Run and Debug need Qt's QML runtime, which only the desktop app can start.";

/// Whether this is the browser build.
pub const IS_WEB: bool = cfg!(target_family = "wasm");

/// The folder for settings, saved workspaces and the other per-user files:
/// `$XDG_CONFIG_HOME/design-studio`, else `%APPDATA%\design-studio` on Windows, else
/// `~/.config/design-studio`. `None` when there is no such folder, as in the browser.
pub fn config_dir() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = var("XDG_CONFIG_HOME")
        .or_else(|| if cfg!(windows) { var("APPDATA") } else { None })
        .or_else(|| var("HOME").map(|home| home.join(".config")))?;
    Some(base.join("design-studio"))
}

/// Whether a failed read means there is no such file: missing, or, in the browser build,
/// no file system at all. Loaders treat both as "nothing saved yet".
pub fn is_missing(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::Unsupported
    )
}
