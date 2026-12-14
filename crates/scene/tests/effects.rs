//! Design effects: reading, writing in place and editing `DesignEffect` objects.

use scene::{DesignEffect, Op, Rgba, SceneDocument, Shadow};

const FILE: &str = r##"import QtQuick
import QtQuick.Studio.DesignEffects

Rectangle {
    id: root
    width: 200
    height: 100

    Rectangle {
        id: card
        width: 80
        height: 40
        DesignEffect {
            layerBlurRadius: 2
            effects: [
                DesignDropShadow { blur: 8; offsetY: 2 },
                DesignInnerShadow {
                    color: "#80ff0000"
                }
            ]
        }
    }
}
"##;

fn load(text: &str) -> SceneDocument {
    let loaded = SceneDocument::from_qml(text).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    loaded.document
}

#[test]
fn effects_are_read_and_kept_as_written() {
    let doc = load(FILE);
    let effect = doc.find_by_name("card").unwrap().effect.clone().unwrap();
    assert_eq!(effect.layer_blur, 2.);
    assert_eq!(effect.shadows.len(), 2);
    assert_eq!(effect.shadows[0].blur, 8.);
    assert_eq!(effect.shadows[0].offset_y, 2.);
    assert!(effect.shadows[1].inner);
    assert_eq!(
        effect.shadows[1].color,
        Rgba::from_hex("#80ff0000").unwrap()
    );
    assert_eq!(doc.to_qml(), FILE);
}

#[test]
fn edited_effects_are_rewritten_and_read_back() {
    let mut doc = load(FILE);
    let card = doc.find_by_name("card").unwrap().id;
    let mut effect = doc.item(card).unwrap().effect.clone().unwrap();
    effect.shadows.remove(1);
    effect.shadows[0].spread = 3.;
    effect.background_blur = 12.;
    effect.background_layer = Some("root".into());
    let inverse = doc
        .apply(Op::SetDesignEffect {
            id: card,
            effect: Some(effect.clone()),
        })
        .unwrap();
    let text = doc.to_qml();
    assert!(
        text.contains(
            "        DesignEffect {\n            layerBlurRadius: 2\n            backgroundBlurRadius: 12\n            backgroundLayer: root\n            effects: [\n                DesignDropShadow {\n                    blur: 8\n                    offsetY: 2\n                    spread: 3\n                }\n            ]\n        }\n"
        ),
        "{text}"
    );
    assert_eq!(
        load(&text).find_by_name("card").unwrap().effect.as_ref(),
        Some(&effect)
    );
    doc.apply(inverse).unwrap();
    assert_eq!(doc.to_qml(), FILE);
}

#[test]
fn effects_can_be_added_and_removed() {
    let mut doc = load(
        "import QtQuick\nItem {\n    Rectangle {\n        id: a\n        width: 10\n    }\n}\n",
    );
    let a = doc.find_by_name("a").unwrap().id;
    doc.apply(Op::SetDesignEffect {
        id: a,
        effect: Some(DesignEffect::with_drop_shadow()),
    })
    .unwrap();
    assert!(doc
        .to_qml()
        .contains("        width: 10\n        DesignEffect {\n            effects: [\n                DesignDropShadow {}\n            ]\n        }\n"));
    doc.apply(Op::SetDesignEffect {
        id: a,
        effect: None,
    })
    .unwrap();
    assert!(!doc.to_qml().contains("DesignEffect"));
    let mut bad = DesignEffect::default();
    bad.shadows.push(Shadow {
        blur: -1.,
        ..Shadow::new(false)
    });
    assert!(doc
        .apply(Op::SetDesignEffect {
            id: a,
            effect: Some(bad)
        })
        .is_err());
}

#[test]
fn effects_with_bindings_stay_text() {
    let text = "import QtQuick\nItem {\n    Rectangle {\n        id: a\n        DesignEffect { layerBlurRadius: root.width / 10 }\n    }\n}\n";
    let doc = load(text);
    assert!(doc.find_by_name("a").unwrap().effect.is_none());
    assert_eq!(doc.to_qml(), text);
}

#[test]
fn blurs_and_inner_shadows_are_kept_when_drop_shadows_change() {
    // The editor offers drop shadows only; the rest of a file's effect is kept.
    let mut doc = load(FILE);
    let card = doc.find_by_name("card").unwrap().id;
    let mut effect = doc.item(card).unwrap().effect.clone().unwrap();
    effect.shadows[0].offset_y = 6.;
    doc.apply(Op::SetDesignEffect {
        id: card,
        effect: Some(effect.clone()),
    })
    .unwrap();
    let reread = load(&doc.to_qml());
    let kept = reread.find_by_name("card").unwrap().effect.clone().unwrap();
    assert_eq!(kept.layer_blur, 2.);
    assert!(kept.shadows[1].inner);
    assert_eq!(kept, effect);
}

#[test]
fn files_with_drop_shadows_save_unchanged() {
    // The editor no longer adds, edits or draws design effects, but keeps them as written.
    let text = "import QtQuick\nimport QtQuick.Studio.DesignEffects\n\nItem {\n    Rectangle {\n        id: card\n        width: 80\n        height: 40\n        DesignEffect {\n            effects: [\n                DesignDropShadow { blur: 12; offsetY: 6; color: \"#40000000\" }\n            ]\n        }\n    }\n}\n";
    let doc = load(text);
    assert!(doc.find_by_name("card").unwrap().effect.is_some());
    assert_eq!(doc.to_qml(), text);
}
