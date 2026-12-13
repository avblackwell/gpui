//! Saved workspaces: named dock layouts, the built-in ones plus the user's own, kept in
//! `~/.config/design-studio/workspaces.json`. Changes to the layout are saved into the
//! current workspace, and the last one used opens at the next start.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::layout::{preset, Layout, PRESETS};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub name: String,
    pub layout: Layout,
    /// What Reset returns to: the built-in layout for a preset, or the layout the
    /// workspace was created with.
    pub original: Layout,
    /// One of the built-in workspaces, which cannot be renamed or deleted.
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct File {
    workspaces: Vec<Workspace>,
    current: String,
    #[serde(default)]
    locked: bool,
}

#[derive(Clone, Debug)]
pub struct Workspaces {
    list: Vec<Workspace>,
    current: usize,
    /// Views cannot be moved, resized or closed.
    pub locked: bool,
    path: Option<PathBuf>,
}

/// The default file, or `None` if there is no home folder.
pub fn default_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("design-studio").join("workspaces.json"))
}

fn builtins() -> Vec<Workspace> {
    PRESETS
        .iter()
        .map(|name| {
            let layout = preset(name).expect("preset exists");
            Workspace {
                name: name.to_string(),
                layout: layout.clone(),
                original: layout,
                builtin: true,
            }
        })
        .collect()
}

impl Workspaces {
    /// The built-in workspaces only, saved nowhere.
    pub fn builtin() -> Self {
        Self {
            list: builtins(),
            current: 0,
            locked: false,
            path: None,
        }
    }

