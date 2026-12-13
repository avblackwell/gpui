//! Annotations on items and on the file, read from and written to the Designer block.

use scene::{Annotation, Comment, FileAnnotation, Op, ReviewStatus, SceneDocument};

const FILE: &str = r#"import QtQuick

Rectangle {
    id: root
    width: 200
    height: 100

    Rectangle {
        id: button
    }
}

/*##^##
Designer {
    D{i:0;autoSize:true;globalAnnotation:"1 //;;// Review //;;// Sam //;;// Check colors; spacing //;;// 10";globalAnnotationStatus:"1"}
    D{i:1;annotation:"1 //;;// Size //;;// Alex //;;// Make it \"bigger\" //;;// 20";customId:"Main button"}
}
##^##*/
"#;

fn load(text: &str) -> SceneDocument {
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    loaded.document
}

#[test]
fn annotations_load_and_save_unchanged() {
    let doc = load(FILE);
    let button = doc.find_by_name("button").unwrap();
    let annotation = button.annotation.as_ref().unwrap();
    assert_eq!(annotation.name, "Main button");
    assert_eq!(annotation.comments[0].text, "Make it \"bigger\"");
    let file = doc.file_annotation();
    assert_eq!(file.status, Some(ReviewStatus::InReview));
    assert_eq!(file.comments[0].text, "Check colors; spacing");
    assert_eq!(doc.to_qml(), FILE);
}

#[test]
fn editing_annotations_is_undoable() {
    let mut doc = load(FILE);
    let button = doc.find_by_name("button").unwrap().id;
    let root = doc.root();
    let inverse = doc
        .apply(Op::SetAnnotation {
            id: root,
            annotation: Some(Annotation {
                name: String::new(),
                comments: vec![Comment {
                    title: "Root".into(),
                    author: "Kim".into(),
                    text: "Two\nlines".into(),
                    timestamp: 5,
                }],
            }),
        })
        .unwrap();
    doc.apply(Op::SetAnnotation {
        id: button,
        annotation: None,
    })
    .unwrap();
    doc.apply(Op::SetFileAnnotation {
        annotation: FileAnnotation {
            comments: Vec::new(),
            status: Some(ReviewStatus::Done),
        },
    })
    .unwrap();
    let text = doc.to_qml();
    assert!(
        text.contains(r#"annotation:"1 //;;// Root //;;// Kim //;;// Two\nlines //;;// 5""#),
        "{text}"
    );
    assert!(text.contains(r#"globalAnnotationStatus:"2""#), "{text}");
    assert!(
        !text.contains("customId") && !text.contains("globalAnnotation:"),
        "{text}"
    );

    let reread = load(&text);
    assert_eq!(
        reread
            .item(reread.root())
            .unwrap()
            .annotation
            .as_ref()
            .unwrap()
            .comments[0]
            .text,
        "Two\nlines"
    );
    assert!(reread.find_by_name("button").unwrap().annotation.is_none());

    doc.apply(inverse).unwrap();
    assert!(doc.item(root).unwrap().annotation.is_none());
}
