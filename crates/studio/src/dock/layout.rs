//! Where each view sits: the dock layout, free of GPUI so it is tested directly.
//!
//! The window has four dock areas. Left and Right stack their groups top to bottom; the
//! Center and Bottom areas place theirs side by side. A group shows its views as tabs, one
//! at a time. A view can also float above the window, or be closed. Every view is in at
//! most one place.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ViewId {
    Navigator,
    Components,
    Assets,
    Canvas,
    Code,
    Properties,
    States,
    Transitions,
    Timeline,
    Curves,
    Connections,
    Projects,
    FileSystem,
    OpenDocuments,
    DesignTokens,
    Translations,
    Issues,
    Output,
    Performance,
    Debugger,
    Assistant,
}

impl ViewId {
    pub const ALL: [ViewId; 21] = [
        ViewId::Navigator,
        ViewId::Components,
        ViewId::Assets,
        ViewId::Canvas,
        ViewId::Code,
        ViewId::Properties,
        ViewId::States,
        ViewId::Transitions,
        ViewId::Timeline,
        ViewId::Curves,
        ViewId::Connections,
        ViewId::Projects,
        ViewId::FileSystem,
        ViewId::OpenDocuments,
        ViewId::DesignTokens,
        ViewId::Translations,
        ViewId::Issues,
        ViewId::Output,
        ViewId::Performance,
        ViewId::Debugger,
        ViewId::Assistant,
    ];

