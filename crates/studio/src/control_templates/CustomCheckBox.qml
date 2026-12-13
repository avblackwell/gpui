import QtQuick

Item {
    id: control
    width: 160
    height: 40

    property bool checked: true
    property string text: qsTr("Check Box")

    Rectangle {
        id: box
        x: 0
        y: 8
        width: 24
        height: 24
        color: "#00000000"
        radius: 4
        border.color: "#047eff"
        border.width: 2

        Rectangle {
            id: mark
            x: 6
            y: 6
            width: 12
            height: 12
            color: "#047eff"
            radius: 2
        }
    }

    Text {
        id: label
        x: 34
        y: 0
        width: 126
        height: 40
        color: "#047eff"
        text: control.text
        font.pixelSize: 16
        verticalAlignment: Text.AlignVCenter
    }

    MouseArea {
        id: mouseArea
        x: 0
        y: 0
        width: 160
        height: 40
        onClicked: control.checked = !control.checked
    }

    states: [
        State {
            name: "unchecked"
            when: !control.checked
            PropertyChanges {
                target: mark
                visible: false
            }
        }
    ]
}