    /// Reads `path`, falling back to the built-in workspaces if it is missing or broken.
    /// Changes are saved back to it.
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut this = Self::builtin();
        this.path = path.clone();
        let Some(file) = path
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str::<File>(&text).ok())
        else {
            return this;
        };
        for mut ws in file.workspaces {
            ws.layout = ws.layout.normalized();
            ws.original = ws.original.normalized();
            let builtin = this
                .list
                .iter()
                .position(|w| w.builtin && w.name == ws.name);
            if let Some(i) = builtin {
                // A built-in keeps its saved arrangement but its own original.
                this.list[i].layout = ws.layout;
            } else if !ws.builtin && !ws.name.trim().is_empty() && this.index_of(&ws.name).is_none()
            {
                this.list.push(ws);
            }
        }
        this.current = this.index_of(&file.current).unwrap_or(0);
        this.locked = file.locked;
        this
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = File {
            workspaces: self.list.clone(),
            current: self.current().name.clone(),
            locked: self.locked,
        };
        let text = serde_json::to_string_pretty(&file).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }

    pub fn list(&self) -> &[Workspace] {
        &self.list
    }

    pub fn current(&self) -> &Workspace {
        &self.list[self.current]
    }

    pub fn current_index(&self) -> usize {
        self.current
    }

    pub fn layout(&self) -> &Layout {
        &self.list[self.current].layout
    }

    pub fn layout_mut(&mut self) -> &mut Layout {
        &mut self.list[self.current].layout
    }

    fn index_of(&self, name: &str) -> Option<usize> {
        self.list.iter().position(|w| w.name == name)
    }

    pub fn switch(&mut self, index: usize) {
        if index < self.list.len() {
            self.current = index;
        }
    }

    /// A name not yet used, from `base`.
    pub fn unique_name(&self, base: &str) -> String {
        let base = base.trim();
        let base = if base.is_empty() { "Workspace" } else { base };
        if self.index_of(base).is_none() {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|name| self.index_of(name).is_none())
            .expect("some number is free")
    }

    /// Adds a workspace with the current layout and switches to it.
    pub fn create(&mut self, name: &str) -> usize {
        self.clone_workspace(self.current, name)
    }

    pub fn clone_workspace(&mut self, index: usize, name: &str) -> usize {
        let layout = self.list[index].layout.clone();
        self.list.push(Workspace {
            name: self.unique_name(name),
            layout: layout.clone(),
            original: layout,
            builtin: false,
        });
        self.current = self.list.len() - 1;
        self.current
    }

    /// Renames a workspace of the user's. Returns whether it was renamed.
    pub fn rename(&mut self, index: usize, name: &str) -> bool {
        let name = name.trim();
        let ok = !name.is_empty()
            && self.list.get(index).is_some_and(|w| !w.builtin)
            && self.index_of(name).is_none_or(|i| i == index);
        if ok {
            self.list[index].name = name.to_string();
        }
        ok
    }

    /// Deletes a workspace of the user's; the current one falls back to the first.
    pub fn delete(&mut self, index: usize) -> bool {
        if self.list.get(index).is_none_or(|w| w.builtin) {
            return false;
        }
        self.list.remove(index);
        if self.current == index {
            self.current = 0;
        } else if self.current > index {
            self.current -= 1;
        }
        true
    }

    pub fn reset(&mut self, index: usize) {
        if let Some(w) = self.list.get_mut(index) {
            w.layout = w.original.clone();
        }
    }

    pub fn export(&self, index: usize, path: &Path) -> std::io::Result<()> {
        let w = &self.list[index];
        let text = serde_json::to_string_pretty(w).map_err(std::io::Error::other)?;
        std::fs::write(path, text)
    }

    /// Adds the workspace in `path`, named after it if the file has no name, and switches
    /// to it.
    pub fn import(&mut self, path: &Path) -> Result<usize, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let (name, layout) = match serde_json::from_str::<Workspace>(&text) {
            Ok(w) => (w.name, w.layout),
            Err(_) => {
                let layout = serde_json::from_str::<Layout>(&text)
                    .map_err(|e| format!("{} is not a workspace file: {e}", path.display()))?;
                let stem = path
                    .file_stem()
                    .map_or("Imported".into(), |s| s.to_string_lossy().into_owned());
                (stem, layout)
            }
        };
        let layout = layout.normalized();
        self.list.push(Workspace {
            name: self.unique_name(&name),
            layout: layout.clone(),
            original: layout,
            builtin: false,
        });
        self.current = self.list.len() - 1;
        Ok(self.current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock::layout::{Area, ViewId};

    #[test]
    fn create_rename_delete_reset_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ws").join("workspaces.json");
        let mut ws = Workspaces::load(Some(path.clone()));
        assert_eq!(ws.current().name, "Design");
        assert_eq!(ws.list().len(), 4);

        ws.layout_mut().close(ViewId::Assets);
        let mine = ws.create("Mine");
        assert_eq!(ws.current().name, "Mine");
        assert!(!ws.layout().is_open(ViewId::Assets));
        assert!(ws.rename(mine, "Review"));
        assert!(!ws.rename(0, "Renamed"), "built-ins keep their names");
        assert!(!ws.rename(mine, "Design"), "names stay unique");
        assert_eq!(ws.unique_name("Review"), "Review 2");
        ws.locked = true;
        ws.save().unwrap();

        let mut back = Workspaces::load(Some(path.clone()));
        assert_eq!(back.current().name, "Review");
        assert!(back.locked);
        assert!(!back.list()[0].layout.is_open(ViewId::Assets));
        back.reset(0);
        assert!(back.list()[0].layout.is_open(ViewId::Assets));

        let file = dir.path().join("Review.json");
        back.export(back.current_index(), &file).unwrap();
        assert!(back.delete(back.current_index()));
        assert_eq!(back.current().name, "Design");
        assert!(!back.delete(0));
        let i = back.import(&file).unwrap();
        assert_eq!(back.list()[i].name, "Review");
        assert!(back
            .layout()
            .groups(Area::Left)
            .iter()
            .all(|g| !g.views.contains(&ViewId::Assets)));

        // A broken file falls back to the built-ins.
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(Workspaces::load(Some(path)).list().len(), 4);
    }
}
