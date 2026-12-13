//! The Annotation Editor: a dialog for an item's annotation (its name and comments) or the
//! file's annotation (comments and a review status). Applying it is one undo step.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    div, prelude::*, px, AnyElement, Context, Entity, FontWeight, IntoElement, Render, Window,
};
use scene::{Annotation, Comment, FileAnnotation, ItemId, Op, ReviewStatus};

use crate::document::Document;
use crate::panels::small_button;
use crate::text_field::TextField;
use crate::theme;

/// What the dialog edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationTarget {
    Item(ItemId),
    File,
}

/// One comment's fields, and when it was written if it is unchanged.
struct CommentFields {
    title: Entity<TextField>,
    author: Entity<TextField>,
    text: Entity<TextField>,
    read: Option<Comment>,
}

/// Newlines are shown as ⏎ in the single-line text field.
const NEWLINE: &str = " ⏎ ";

fn to_field(text: &str) -> String {
    text.replace('\n', NEWLINE)
}

fn from_field(text: &str) -> String {
    text.replace(NEWLINE, "\n").replace('⏎', "\n")
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn default_author() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_default()
}

pub struct AnnotationEditor {
    document: Entity<Document>,
    target: Option<AnnotationTarget>,
    name: Option<Entity<TextField>>,
    comments: Vec<CommentFields>,
    active: usize,
    status: Option<ReviewStatus>,
    /// Where keyboard focus was before the dialog opened, given back when it closes.
    return_focus: Option<gpui::FocusHandle>,
}

impl AnnotationEditor {
    pub fn new(document: Entity<Document>) -> Self {
        Self {
            document,
            target: None,
            name: None,
            comments: Vec::new(),
            active: 0,
            status: None,
            return_focus: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.target.is_some()
    }

    /// Opens the dialog on `target`'s current annotation. A target with none starts with
    /// one empty comment.
    pub fn open(&mut self, target: AnnotationTarget, window: &mut Window, cx: &mut Context<Self>) {
        let scene = self.document.read(cx).scene();
        let (name, comments, status) = match target {
            AnnotationTarget::Item(id) => {
                let annotation = scene
                    .item(id)
                    .and_then(|item| item.annotation.clone())
                    .unwrap_or_default();
                (Some(annotation.name), annotation.comments, None)
            }
            AnnotationTarget::File => {
                let file = scene.file_annotation().clone();
                (None, file.comments, file.status)
            }
        };
        self.name = name.map(|name| cx.new(|cx| TextField::new(name, window, cx)));
        self.comments = comments
            .into_iter()
            .map(|c| self.comment_fields(Some(c), window, cx))
            .collect();
        if self.comments.is_empty() {
            let fields = self.comment_fields(None, window, cx);
            self.comments.push(fields);
        }
        self.active = 0;
        self.status = status;
        self.return_focus = window.focused(cx);
        self.target = Some(target);
        cx.notify();
    }

    fn comment_fields(
        &self,
        comment: Option<Comment>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CommentFields {
        let shown = comment.clone().unwrap_or_else(|| Comment {
            author: default_author(),
            ..Default::default()
        });
        let field = |text: String,
                     placeholder: &'static str,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut field = TextField::new(text, window, cx);
                field.set_placeholder(placeholder);
                field
            })
        };
        CommentFields {
            title: field(shown.title, "Title", window, cx),
            author: field(shown.author, "Author", window, cx),
            text: field(to_field(&shown.text), "Comment", window, cx),
            read: comment,
        }
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
        self.target = None;
        self.name = None;
        self.comments.clear();
        cx.notify();
    }

    /// The comments as typed. Empty comments are dropped; edited ones get a new timestamp.
    fn typed_comments(&self, cx: &Context<Self>) -> Vec<Comment> {
        self.comments
            .iter()
            .filter_map(|fields| {
                let mut comment = Comment {
                    title: fields.title.read(cx).text().trim().to_string(),
                    author: fields.author.read(cx).text().trim().to_string(),
                    text: from_field(fields.text.read(cx).text().trim()),
                    timestamp: 0,
                };
                if comment.title.is_empty() && comment.text.is_empty() {
                    return None;
                }
                comment.timestamp = match &fields.read {
                    Some(read)
                        if read.title == comment.title
                            && read.author == comment.author
                            && read.text == comment.text =>
                    {
                        read.timestamp
                    }
                    _ => now(),
                };
                Some(comment)
            })
            .collect()
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target else { return };
        let comments = self.typed_comments(cx);
        let op = match target {
            AnnotationTarget::Item(id) => {
                let name = self
                    .name
                    .as_ref()
                    .map(|f| f.read(cx).text().trim().to_string())
                    .unwrap_or_default();
                let annotation = Annotation { name, comments };
                Op::SetAnnotation {
                    id,
                    annotation: (!annotation.is_empty()).then_some(annotation),
                }
            }
            AnnotationTarget::File => Op::SetFileAnnotation {
                annotation: FileAnnotation {
                    comments,
                    status: self.status,
                },
            },
        };
        self.document.update(cx, |doc, cx| {
            let _ = doc.transact("Edit annotation", None, cx, |tx| tx.apply(op));
        });
        self.close(window, cx);
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target else { return };
        let op = match target {
            AnnotationTarget::Item(id) => Op::SetAnnotation {
                id,
                annotation: None,
            },
            AnnotationTarget::File => Op::SetFileAnnotation {
                annotation: FileAnnotation::default(),
            },
        };
        self.document.update(cx, |doc, cx| {
            let _ = doc.transact("Remove annotation", None, cx, |tx| tx.apply(op));
        });
        self.close(window, cx);
    }

    fn add_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = self.comment_fields(None, window, cx);
        self.comments.push(fields);
        self.active = self.comments.len() - 1;
        cx.notify();
    }

    fn remove_comment(&mut self, cx: &mut Context<Self>) {
        if self.active < self.comments.len() {
            self.comments.remove(self.active);
        }
        self.active = self.active.min(self.comments.len().saturating_sub(1));
        cx.notify();
    }
}

