import QtQuick

Item {
    id: control
    width: 200
    height: 40

    property real value: 0.5

    Rectangle {
        id: track
        x: 0
        y: 18
        width: 200
        height: 4
        color: "#bdbebf"
        radius: 2
    }

    Rectangle {
        id: fill
        x: 0
        y: 18
        width: control.value * 200
        height: 4
        color: "#047eff"
        radius: 2
    }

    Rectangle {
        id: handle
        x: control.value * 176
        y: 8
        width: 24
        height: 24
        color: "#ffffff"
        radius: 12
        border.color: "#047eff"
        border.width: 2
    }

    MouseArea {
        id: mouseArea
        x: 0
        y: 0
        width: 200
        height: 40
        onPressed: mouse => control.value = Math.max(0, Math.min(1, (mouse.x - 12) / 176))
        onPositionChanged: mouse => control.value = Math.max(0, Math.min(1, (mouse.x - 12) / 176))
    }

    states: [
        State {
            name: "pressed"
            when: mouseArea.pressed
            PropertyChanges {
                target: handle
                color: "#047eff"
            }
        }
    ]
}
