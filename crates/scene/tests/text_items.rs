//! Text, TextEdit and TextInput: their properties, the text they show by format and echo
//! mode, weights, and sizing.

use scene::{Evaluator, PropValue, SceneDocument};

const FILE: &str = r##"import QtQuick

Item {
    width: 400
    height: 300

    Text { id: plain; text: "Hello" }
    Text { id: auto; text: "Hi <b>there</b>" }
    Text { id: forcedPlain; text: "Hi <b>there</b>"; textFormat: Text.PlainText }
    Text { id: md; text: "**Bold** move"; textFormat: Text.MarkdownText }
    Text { id: heavy; text: "Heavy"; font.weight: Font.Black; font.underline: true }
    TextEdit { id: edit; text: "Hi <b>there</b>" }
    TextEdit { id: richEdit; text: "Hi <b>there</b>"; textFormat: TextEdit.RichText }
    TextEdit { id: wrapped; text: "one two three four five"; width: 40; wrapMode: TextEdit.WordWrap }
    TextInput { id: input; text: "Hello" }
    TextInput { id: secret; text: "Hello"; echoMode: TextInput.Password }
}
"##;

#[test]
fn text_items_show_their_text_by_format() {
    let doc = SceneDocument::from_qml(FILE).unwrap().document;
    let eval = Evaluator::new(&doc, None);
    let id = |n: &str| doc.find_by_name(n).unwrap().id;
    let shown = |n: &str| eval.display_text(id(n)).text;

    assert_eq!(shown("plain"), "Hello");
    // Text guesses rich text like Qt; TextEdit shows markup unless told otherwise.
    assert_eq!(shown("auto"), "Hi there");
    assert_eq!(eval.display_text(id("auto")).spans.len(), 1);
    assert_eq!(shown("forcedPlain"), "Hi <b>there</b>");
    assert_eq!(shown("md"), "Bold move");
    assert_eq!(shown("edit"), "Hi <b>there</b>");
    assert_eq!(shown("richEdit"), "Hi there");
    assert_eq!(shown("input"), "Hello");
    assert_eq!(shown("secret").chars().count(), 5);
    assert!(!shown("secret").contains('H'));

    assert_eq!(eval.font_weight(id("heavy")), 900);
    assert!(eval.font(id("heavy")).bold);
    assert_eq!(eval.font_weight(id("plain")), 400);
}

#[test]
fn text_edit_and_input_size_to_their_text() {
    let doc = SceneDocument::from_qml(FILE).unwrap().document;
    let eval = Evaluator::new(&doc, None);
    let id = |n: &str| doc.find_by_name(n).unwrap().id;
    let size = |n: &str| eval.geometry(id(n)).size;
    assert_eq!(size("input"), size("plain"));
    assert!(
        size("edit").x > size("auto").x,
        "markup is measured as text"
    );
    // Wrapped at 40 units, the edit grows to several lines.
    assert_eq!(size("wrapped").x, 40.);
    assert!(size("wrapped").y >= 3. * eval.font(id("wrapped")).line_height());
}

#[test]
fn text_properties_are_edited_and_saved() {
    let registry = scene::TypeRegistry::builtin();
    let input = registry.get("TextInput").unwrap();
    assert!(input.prop("echoMode").is_some());
    assert!(input.prop("wrapMode").is_none(), "TextInput is one line");
    let edit = registry.get("TextEdit").unwrap();
    assert_eq!(
        edit.prop("textFormat").unwrap().default,
        PropValue::Enum("PlainText".into())
    );
    assert!(edit.prop("font.weight").is_some());

    let loaded = SceneDocument::from_qml(FILE).unwrap().document;
    let qml = loaded.to_qml();
    assert!(qml.contains("font.weight: Font.Black"), "{qml}");
    assert!(qml.contains("textFormat: TextEdit.RichText"), "{qml}");
    assert!(qml.contains("echoMode: TextInput.Password"), "{qml}");
    let heavy = loaded.find_by_name("heavy").unwrap();
    assert_eq!(
        heavy.props.get("font.weight"),
        Some(&PropValue::Enum("Font.Black".into()))
    );
}
