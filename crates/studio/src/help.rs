//! Context help: F1 opens the Qt documentation for what is under the pointer or the
//! cursor. A property in Properties opens its entry on its type's page, a type name in
//! the code or the selected item opens the type's page, and anything else opens Qt
//! Design Studio's manual.

use scene::TypeInfo;

pub const MANUAL: &str = "https://doc.qt.io/qtdesignstudio/index.html";
const QT: &str = "https://doc.qt.io/qt-6";
const STUDIO: &str = "https://doc.qt.io/qtdesignstudio";

/// Properties every item has, documented on Item's page.
const ITEM_PROPS: &[&str] = &[
    "x",
    "y",
    "z",
    "width",
    "height",
    "implicitWidth",
    "implicitHeight",
    "rotation",
    "scale",
    "visible",
    "opacity",
    "clip",
    "enabled",
    "focus",
    "state",
    "states",
    "transitions",
    "children",
    "parent",
    "layer",
    "antialiasing",
    "smooth",
    "transformOrigin",
];

/// The documentation page of a type from `module`.
pub fn type_url(name: &str, module: &str) -> String {
    let page = format!(
        "qml-{}-{}.html",
        module.to_lowercase().replace('.', "-"),
        name.to_lowercase()
    );
    match module {
        // QtQuick re-exports the models from QtQml.Models, which documents them.
        _ if name == "ListModel" || name == "ListElement" => {
            format!("{QT}/qml-qtqml-models-{}.html", name.to_lowercase())
        }
        _ if module.starts_with("QtQuick.Studio") => format!("{STUDIO}/{page}"),
        _ => format!("{QT}/{page}"),
    }
}

/// The entry for property `prop` of a type: on Item's page for the properties every item
/// has, otherwise on the type's own page.
pub fn property_url(info: &TypeInfo, prop: &str) -> String {
    let head = prop.split('.').next().unwrap_or(prop);
    let page = if ITEM_PROPS.contains(&head) || head == "anchors" {
        type_url("Item", "QtQuick")
    } else {
        type_url(info.name, info.module)
    };
    format!("{page}#{prop}-prop")
}

/// The identifier around byte `at` in `text`, such as a type name under the cursor.
pub fn word_at(text: &str, at: usize) -> Option<&str> {
    let at = at.min(text.len());
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let end = text[at..]
        .find(|c: char| !is_word(c))
        .map_or(text.len(), |n| at + n);
    (start < end).then(|| &text[start..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use scene::TypeRegistry;

    #[test]
    fn urls_follow_the_qt_documentation() {
        let types = TypeRegistry::builtin();
        let rect = types.get("Rectangle").unwrap();
        assert_eq!(
            type_url(rect.name, rect.module),
            "https://doc.qt.io/qt-6/qml-qtquick-rectangle.html"
        );
        assert_eq!(
            property_url(rect, "color"),
            "https://doc.qt.io/qt-6/qml-qtquick-rectangle.html#color-prop"
        );
        assert_eq!(
            property_url(rect, "width"),
            "https://doc.qt.io/qt-6/qml-qtquick-item.html#width-prop"
        );
        assert_eq!(
            property_url(rect, "anchors.fill"),
            "https://doc.qt.io/qt-6/qml-qtquick-item.html#anchors.fill-prop"
        );
        assert_eq!(
            type_url("Button", "QtQuick.Controls"),
            "https://doc.qt.io/qt-6/qml-qtquick-controls-button.html"
        );
        assert_eq!(
            type_url("RowLayout", "QtQuick.Layouts"),
            "https://doc.qt.io/qt-6/qml-qtquick-layouts-rowlayout.html"
        );
        assert_eq!(
            type_url("AndOperator", "QtQuick.Studio.LogicHelper"),
            "https://doc.qt.io/qtdesignstudio/qml-qtquick-studio-logichelper-andoperator.html"
        );
        assert_eq!(
            type_url("ListModel", "QtQuick"),
            "https://doc.qt.io/qt-6/qml-qtqml-models-listmodel.html"
        );
    }

    #[test]
    fn words_are_found_around_the_cursor() {
        let text = "Rectangle {\n    color: \"red\"\n}";
        assert_eq!(word_at(text, 0), Some("Rectangle"));
        assert_eq!(word_at(text, 4), Some("Rectangle"));
        assert_eq!(word_at(text, 9), Some("Rectangle"));
        assert_eq!(word_at(text, 10), None);
        assert_eq!(word_at(text, 18), Some("color"));
    }
}