fn labeled(label: &'static str, field: Entity<TextField>) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(70.))
                .flex_none()
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(div().flex_1().h(px(20.)).child(field))
}

impl Render for AnnotationEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(target) = self.target else {
            return div().into_any_element();
        };
        let scene = self.document.read(cx).scene();
        let title = match target {
            AnnotationTarget::Item(id) => format!(
                "Annotation of {}",
                scene.item(id).map_or("?", |item| item.name.as_str())
            ),
            AnnotationTarget::File => "Annotation of the file".to_string(),
        };

        let tabs: Vec<AnyElement> = self
            .comments
            .iter()
            .enumerate()
            .map(|(ix, fields)| {
                let title = fields.title.read(cx).text().trim().to_string();
                let label = if title.is_empty() {
                    format!("Comment {}", ix + 1)
                } else {
                    title
                };
                small_button(("annotation-tab", ix), label, true)
                    .when(ix == self.active, |b| b.bg(theme::selection()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active = ix;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();

        let active = self.comments.get(self.active).map(|fields| {
            let when = fields
                .read
                .as_ref()
                .filter(|c| c.timestamp > 0)
                .map(|c| format!("Last edited {}", format_time(c.timestamp)));
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(labeled("Title", fields.title.clone()))
                .child(labeled("Author", fields.author.clone()))
                .child(labeled("Text", fields.text.clone()))
                .children(when.map(|w| div().text_color(theme::text_muted()).child(w)))
        });

        let status_row = (target == AnnotationTarget::File).then(|| {
            let current = self.status;
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .w(px(70.))
                        .flex_none()
                        .text_color(theme::text_muted())
                        .child("Status"),
                )
                .children(
                    [None]
                        .into_iter()
                        .chain(ReviewStatus::ALL.into_iter().map(Some))
                        .enumerate()
                        .map(|(ix, status)| {
                            small_button(
                                ("annotation-status", ix),
                                status.map_or("None", ReviewStatus::label),
                                true,
                            )
                            .when(current == status, |b| b.bg(theme::selection()))
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.status = status;
                                    cx.notify();
                                },
                            ))
                        }),
                )
        });

        let dialog = div()
            .id("annotation-editor")
            .w(px(460.))
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(theme::panel_bg())
            .border_1()
            .border_color(theme::border())
            .rounded_md()
            .shadow_lg()
            .text_xs()
            .text_color(theme::text())
            .occlude()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_sm()
                    .child(title),
            )
            .children(self.name.clone().map(|name| labeled("Name", name)))
            .children(status_row)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .children(tabs)
                    .child(
                        small_button("annotation-add-comment", "+ Comment", true).on_click(
                            cx.listener(|this, _, window, cx| this.add_comment(window, cx)),
                        ),
                    )
                    .child(
                        small_button(
                            "annotation-remove-comment",
                            "− Comment",
                            !self.comments.is_empty(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.remove_comment(cx))),
                    ),
            )
            .children(active)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .pt_1()
                    .child(
                        small_button("annotation-remove", "Remove Annotation", true)
                            .on_click(cx.listener(|this, _, window, cx| this.remove(window, cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(small_button("annotation-cancel", "Cancel", true).on_click(
                                cx.listener(|this, _, window, cx| this.close(window, cx)),
                            ))
                            .child(
                                small_button("annotation-apply", "Apply", true)
                                    .bg(theme::accent())
                                    .text_color(gpui::white())
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.apply(window, cx)),
                                    ),
                            ),
                    ),
            );

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.4))
            .child(dialog)
            .into_any_element()
    }
}

/// A timestamp as a UTC date and time, such as `2026-12-13 14:05 UTC`.
fn format_time(timestamp: i64) -> String {
    let days = timestamp.div_euclid(86_400);
    let secs = timestamp.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year}-{month:02}-{day:02} {:02}:{:02} UTC",
        secs / 3600,
        secs % 3600 / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_newlines() {
        assert_eq!(format_time(0), "1970-01-01 00:00 UTC");
        assert_eq!(format_time(1_797_133_720), "2026-12-13 03:48 UTC");
        assert_eq!(from_field(&to_field("a\nb")), "a\nb");
    }
}
