import QtQuick

Item {
    id: control
    width: 140
    height: 40

    property int value: 0
    property int from: 0
    property int to: 99

    Rectangle {
        id: frame
        x: 0
        y: 0
        width: 140
        height: 40
        color: "#00000000"
        radius: 4
        border.color: "#047eff"
        border.width: 1
    }

    Text {
        id: down
        x: 0
        y: 0
        width: 40
        height: 40
        color: "#047eff"
        text: "−"
        font.pixelSize: 22
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }

    Text {
        id: number
        x: 40
        y: 0
        width: 60
        height: 40
        color: "#047eff"
        text: control.value
        font.pixelSize: 16
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }

    Text {
        id: up
        x: 100
        y: 0
        width: 40
        height: 40
        color: "#047eff"
        text: "+"
        font.pixelSize: 22
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }

    MouseArea {
        id: downArea
        x: 0
        y: 0
        width: 40
        height: 40
        onClicked: control.value = Math.max(control.from, control.value - 1)
    }

    MouseArea {
        id: upArea
        x: 100
        y: 0
        width: 40
        height: 40
        onClicked: control.value = Math.min(control.to, control.value + 1)
    }
}
