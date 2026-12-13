//! Qt Quick Controls on the canvas: implicit sizes, tab bars sharing their width, and
//! stacks showing their current page.

use scene::{Evaluator, SceneDocument, Vec2};

const FILE: &str = r##"import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Item {
    id: root
    width: 400
    height: 300

    CheckBox { id: empty }
    Dial { id: dial }
    Label { id: label; text: "Hello" }

    TabBar {
        id: bar
        width: 300
        TabButton { id: one; text: "One" }
        TabButton { id: two; text: "Two" }
        TabButton { id: three; text: "Three" }
    }

    StackLayout {
        id: stack
        width: 200
        height: 100
        currentIndex: 1
        Rectangle { id: first }
        Rectangle { id: second }
    }
}
"##;

#[test]
fn controls_size_themselves_and_bars_and_stacks_arrange_children() {
    let doc = SceneDocument::from_qml(FILE).unwrap().document;
    let eval = Evaluator::new(&doc, None);
    let id = |n: &str| doc.find_by_name(n).unwrap().id;
    let size = |n: &str| eval.geometry(id(n)).size;
    assert_eq!(size("empty"), Vec2 { x: 46., y: 40. });
    assert_eq!(size("dial"), Vec2 { x: 184., y: 184. });
    assert!(size("label").x > 0. && size("label").y > 0.);

    // Three tabs share the bar's 300 units, one unit apart.
    let tab = |n: &str| eval.geometry(id(n));
    assert_eq!(tab("one").origin.x, 0.);
    assert!((tab("two").origin.x - (298. / 3. + 1.)).abs() < 1e-9);
    assert!((tab("three").size.x - 298. / 3.).abs() < 1e-9);
    assert_eq!(tab("one").size.y, 40.);
    assert_eq!(size("bar").y, 40.);

    // Pages fill the stack; only the current one draws.
    assert_eq!(size("first"), Vec2 { x: 200., y: 100. });
    assert_eq!(eval.paint_order(id("stack")), vec![id("second")]);
}
