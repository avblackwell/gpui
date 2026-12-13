//! The Issues view: problems in the open file, each with where it is. Code that does not
//! parse, UI file rules it breaks, bindings that read names nothing defines, objects the
//! editor keeps as code, and images whose file is missing. Clicking an issue selects its
//! item, or shows its line in the Code view.

use std::path::Path;

use gpui::{div, prelude::*, px, App, Context, Entity, EventEmitter, IntoElement, Render, Window};
use scene::diagnostics::{self, Severity};
use scene::{Evaluator, ItemId, SceneDocument};

use super::small_button;
use crate::code::view::CodeView;
use crate::document::Document;
use crate::theme;

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub severity: Severity,
    pub message: String,
    pub item: Option<ItemId>,
    /// 0-based line in the code, when the issue is about the code itself.
    pub line: Option<usize>,
}

/// Types whose `source` names an image file.
const IMAGE_TYPES: &[&str] = &["Image", "BorderImage", "AnimatedImage"];

/// Every issue in the open file, errors first.
pub fn collect(
    scene: &SceneDocument,
    path: Option<&Path>,
    load_warnings: &[String],
    code_problems: Vec<(String, Option<usize>)>,
) -> Vec<Issue> {
    let mut issues: Vec<Issue> = code_problems
        .into_iter()
        .map(|(message, line)| Issue {
            severity: Severity::Error,
            message,
            item: None,
            line,
        })
        .collect();
    issues.extend(diagnostics::check(scene).into_iter().map(|d| Issue {
        severity: d.severity,
        message: d.message,
        item: d.item,
        line: None,
    }));
    issues.extend(load_warnings.iter().map(|warning| Issue {
        severity: Severity::Warning,
        line: warning_line(warning),
        message: warning.clone(),
        item: None,
    }));
    if let Some(dir) = path.and_then(Path::parent) {
        let eval = Evaluator::new(scene, None);
        for (id, _) in scene.flatten() {
            let Some(item) = scene.item(id) else { continue };
            if !IMAGE_TYPES.contains(&item.type_name.as_ref()) {
                continue;
            }
            let source = eval.text(id, "source").unwrap_or_default();
            let remote = source.starts_with("http:") || source.starts_with("https:");
            if !source.is_empty()
                && !remote
                && crate::render::find_image(Some(dir), &source).is_none()
            {
                issues.push(Issue {
                    severity: Severity::Warning,
                    message: format!("{}: the image file {source} was not found.", item.name),
                    item: Some(id),
                    line: None,
                });
            }
        }
    }
    issues.sort_by_key(|i| i.severity);
    issues
}

/// The 0-based line of a load warning that starts "Line N:".
fn warning_line(warning: &str) -> Option<usize> {
    let rest = warning.strip_prefix("Line ")?;
    let n: usize = rest[..rest.find(':')?].parse().ok()?;
    n.checked_sub(1)
}

/// Asks the workspace to show where an issue is.
pub enum IssueEvent {
    Reveal {
        item: Option<ItemId>,
        line: Option<usize>,
    },
}

pub struct IssuesView {
    document: Entity<Document>,
    code: Entity<CodeView>,
    issues: Vec<Issue>,
    show_errors: bool,
    show_warnings: bool,
}

impl EventEmitter<IssueEvent> for IssuesView {}

impl IssuesView {
    pub fn new(document: Entity<Document>, code: Entity<CodeView>, cx: &mut Context<Self>) -> Self {
        cx.observe(&document, |this, _, cx| this.refresh(cx))
            .detach();
        cx.observe(&code, |this, _, cx| this.refresh(cx)).detach();
        let mut this = Self {
            document,
            code,
            issues: Vec::new(),
            show_errors: true,
            show_warnings: true,
        };
        this.issues = this.compute(cx);
        this
    }

    fn compute(&self, cx: &App) -> Vec<Issue> {
        let doc = self.document.read(cx);
        collect(
            doc.scene(),
            doc.path(),
            doc.load_warnings(),
            self.code.read(cx).problems(cx),
        )
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let issues = self.compute(cx);
        if issues != self.issues {
            self.issues = issues;
            cx.notify();
        }
    }

