//! Assets view: the images, fonts and other files in the open file's folder. Drag an image
//! onto the canvas or the Navigator to make an Image, or a font to make a Text in that
//! font; double-click adds one to the scene. + copies files into the project, and so does
//! dropping files from the system onto the view.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::{
    div, img, prelude::*, px, App, Context, Entity, ExternalPaths, FontWeight, IntoElement,
    MouseButton, MouseDownEvent, ObjectFit, PathPromptOptions, Pixels, Point, Render, SharedString,
    Task, Window,
};

use super::{panel_header, small_button};
use crate::assets::{self, Asset, AssetKind};
use crate::commands;
use crate::document::Document;
use crate::text_field::TextField;
use crate::theme;

/// What is carried while an asset is dragged out of the Assets view.
#[derive(Clone, Debug)]
pub struct AssetDrag(pub Asset);

/// The chip shown under the pointer during the drag.
pub struct AssetDragPreview {
    label: SharedString,
}

impl Render for AssetDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(theme::selection())
            .text_xs()
            .text_color(theme::text())
            .child(self.label.clone())
    }
}

const THUMB: f32 = 28.;
const RESCAN: Duration = Duration::from_secs(2);

pub struct AssetsView {
    document: Entity<Document>,
    /// The folder scanned last, from the document's path; None while the file is unsaved.
    root: Option<PathBuf>,
    assets: Vec<Asset>,
    selected: Option<String>,
    collapsed: BTreeSet<String>,
    filter: Option<Entity<TextField>>,
    /// Fonts already handed to the text system, so their previews draw in them.
    loaded_fonts: HashSet<PathBuf>,
    message: Option<String>,
    _rescan: Task<()>,
}

impl AssetsView {
    pub fn new(document: Entity<Document>, cx: &mut Context<Self>) -> Self {
        let rescan = cx.spawn(async move |this, cx| loop {
            let Ok(target) = this.update(cx, |this, cx| this.scan_target(cx)) else {
                break;
            };
            let found = match &target {
                Some((root, file)) => {
                    let (root, file) = (root.clone(), file.clone());
                    cx.background_executor()
                        .spawn(async move { assets::scan(&root, Some(&file)) })
                        .await
                }
                None => Vec::new(),
            };
            if this
                .update(cx, |this, cx| {
                    this.set_assets(target.map(|(r, _)| r), found, cx)
                })
                .is_err()
            {
                break;
            }
            cx.background_executor().timer(RESCAN).await;
        });
        Self {
            document,
            root: None,
            assets: Vec::new(),
            selected: None,
            collapsed: BTreeSet::new(),
            filter: None,
            loaded_fonts: HashSet::new(),
            message: None,
            _rescan: rescan,
        }
    }

    /// The project folder and the file being edited, if it has been saved.
    fn scan_target(&self, cx: &App) -> Option<(PathBuf, PathBuf)> {
        let path = self.document.read(cx).path()?.to_path_buf();
        Some((path.parent()?.to_path_buf(), path))
    }

    fn set_assets(&mut self, root: Option<PathBuf>, found: Vec<Asset>, cx: &mut Context<Self>) {
        if root == self.root && found == self.assets {
            return;
        }
        if root != self.root {
            self.selected = None;
            self.message = None;
        }
        self.root = root;
        self.assets = found;
        self.load_fonts(cx);
        cx.notify();
    }

    /// Scans again now, as after importing.
    fn rescan(&mut self, cx: &mut Context<Self>) {
        let target = self.scan_target(cx);
        let found = target
            .as_ref()
            .map(|(root, file)| assets::scan(root, Some(file)))
            .unwrap_or_default();
        self.set_assets(target.map(|(r, _)| r), found, cx);
    }

    fn load_fonts(&mut self, cx: &mut Context<Self>) {
        let new: Vec<_> = self
            .assets
            .iter()
            .filter(|a| a.kind == AssetKind::Font && a.family.is_some())
            .filter(|a| !self.loaded_fonts.contains(&a.path))
            .map(|a| a.path.clone())
            .collect();
        let mut data = Vec::new();
        for path in new {
            if let Ok(bytes) = std::fs::read(&path) {
                // Rotated text draws glyph outlines from the font file itself.
                if !cfg!(test) {
                    crate::rotated_paint::add_font_data(bytes.clone());
                }
                data.push(Cow::Owned(bytes));
            }
            self.loaded_fonts.insert(path);
        }
        if !data.is_empty() {
            if let Err(err) = cx.text_system().add_fonts(data) {
                self.message = Some(format!("Could not load a font: {err}"));
            }
        }
    }

    fn asset(&self, relative: &str) -> Option<&Asset> {
        self.assets.iter().find(|a| a.relative == relative)
    }

