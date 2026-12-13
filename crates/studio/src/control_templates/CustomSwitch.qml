import QtQuick

Item {
    id: control
    width: 160
    height: 40

    property bool checked: true
    property string text: qsTr("Switch")

    Rectangle {
        id: track
        x: 0
        y: 7
        width: 48
        height: 26
        color: "#047eff"
        radius: 13
        border.color: "#047eff"
        border.width: 2

        Rectangle {
            id: knob
            x: 25
            y: 3
            width: 20
            height: 20
            color: "#ffffff"
            radius: 10
        }
    }

    Text {
        id: label
        x: 58
        y: 0
        width: 102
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
            name: "off"
            when: !control.checked
            PropertyChanges {
                target: track
                color: "#00000000"
            }
            PropertyChanges {
                target: knob
                x: 3
                color: "#047eff"
            }
        }
    ]
}