    pub fn title(self) -> &'static str {
        match self {
            ViewId::Navigator => "Navigator",
            ViewId::Components => "Components",
            ViewId::Assets => "Assets",
            ViewId::Canvas => "2D",
            ViewId::Code => "Code",
            ViewId::Properties => "Properties",
            ViewId::States => "States",
            ViewId::Transitions => "Transitions",
            ViewId::Timeline => "Timeline",
            ViewId::Curves => "Curves",
            ViewId::Connections => "Connections",
            ViewId::Projects => "Projects",
            ViewId::FileSystem => "File System",
            ViewId::OpenDocuments => "Open Documents",
            ViewId::DesignTokens => "Design Tokens",
            ViewId::Translations => "Translations",
            ViewId::Issues => "Issues",
            ViewId::Output => "Output",
            ViewId::Performance => "Performance",
            ViewId::Debugger => "Debugger",
            ViewId::Assistant => "AI Assistant",
        }
    }

    /// The area a closed view returns to when opened again.
    pub fn home(self) -> Area {
        match self {
            ViewId::Navigator
            | ViewId::Components
            | ViewId::Assets
            | ViewId::Projects
            | ViewId::FileSystem
            | ViewId::OpenDocuments => Area::Left,
            ViewId::Canvas | ViewId::Code => Area::Center,
            ViewId::Properties | ViewId::Assistant => Area::Right,
            _ => Area::Bottom,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Area {
    Left,
    Center,
    Right,
    Bottom,
}

impl Area {
    pub const ALL: [Area; 4] = [Area::Left, Area::Center, Area::Right, Area::Bottom];

    /// Whether the area's groups are stacked top to bottom.
    pub fn vertical(self) -> bool {
        matches!(self, Area::Left | Area::Right)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Group {
    #[serde(deserialize_with = "known_views")]
    pub views: Vec<ViewId>,
    pub active: usize,
    /// Share of the area's length, relative to the other groups.
    pub weight: f32,
}

impl Group {
    pub fn new(views: &[ViewId]) -> Self {
        Self {
            views: views.to_vec(),
            active: 0,
            weight: 1.,
        }
    }

    pub fn active_view(&self) -> Option<ViewId> {
        self.views.get(self.active).copied()
    }
}

/// A view above the window, at a place in window coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Floating {
    pub view: ViewId,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub left: Vec<Group>,
    pub center: Vec<Group>,
    pub right: Vec<Group>,
    pub bottom: Vec<Group>,
    pub left_width: f32,
    pub right_width: f32,
    pub bottom_height: f32,
    #[serde(default, deserialize_with = "known_floating")]
    pub floating: Vec<Floating>,
}

/// The views of a saved group, leaving out views the editor no longer has, such as the
/// Effect Composer, so an older `workspaces.json` still loads.
fn known_views<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<ViewId>, D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(values
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

/// Saved floating views, leaving out views the editor no longer has.
fn known_floating<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Floating>, D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(values
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

/// Where a view is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Docked {
        area: Area,
        group: usize,
        tab: usize,
    },
    Floating(usize),
}

/// Where to put a view that is moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// A tab of a group, at `tab` (or the end).
    Tab {
        area: Area,
        group: usize,
        tab: Option<usize>,
    },
    /// A new group of its own in `area`, before group `index`.
    NewGroup { area: Area, index: usize },
    Float {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
}

pub const MIN_SIDE: f32 = 160.;
pub const MIN_BOTTOM: f32 = 120.;

impl Layout {
    pub fn groups(&self, area: Area) -> &Vec<Group> {
        match area {
            Area::Left => &self.left,
            Area::Center => &self.center,
            Area::Right => &self.right,
            Area::Bottom => &self.bottom,
        }
    }

    pub fn groups_mut(&mut self, area: Area) -> &mut Vec<Group> {
        match area {
            Area::Left => &mut self.left,
            Area::Center => &mut self.center,
            Area::Right => &mut self.right,
            Area::Bottom => &mut self.bottom,
        }
    }

    pub fn find(&self, view: ViewId) -> Option<Place> {
        for area in Area::ALL {
            for (g, group) in self.groups(area).iter().enumerate() {
                if let Some(tab) = group.views.iter().position(|v| *v == view) {
                    return Some(Place::Docked {
                        area,
                        group: g,
                        tab,
                    });
                }
            }
        }
        self.floating
            .iter()
            .position(|f| f.view == view)
            .map(Place::Floating)
    }

    pub fn is_open(&self, view: ViewId) -> bool {
        self.find(view).is_some()
    }

    /// Whether the view is on screen: the active tab of its group, or floating.
    pub fn is_shown(&self, view: ViewId) -> bool {
        match self.find(view) {
            Some(Place::Docked { area, group, tab }) => self.groups(area)[group].active == tab,
            Some(Place::Floating(_)) => true,
            None => false,
        }
    }

    /// Takes the view out of wherever it is, dropping a group it leaves empty.
    fn take(&mut self, view: ViewId) -> Option<Place> {
        let place = self.find(view)?;
        match place {
            Place::Docked { area, group, tab } => {
                let groups = self.groups_mut(area);
                let g = &mut groups[group];
                g.views.remove(tab);
                if g.views.is_empty() {
                    groups.remove(group);
                } else if g.active > tab || g.active >= g.views.len() {
                    g.active = g.active.saturating_sub(1);
                }
            }
            Place::Floating(i) => {
                self.floating.remove(i);
            }
        }
        Some(place)
    }

    pub fn close(&mut self, view: ViewId) {
        self.take(view);
    }

    /// Moves `view` to `target`. Targets name groups as they are before the move.
    pub fn move_view(&mut self, view: ViewId, target: Target) {
        // A view dropped onto its own group alone has nowhere to go.
        if let (
            Some(Place::Docked { area, group, .. }),
            Target::Tab {
                area: to_area,
                group: to_group,
                tab,
            },
        ) = (self.find(view), target)
        {
            if area == to_area && group == to_group {
                let g = &mut self.groups_mut(area)[group];
                let from = g.views.iter().position(|v| *v == view).expect("found");
                let to = tab.unwrap_or(g.views.len()).min(g.views.len());
                let to = if to > from { to - 1 } else { to };
                g.views.remove(from);
                g.views.insert(to, view);
                g.active = to;
                return;
            }
        }
        if let (Some(Place::Docked { area, group, .. }), Target::NewGroup { area: a, .. }) =
            (self.find(view), target)
        {
            if area == a && self.groups(area)[group].views.len() == 1 {
                // Moving a lone view's group within its area: reorder the group.
                if let Target::NewGroup { index, .. } = target {
                    let groups = self.groups_mut(area);
                    let g = groups.remove(group);
                    let index = if index > group { index - 1 } else { index };
                    groups.insert(index.min(groups.len()), g);
                }
                return;
            }
        }
        // Taking the view out may drop its group, shifting later groups of its area.
        let dropped = match self.find(view) {
            Some(Place::Docked { area, group, .. })
                if self.groups(area)[group].views.len() == 1 =>
            {
                Some((area, group))
            }
            _ => None,
        };
        let adjust = |area: Area, index: usize| match dropped {
            Some((a, g)) if a == area && g < index => index - 1,
            _ => index,
        };
        self.take(view);
        match target {
            Target::Tab { area, group, tab } => {
                let group = adjust(area, group);
                if let Some(g) = self.groups_mut(area).get_mut(group) {
                    let at = tab.unwrap_or(g.views.len()).min(g.views.len());
                    g.views.insert(at, view);
                    g.active = at;
                } else {
                    self.groups_mut(area).push(Group::new(&[view]));
                }
            }
            Target::NewGroup { area, index } => {
                let index = adjust(area, index);
                let groups = self.groups_mut(area);
                let index = index.min(groups.len());
                groups.insert(index, Group::new(&[view]));
            }
            Target::Float {
                x,
                y,
                width,
                height,
            } => self.floating.push(Floating {
                view,
                x,
                y,
                width,
                height,
            }),
        }
    }

    /// Opens a closed view in its home area, as a tab of the area's first group.
    pub fn open(&mut self, view: ViewId) {
        if self.is_open(view) {
            return self.activate(view);
        }
        let area = view.home();
        let target = if self.groups(area).is_empty() {
            Target::NewGroup { area, index: 0 }
        } else {
            Target::Tab {
                area,
                group: 0,
                tab: None,
            }
        };
        self.move_view(view, target);
    }

    /// Shows the view: the active tab of its group, opening it if it is closed.
    pub fn activate(&mut self, view: ViewId) {
        match self.find(view) {
            Some(Place::Docked { area, group, tab }) => self.groups_mut(area)[group].active = tab,
            Some(Place::Floating(i)) => {
                // Bring it to the front.
                let f = self.floating.remove(i);
                self.floating.push(f);
            }
            None => self.open(view),
        }
    }

    /// Sets the width of a side area or the height of the bottom one, within limits.
    pub fn resize_area(&mut self, area: Area, size: f32) {
        match area {
            Area::Left => self.left_width = size.clamp(MIN_SIDE, 900.),
            Area::Right => self.right_width = size.clamp(MIN_SIDE, 900.),
            Area::Bottom => self.bottom_height = size.clamp(MIN_BOTTOM, 900.),
            Area::Center => {}
        }
    }

    /// Moves the split between groups `index` and `index + 1` of `area` by `fraction` of
    /// the two groups' combined length.
    pub fn resize_split(&mut self, area: Area, index: usize, fraction: f32) {
        let groups = self.groups_mut(area);
        if index + 1 >= groups.len() {
            return;
        }
        let total = groups[index].weight + groups[index + 1].weight;
        let first = (groups[index].weight + fraction * total).clamp(total * 0.1, total * 0.9);
        groups[index].weight = first;
        groups[index + 1].weight = total - first;
    }

    /// Fixes a layout read from a file: drops unknown or repeated views and empty groups.
    pub fn normalized(mut self) -> Self {
        let mut seen = std::collections::HashSet::new();
        for area in Area::ALL {
            let groups = self.groups_mut(area);
            for g in groups.iter_mut() {
                g.views.retain(|v| seen.insert(*v));
                g.active = g.active.min(g.views.len().saturating_sub(1));
                if !(g.weight.is_finite() && g.weight > 0.) {
                    g.weight = 1.;
                }
            }
            groups.retain(|g| !g.views.is_empty());
        }
        self.floating.retain(|f| seen.insert(f.view));
        self.left_width = self.left_width.clamp(MIN_SIDE, 900.);
        self.right_width = self.right_width.clamp(MIN_SIDE, 900.);
        self.bottom_height = self.bottom_height.clamp(MIN_BOTTOM, 900.);
        self
    }
}

/// The layouts that ship with the editor.
pub fn preset(name: &str) -> Option<Layout> {
    use ViewId::*;
    let layout = |left: Vec<Group>,
                  center: Vec<Group>,
                  right: Vec<Group>,
                  bottom: Vec<Group>,
                  bottom_height: f32| Layout {
        left,
        center,
        right,
        bottom,
        left_width: 260.,
        right_width: 300.,
        bottom_height,
        floating: Vec::new(),
    };
    let g = Group::new;
    Some(match name {
        "Design" => layout(
            vec![
                g(&[Navigator, Projects, OpenDocuments]),
                g(&[Components, Assets, FileSystem]),
            ],
            vec![g(&[Canvas, Code])],
            vec![g(&[Properties, Assistant])],
            vec![g(&[
                States,
                Transitions,
                Timeline,
                Curves,
                Connections,
                DesignTokens,
                Translations,
                Issues,
                Output,
                Performance,
                Debugger,
            ])],
            240.,
        ),
        "Animation" => layout(
            vec![g(&[Navigator, Components, Assets])],
            vec![g(&[Canvas, Code])],
            vec![g(&[Properties])],
            vec![g(&[Timeline, Curves]), g(&[States, Transitions])],
            320.,
        ),
        "Code" => layout(
            vec![
                g(&[Projects, OpenDocuments, FileSystem]),
                g(&[Navigator, Components, Assets]),
            ],
            vec![g(&[Canvas]), g(&[Code])],
            vec![g(&[Properties])],
            vec![g(&[
                Issues,
                Output,
                Debugger,
                Performance,
                Connections,
                States,
                Transitions,
                Timeline,
                Curves,
            ])],
            200.,
        ),
        "Basic" => layout(
            vec![g(&[Navigator])],
            vec![g(&[Canvas])],
            vec![g(&[Properties])],
            Vec::new(),
            240.,
        ),
        _ => return None,
    })
}

pub const PRESETS: [&str; 4] = ["Design", "Animation", "Code", "Basic"];

#[cfg(test)]
mod tests {
    use super::*;
    use ViewId::*;

    fn views(layout: &Layout, area: Area) -> Vec<Vec<ViewId>> {
        layout
            .groups(area)
            .iter()
            .map(|g| g.views.clone())
            .collect()
    }

    #[test]
    fn presets_hold_each_view_once() {
        for name in PRESETS {
            let layout = preset(name).unwrap();
            assert_eq!(layout.clone().normalized(), layout, "{name}");
        }
        let design = preset("Design").unwrap();
        assert!(ViewId::ALL.iter().all(|v| design.is_open(*v)));
    }

    #[test]
    fn moving_closing_and_opening_views() {
        let without_files = |mut l: Layout| {
            for view in [Projects, FileSystem, OpenDocuments] {
                l.close(view);
            }
            l
        };
        let mut l = without_files(preset("Design").unwrap());
        // Navigator joins Components and Assets as a tab; its own group goes away.
        l.move_view(
            Navigator,
            Target::Tab {
                area: Area::Left,
                group: 1,
                tab: None,
            },
        );
        assert_eq!(
            views(&l, Area::Left),
            vec![vec![Components, Assets, Navigator]]
        );
        assert!(l.is_shown(Navigator) && !l.is_shown(Assets) && !l.is_shown(Components));

        // Code splits off to the right of the canvas.
        l.move_view(
            Code,
            Target::NewGroup {
                area: Area::Center,
                index: 1,
            },
        );
        assert_eq!(views(&l, Area::Center), vec![vec![Canvas], vec![Code]]);

        // Timeline goes to its own group before the bottom group.
        l.move_view(
            Timeline,
            Target::NewGroup {
                area: Area::Bottom,
                index: 0,
            },
        );
        assert_eq!(views(&l, Area::Bottom)[0], vec![Timeline]);

        // Reordering a tab within its group.
        l.move_view(
            Connections,
            Target::Tab {
                area: Area::Bottom,
                group: 1,
                tab: Some(0),
            },
        );
        assert_eq!(views(&l, Area::Bottom)[1][0], Connections);

        // Float, close and reopen.
        l.close(Assistant);
        l.move_view(
            Properties,
            Target::Float {
                x: 10.,
                y: 10.,
                width: 300.,
                height: 400.,
            },
        );
        assert!(l.right.is_empty());
        assert_eq!(l.find(Properties), Some(Place::Floating(0)));
        l.close(Properties);
        assert!(!l.is_open(Properties));
        l.open(Properties);
        assert_eq!(views(&l, Area::Right), vec![vec![Properties]]);

        // A view moved into a later group of the area it left keeps the right target.
        let mut l = without_files(preset("Design").unwrap());
        l.move_view(
            Navigator,
            Target::NewGroup {
                area: Area::Left,
                index: 2,
            },
        );
        assert_eq!(
            views(&l, Area::Left),
            vec![vec![Components, Assets], vec![Navigator]]
        );
        let mut l = preset("Code").unwrap();
        l.move_view(
            Canvas,
            Target::Tab {
                area: Area::Center,
                group: 1,
                tab: None,
            },
        );
        assert_eq!(views(&l, Area::Center), vec![vec![Code, Canvas]]);
    }

    #[test]
    fn sizes_and_files_stay_sane() {
        let mut l = preset("Design").unwrap();
        l.resize_area(Area::Left, 20.);
        assert_eq!(l.left_width, MIN_SIDE);
        l.resize_split(Area::Left, 0, 0.25);
        assert!((l.left[0].weight - 1.5).abs() < 1e-5 && (l.left[1].weight - 0.5).abs() < 1e-5);
        let text = serde_json::to_string(&l).unwrap();
        let back: Layout = serde_json::from_str(&text).unwrap();
        assert_eq!(back, l);
        // A broken file is repaired.
        let mut broken = l.clone();
        broken.right.push(Group::new(&[Navigator]));
        broken.bottom.push(Group::new(&[]));
        let fixed = broken.normalized();
        assert_eq!(fixed, l);
    }

    #[test]
    fn saved_layouts_with_removed_views_still_load() {
        let l = preset("Design").unwrap();
        let text = serde_json::to_string(&l)
            .unwrap()
            .replacen("\"Connections\"", "\"Connections\",\"EffectComposer\"", 1)
            .replacen(
                "\"floating\":[]",
                "\"floating\":[{\"view\":\"EffectComposer\",\"x\":0,\"y\":0,\"width\":100,\"height\":100}]",
                1,
            );
        assert!(text.contains("EffectComposer"), "{text}");
        let back: Layout = serde_json::from_str(&text).unwrap();
        assert_eq!(back.normalized(), l);
    }
}