    /// How many errors and warnings there are.
    pub fn counts(&self) -> (usize, usize) {
        let errors = self
            .issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .count();
        (errors, self.issues.len() - errors)
    }

    #[cfg(test)]
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }
}

impl Render for IssuesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (errors, warnings) = self.counts();
        let chip = |id: &'static str, label: String, on: bool| {
            small_button(id, label, true).when(on, |b| b.bg(theme::selection()))
        };
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .h(theme::ROW_HEIGHT)
            .border_b_1()
            .border_color(theme::border())
            .child(
                chip(
                    "issues-errors",
                    format!("Errors ({errors})"),
                    self.show_errors,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_errors = !this.show_errors;
                    cx.notify();
                })),
            )
            .child(
                chip(
                    "issues-warnings",
                    format!("Warnings ({warnings})"),
                    self.show_warnings,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.show_warnings = !this.show_warnings;
                    cx.notify();
                })),
            );
        let mut list = div()
            .id("issues-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let shown: Vec<(usize, &Issue)> = self
            .issues
            .iter()
            .enumerate()
            .filter(|(_, i)| match i.severity {
                Severity::Error => self.show_errors,
                Severity::Warning => self.show_warnings,
            })
            .collect();
        if self.issues.is_empty() {
            list = list.child(
                div()
                    .p_2()
                    .text_color(theme::text_muted())
                    .child("No issues in this file."),
            );
        }
        let names = {
            let scene = self.document.read(cx).scene();
            shown
                .iter()
                .map(|(_, i)| {
                    i.line.map(|l| format!("Line {}", l + 1)).or_else(|| {
                        i.item
                            .and_then(|id| scene.item(id))
                            .map(|item| item.name.clone())
                    })
                })
                .collect::<Vec<_>>()
        };
        for ((ix, issue), place) in shown.into_iter().zip(names) {
            let (mark, color) = match issue.severity {
                Severity::Error => ("✕", gpui::red()),
                Severity::Warning => ("⚠", theme::animated()),
            };
            let (item, line) = (issue.item, issue.line);
            list = list.child(
                div()
                    .id(("issue", ix))
                    .flex()
                    .items_start()
                    .gap_2()
                    .px_2()
                    .py(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::selection()))
                    .child(div().flex_none().text_color(color).child(mark))
                    .child(div().flex_1().child(issue.message.clone()))
                    .children(
                        place.map(|p| div().flex_none().text_color(theme::text_muted()).child(p)),
                    )
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(IssueEvent::Reveal { item, line })),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::panel_bg())
            .text_xs()
            .text_color(theme::text())
            .child(toolbar)
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_cover_code_scene_files_and_images() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("here.png"), b"png").unwrap();
        let path = dir.path().join("Screen.qml");
        let scene = SceneDocument::from_qml(
            r#"import QtQuick

Rectangle {
    id: root
    width: size * 2

    Image {
        id: found
        source: "here.png"
    }

    Image {
        id: lost
        source: "images/gone.png"
    }

    Image {
        id: web
        source: "https://example.com/a.png"
    }
}
"#,
        )
        .unwrap()
        .document;
        let issues = collect(
            &scene,
            Some(&path),
            &["Line 7: the states use features the editor cannot edit yet.".into()],
            vec![("Functions are not supported in UI files.".into(), Some(3))],
        );
        let messages: Vec<&str> = issues.iter().map(|i| i.message.as_str()).collect();
        assert_eq!(issues[0].line, Some(3));
        assert_eq!(issues[0].severity, Severity::Error);
        assert!(messages.contains(&"root.width: size is not defined."));
        let lost = issues
            .iter()
            .find(|i| i.message.contains("gone.png"))
            .unwrap();
        assert_eq!(lost.item, scene.find_by_name("lost").map(|i| i.id));
        assert!(!messages
            .iter()
            .any(|m| m.contains("here.png") || m.contains("example.com")));
        let note = issues
            .iter()
            .find(|i| i.message.starts_with("Line 7"))
            .unwrap();
        assert_eq!((note.severity, note.line), (Severity::Warning, Some(6)));
        // Without a saved file there is no folder to look for images in.
        assert!(!collect(&scene, None, &[], vec![])
            .iter()
            .any(|i| i.message.contains("gone.png")));
    }
}
