//! The Components library: every entry can be added, search, drop targets, and imports
//! added with an item undo with it.

use scene::catalog::{self, GROUPS};
use scene::{Op, OpError, PropValue, SceneDocument};

#[test]
fn every_component_can_be_added_and_saved() {
    let mut doc = SceneDocument::new("Rectangle", "root");
    for component in catalog::components() {
        assert!(GROUPS.contains(&component.group), "{}", component.type_name);
        let type_info = doc
            .types()
            .get(component.type_name)
            .unwrap_or_else(|| panic!("{} is not registered", component.type_name));
        let (info, visual) = (type_info.module, type_info.visual);
        assert!(!info.is_empty());
        let (id, ops) = component.insert_ops(&doc, doc.root(), 0, 10., 20.);
        doc.apply_all(ops)
            .unwrap_or_else(|err| panic!("adding {}: {err}", component.type_name));
        let item = doc.item(id).unwrap();
        // Non-visual objects, such as logic helpers, have no position.
        if visual {
            assert_eq!(item.props["x"], PropValue::Number(10.));
        } else {
            assert!(!item.props.contains_key("x"));
        }
        assert!(doc.has_import(info));
    }

    // Everything added reads back as items of the same types.
    let text = doc.to_qml();
    let loaded = SceneDocument::from_qml(&text).unwrap().document;
    let types = |doc: &SceneDocument| {
        let mut types: Vec<_> = doc.items().map(|item| item.type_name.clone()).collect();
        types.sort();
        types
    };
    assert_eq!(types(&loaded), types(&doc));
    assert!(text.starts_with(
        "import QtQuick\nimport QtQuick.Controls\nimport QtQuick.Layouts\nimport QtQuick.Studio.Components\nimport QtQuick.Studio.LogicHelper\n\n"
    ));
}

#[test]
fn library_order_follows_groups() {
    let groups: Vec<_> = catalog::components().iter().map(|c| c.group).collect();
    let mut sorted = groups.clone();
    sorted.sort_by_key(|g| GROUPS.iter().position(|x| x == g));
    assert_eq!(groups, sorted);
    let mut names: Vec<_> = catalog::components().iter().map(|c| c.type_name).collect();
    names.sort();
    names.dedup();
    assert_eq!(
        names.len(),
        catalog::components().len(),
        "duplicate entries"
    );
}

#[test]
fn search_matches_labels_and_type_names() {
    let names = |query: &str| -> Vec<_> {
        catalog::search(query)
            .into_iter()
            .map(|c| c.type_name)
            .collect()
    };
    assert_eq!(
        names(""),
        catalog::components()
            .iter()
            .map(|c| c.type_name)
            .collect::<Vec<_>>()
    );
    assert_eq!(names("mouse"), ["MouseArea"]);
    assert_eq!(names("MOUSEAREA"), ["MouseArea"]);
    assert_eq!(names("mouse area"), ["MouseArea"]);
    assert!(names("layout").contains(&"GridLayout"));
    assert!(names("button").contains(&"RadioButton"));
    assert!(names("zzz").is_empty());
}

#[test]
fn drop_target_goes_inside_containers_else_after() {
    let doc = scene::sample::screen01();
    let root = doc.root();
    let root_children = doc.item(root).unwrap().children.clone();
    assert_eq!(
        catalog::drop_target(&doc, root),
        Some((root, root_children.len()))
    );
    for (ix, child) in root_children.iter().enumerate() {
        let info = doc.type_info(*child).unwrap();
        let expected = if info.container {
            (*child, doc.item(*child).unwrap().children.len())
        } else {
            (root, ix + 1)
        };
        assert_eq!(catalog::drop_target(&doc, *child), Some(expected));
    }
}

#[test]
fn added_import_is_written_after_the_files_imports_and_undoes() {
    let text = "// Login screen\nimport QtQuick 2.15\nimport \"js\" as Js\n\nRectangle {\n    id: root\n}\n";
    let mut doc = SceneDocument::from_qml(text).unwrap().document;
    assert!(doc.has_import("QtQuick"));
    assert!(!doc.has_import("QtQuick.Controls"));
    assert!(!doc.has_import("Js"));
    let before = doc.clone();

    let button = catalog::component("Button").unwrap();
    let (_, ops) = button.insert_ops(&doc, doc.root(), 0, 0., 0.);
    assert!(matches!(&ops[0], Op::AddImport { module } if module == "QtQuick.Controls"));
    let applied = doc.apply_all(ops).unwrap();
    assert!(applied.changes.imports_changed);
    assert_eq!(
        doc.to_qml(),
        "// Login screen\nimport QtQuick 2.15\nimport \"js\" as Js\nimport QtQuick.Controls\n\n\
         Rectangle {\n    id: root\n    Button {\n        id: button1\n        x: 0\n        y: 0\n        width: 100\n        \
         height: 40\n        text: \"Button\"\n    }\n}\n"
    );

    // Adding a second control needs no second import.
    let (_, ops) = button.insert_ops(&doc, doc.root(), 1, 0., 0.);
    assert_eq!(ops.len(), 1);

    applied.revert(&mut doc);
    assert_eq!(doc, before);
    assert_eq!(doc.to_qml(), text);
}

#[test]
fn import_ops_are_validated() {
    let mut doc = SceneDocument::new("Rectangle", "root");
    assert_eq!(
        doc.apply(Op::AddImport {
            module: "QtQuick".into()
        }),
        Err(OpError::DuplicateImport("QtQuick".into()))
    );
    assert_eq!(
        doc.apply(Op::RemoveImport {
            module: "QtQuick".into()
        }),
        Err(OpError::MissingImport("QtQuick".into()))
    );
    assert!(matches!(
        doc.apply(Op::AddImport {
            module: "Qt Quick".into()
        }),
        Err(OpError::InvalidName(_))
    ));
    // Undo restores the same list whatever the order of edits.
    let a = doc
        .apply(Op::AddImport {
            module: "B.Mod".into(),
        })
        .unwrap();
    doc.apply(Op::AddImport {
        module: "A.Mod".into(),
    })
    .unwrap();
    assert_eq!(doc.added_imports(), ["A.Mod", "B.Mod"]);
    let back = doc.apply(a).unwrap();
    doc.apply(back).unwrap();
    assert_eq!(doc.added_imports(), ["A.Mod", "B.Mod"]);
}