    fn add_to_scene(&mut self, relative: &str, cx: &mut Context<Self>) {
        let Some(asset) = self.asset(relative).cloned() else {
            return;
        };
        if !commands::add_asset_item(&self.document, &asset, None, None, cx) {
            self.message = Some(format!(
                "{} files can't be placed in the scene yet.",
                asset.kind.label()
            ));
            cx.notify();
        }
    }

    /// Asks for files and copies them into the project.
    fn pick_files(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await {
                this.update(cx, |this, cx| this.import(&root, &paths, cx))
                    .ok();
            }
        })
        .detach();
    }

    fn import(&mut self, root: &Path, paths: &[PathBuf], cx: &mut Context<Self>) {
        match assets::import(root, paths) {
            Ok(imported) => {
                self.message = Some(match imported.as_slice() {
                    [] => "Nothing to add.".to_string(),
                    [one] => format!("Added {}.", one.relative),
                    many => format!("Added {} files.", many.len()),
                });
                self.selected = imported.last().map(|a| a.relative.clone());
            }
            Err(err) => self.message = Some(format!("Could not add the files: {err}")),
        }
        self.rescan(cx);
        cx.notify();
    }

    fn on_external_drop(&mut self, paths: &ExternalPaths, _: &mut Window, cx: &mut Context<Self>) {
        match self.root.clone() {
            Some(root) => self.import(&root, paths.paths(), cx),
            None => {
                self.message = Some("Save the file first; assets go in its folder.".into());
                cx.notify();
            }
        }
    }

    fn ensure_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextField> {
        if let Some(filter) = &self.filter {
            return filter.clone();
        }
        let filter = cx.new(|cx| {
            let mut field = TextField::new("", window, cx);
            field.set_placeholder("Filter");
            field
        });
        cx.observe(&filter, |_, _, cx| cx.notify()).detach();
        self.filter = Some(filter.clone());
        filter
    }

    fn thumbnail(asset: &Asset) -> gpui::AnyElement {
        let frame = div()
            .flex_none()
            .size(px(THUMB))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .bg(theme::field_bg())
            .overflow_hidden();
        match asset.kind {
            AssetKind::Image => frame
                .child(
                    img(asset.path.clone())
                        .size(px(THUMB - 4.))
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element(),
            AssetKind::Font => frame
                .text_sm()
                .text_color(theme::text())
                .when_some(asset.family.clone(), |el, family| el.font_family(family))
                .child("Aa")
                .into_any_element(),
            kind => frame
                .text_xs()
                .text_color(theme::text_muted())
                .child(match kind {
                    AssetKind::Sound => "♪",
                    AssetKind::Video => "▶",
                    AssetKind::Shader => "fx",
                    AssetKind::Qml => "{ }",
                    _ => "·",
                })
                .into_any_element(),
        }
    }

    fn info(asset: &Asset) -> String {
        match (asset.kind, asset.size, &asset.family) {
            (AssetKind::Image, Some((w, h)), _) => format!("{w} × {h}"),
            (AssetKind::Font, _, Some(family)) => family.clone(),
            (kind, _, _) => kind.label().to_string(),
        }
    }

    fn row(&self, asset: &Asset, cx: &mut Context<Self>) -> impl IntoElement {
        let relative = asset.relative.clone();
        let selected = self.selected.as_deref() == Some(relative.as_str());
        let draggable = asset.kind.item_type().is_some();
        div()
            .id(SharedString::from(format!("asset-{relative}")))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py(px(2.))
            .text_xs()
            .when(selected, |row| row.bg(theme::selection()))
            .when(!selected, |row| row.hover(|row| row.bg(theme::header_bg())))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener({
                    let relative = relative.clone();
                    move |this, event: &MouseDownEvent, _, cx| {
                        this.selected = Some(relative.clone());
                        this.message = None;
                        if event.click_count >= 2 {
                            this.add_to_scene(&relative, cx);
                        }
                        cx.notify();
                    }
                }),
            )
            .when(draggable, |row| {
                row.on_drag(
                    AssetDrag(asset.clone()),
                    |drag: &AssetDrag, _: Point<Pixels>, _, cx| {
                        cx.new(|_| AssetDragPreview {
                            label: drag.0.file_name().to_string().into(),
                        })
                    },
                )
            })
            .child(Self::thumbnail(asset))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .text_color(theme::text())
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(asset.file_name().to_string()),
                    )
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(Self::info(asset)),
                    ),
            )
    }
}

