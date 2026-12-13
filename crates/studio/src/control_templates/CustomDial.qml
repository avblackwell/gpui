import QtQuick

Item {
    id: control
    width: 100
    height: 100

    property real value: 0.3

    Rectangle {
        id: ring
        x: 0
        y: 0
        width: 100
        height: 100
        color: "#00000000"
        radius: 50
        border.color: "#047eff"
        border.width: 2
    }

    Item {
        id: pointer
        x: 0
        y: 0
        width: 100
        height: 100
        rotation: -140 + control.value * 280

        Rectangle {
            id: handle
            x: 44
            y: 8
            width: 12
            height: 12
            color: "#047eff"
            radius: 6
        }
    }

    Text {
        id: number
        x: 0
        y: 0
        width: 100
        height: 100
        color: "#047eff"
        text: Math.round(control.value * 100)
        font.pixelSize: 18
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }

    MouseArea {
        id: mouseArea
        x: 0
        y: 0
        width: 100
        height: 100
        onPositionChanged: mouse => {
            var angle = Math.atan2(mouse.x - 50, 50 - mouse.y) * 180 / Math.PI
            control.value = Math.max(0, Math.min(1, (angle + 140) / 280))
        }
    }
}
