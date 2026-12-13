//! The editor's preferences, kept in `settings.json` next to the saved workspaces: the
//! color theme, the interface scale, the snapping gaps and what shows at startup. They
//! apply at once and are saved on every change.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

/// Interface scales Preferences offers.
pub const SCALES: [f32; 5] = [0.9, 1.0, 1.1, 1.25, 1.5];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    /// Text and spacing scale, 1 for 100%.
    pub ui_scale: f32,
    /// Snapping gap from the parent's edges.
    pub snap_padding: f64,
    /// Snapping gap between siblings.
    pub snap_spacing: f64,
    pub show_menu_bar: bool,
    /// Whether a start without a file shows the Welcome page.
    pub show_welcome: bool,
    /// Whether text typed into a text property is saved as `qsTr("...")`, ready for
    /// translation, like Qt Design Studio's "Wrap text in qsTr()" option.
    pub wrap_qstr: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            ui_scale: 1.,
            snap_padding: crate::snap::DEFAULT_GAP,
            snap_spacing: crate::snap::DEFAULT_GAP,
            show_menu_bar: true,
            show_welcome: true,
            wrap_qstr: true,
        }
    }
}

impl Settings {
    pub fn default_path() -> Option<PathBuf> {
        Some(
            crate::dock::workspaces::default_path()?
                .parent()?
                .join("settings.json"),
        )
    }

    /// The saved settings, or the defaults when there are none or they do not read.
    pub fn load(path: Option<&Path>) -> Self {
        path.and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
            .map(Settings::clamped)
            .unwrap_or_default()
    }

    pub fn save(&self, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else { return Ok(()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())
    }

    /// Values kept in a sensible range.
    pub fn clamped(mut self) -> Self {
        if !self.ui_scale.is_finite() {
            self.ui_scale = 1.;
        }
        self.ui_scale = self.ui_scale.clamp(0.75, 2.);
        let gap = |g: f64| {
            if g.is_finite() {
                g.clamp(0., 200.)
            } else {
                10.
            }
        };
        self.snap_padding = gap(self.snap_padding);
        self.snap_spacing = gap(self.snap_spacing);
        self
    }

    /// Makes the settings that need no window take effect: theme and snapping gaps.
    pub fn apply_globally(&self) {
        crate::theme::set_light(self.theme == Theme::Light);
        crate::snap::set_gaps(self.snap_padding, self.snap_spacing);
        crate::translations::set_auto_wrap(self.wrap_qstr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_fill_gaps() {
        let dir = std::env::temp_dir().join(format!("settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(Settings::load(Some(&path)), Settings::default());
        let settings = Settings {
            theme: Theme::Light,
            ui_scale: 1.25,
            snap_padding: 8.,
            show_menu_bar: false,
            ..Settings::default()
        };
        settings.save(Some(&path)).unwrap();
        assert_eq!(Settings::load(Some(&path)), settings);
        // Missing fields take their defaults, and wild values are clamped.
        std::fs::write(&path, r#"{"theme":"Light","ui_scale":9}"#).unwrap();
        let read = Settings::load(Some(&path));
        assert_eq!(read.theme, Theme::Light);
        assert_eq!(read.ui_scale, 2.);
        assert!(read.show_welcome);
        assert!(read.wrap_qstr);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