impl Render for AssetsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let filter_field = self.ensure_filter(window, cx);
        let filter = filter_field.read(cx).text().to_string();
        let has_root = self.root.is_some();
        let header = panel_header("").justify_end().child(
            div()
                .flex()
                .gap_1()
                .child(
                    small_button("assets-add", "+", has_root)
                        .on_click(cx.listener(|this, _, window, cx| this.pick_files(window, cx))),
                )
                .child(
                    small_button("assets-refresh", "⟳", has_root)
                        .on_click(cx.listener(|this, _, _, cx| this.rescan(cx))),
                ),
        );

        let visible: Vec<Asset> = self
            .assets
            .iter()
            .filter(|a| assets::matches(a, &filter))
            .cloned()
            .collect();
        let mut body: Vec<gpui::AnyElement> = Vec::new();
        if !has_root {
            body.push(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child("Save the file to see the images, fonts and other files in its folder.")
                    .into_any_element(),
            );
        } else if visible.is_empty() {
            body.push(
                div()
                    .p_2()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(if self.assets.is_empty() {
                        "No assets yet. Add files with + or drop them here."
                    } else {
                        "No assets match the filter."
                    })
                    .into_any_element(),
            );
        }
        for (folder, group) in assets::by_folder(&visible) {
            let folder = folder.to_string();
            let collapsed = self.collapsed.contains(&folder) && filter.is_empty();
            let label = if folder.is_empty() {
                "Project".to_string()
            } else {
                folder.clone()
            };
            body.push(
                div()
                    .id(SharedString::from(format!("asset-folder-{folder}")))
                    .flex()
                    .gap_1()
                    .px_2()
                    .pt_1()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_muted())
                    .cursor_pointer()
                    .child(if collapsed { "▸" } else { "▾" })
                    .child(format!("{label} ({})", group.len()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed.remove(&folder) {
                            this.collapsed.insert(folder.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            if !collapsed {
                for asset in group {
                    body.push(self.row(asset, cx).into_any_element());
                }
            }
        }

        let selected = self
            .selected
            .as_deref()
            .and_then(|r| self.asset(r))
            .cloned();
        let footer = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .border_t_1()
            .border_color(theme::border())
            .text_xs()
            .text_color(theme::text_muted())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(match (&self.message, &selected) {
                        (Some(message), _) => message.clone(),
                        (None, Some(asset)) => asset.relative.clone(),
                        (None, None) => "Drag an image or font into the scene.".into(),
                    }),
            )
            .when_some(
                selected.filter(|a| a.kind.item_type().is_some()),
                |el, asset| {
                    el.child(small_button("assets-place", "Add to scene", true).on_click(
                        cx.listener(move |this, _, _, cx| this.add_to_scene(&asset.relative, cx)),
                    ))
                },
            );

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .on_drop(cx.listener(Self::on_external_drop))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.bg(theme::header_bg()))
            .child(header)
            .child(div().flex_none().p_1().child(filter_field))
            .child(
                div()
                    .id("assets-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb_1()
                    .children(body),
            )
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::Selection;
    use gpui::TestAppContext;

    #[gpui::test]
    fn dragging_assets_makes_items(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let logo = dir.path().join("images/Company-Logo.png");
        std::fs::create_dir_all(logo.parent().unwrap()).unwrap();
        // A PNG header of 64 × 32.
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&64u32.to_be_bytes());
        png.extend_from_slice(&32u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        std::fs::write(&logo, png).unwrap();
        let asset = assets::read_asset(dir.path(), &logo).unwrap();

        let document = cx.update(|cx| {
            let selection = cx.new(|_| Selection::default());
            cx.new(|_| Document::new(scene::sample::screen01(), selection))
        });
        cx.update(|cx| {
            assert!(commands::add_asset_item(
                &document,
                &asset,
                None,
                Some((40.4, 10.)),
                cx
            ));
        });
        document.read_with(cx, |doc, cx| {
            let id = doc.selection().read(cx).primary().unwrap();
            let item = doc.scene().item(id).unwrap();
            assert_eq!(item.type_name, "Image");
            assert_eq!(item.name, "company_Logo1");
            assert_eq!(item.parent, Some(doc.scene().root()));
            let num = |p: &str| doc.resolve(id, p).and_then(|v| v.as_f64()).unwrap();
            assert_eq!((num("x"), num("y")), (40., 10.));
            assert_eq!((num("width"), num("height")), (64., 32.));
            assert_eq!(
                doc.resolve(id, "source"),
                Some(scene::PropValue::Url("images/Company-Logo.png".into()))
            );
        });

        let font = Asset {
            kind: AssetKind::Font,
            family: Some("Brand Sans".into()),
            ..assets::read_asset(dir.path(), &dir.path().join("fonts/Brand.ttf")).unwrap()
        };
        cx.update(|cx| assert!(commands::add_asset_item(&document, &font, None, None, cx)));
        document.read_with(cx, |doc, cx| {
            let id = doc.selection().read(cx).primary().unwrap();
            assert_eq!(doc.scene().item(id).unwrap().type_name, "Text");
            assert_eq!(
                doc.resolve(id, "font.family"),
                Some(scene::PropValue::String("Brand Sans".into()))
            );
        });

        let sound = Asset {
            kind: AssetKind::Sound,
            ..font.clone()
        };
        cx.update(|cx| assert!(!commands::add_asset_item(&document, &sound, None, None, cx)));
    }
}
