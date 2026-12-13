import QtQuick
import QtQuick.Layouts

Rectangle {
    id: root
    width: 640
    height: 420
    color: "#f4f5f7"
    property string userName: "Ada"
    property bool online: true

    Rectangle {
        id: header
        height: 56
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        gradient: Gradient {
            orientation: Gradient.Horizontal
            GradientStop { position: 0.0; color: "#41cd52" }
            GradientStop { position: 1.0; color: "#2d9cdb" }
        }
        Image {
            id: logo
            width: 32
            height: 32
            anchors.left: parent.left
            anchors.leftMargin: 16
            anchors.verticalCenter: parent.verticalCenter
            source: "images/logo.png"
        }
        Text {
            id: title
            anchors.left: logo.right
            anchors.leftMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            text: qsTr("Welcome back, %1").arg(root.userName)
            color: "white"
            font.pixelSize: 20
            font.bold: true
        }
        Rectangle {
            id: status
            width: 12
            height: 12
            radius: width / 2
            anchors.right: parent.right
            anchors.rightMargin: 20
            anchors.verticalCenter: parent.verticalCenter
            color: root.online ? "lime" : "red"
            border.color: "white"
            border.width: 2
        }
    }

    RowLayout {
        id: cards
        anchors.top: header.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: 20
        height: 120
        spacing: 16
        Rectangle {
            id: card1
            Layout.fillWidth: true
            Layout.fillHeight: true
            radius: 8
            color: "white"
            border.color: "#dde1e6"
            border.width: 1
            Text {
                id: card1Label
                x: 16
                y: 14
                text: qsTr("Orders")
                color: "#707070"
                font.pixelSize: 13
            }
            Text {
                id: card1Value
                anchors.left: card1Label.left
                anchors.top: card1Label.bottom
                anchors.topMargin: 6
                text: 1200 + 34
                font.pixelSize: 32
                font.bold: true
                color: "#26282a"
            }
        }
        Rectangle {
            id: card2
            Layout.fillWidth: true
            Layout.fillHeight: true
            radius: 8
            color: "white"
            border.color: "#dde1e6"
            border.width: 1
            Text {
                x: 16
                y: 14
                text: qsTr("Revenue")
                color: "#707070"
                font.pixelSize: 13
            }
            Text {
                x: 16
                y: 40
                text: "$" + (48.5 * 2).toFixed(2) + "k"
                font.pixelSize: 32
                font.bold: true
                color: "steelblue"
            }
        }
        Rectangle {
            id: photoCard
            Layout.preferredWidth: 180
            Layout.fillHeight: true
            radius: 8
            clip: true
            color: "#26282a"
            Image {
                anchors.fill: parent
                source: "images/photo.png"
                fillMode: Image.PreserveAspectCrop
            }
            Rectangle {
                id: overflow
                x: 140
                y: 80
                width: 80
                height: 80
                color: "orange"
                opacity: 0.8
            }
        }
    }

    Column {
        id: list
        anchors.top: cards.bottom
        anchors.topMargin: 20
        anchors.left: parent.left
        anchors.leftMargin: 20
        width: 300
        spacing: 8
        Rectangle { width: parent.width; height: 36; radius: 4; color: "white"
            Text { anchors.fill: parent; anchors.leftMargin: 12; verticalAlignment: Text.AlignVCenter; text: qsTr("Inbox"); font.pixelSize: 14 }
        }
        Rectangle { width: parent.width; height: 36; radius: 4; color: Qt.lighter("#2d9cdb", 1.6)
            Text { anchors.fill: parent; anchors.leftMargin: 12; verticalAlignment: Text.AlignVCenter; text: qsTr("Reports"); font.pixelSize: 14; font.italic: true }
        }
        Rectangle { width: parent.width; height: 36; radius: 4; color: "white"; opacity: 0.5
            Text { anchors.fill: parent; anchors.leftMargin: 12; verticalAlignment: Text.AlignVCenter; text: qsTr("Archive (disabled)"); font.pixelSize: 14 }
        }
    }

    Text {
        id: note
        anchors.left: list.right
        anchors.leftMargin: 24
        anchors.right: parent.right
        anchors.rightMargin: 20
        anchors.top: list.top
        wrapMode: Text.WordWrap
        horizontalAlignment: Text.AlignRight
        text: qsTr("Long text wraps inside its anchored width, and the right alignment comes from horizontalAlignment.")
        color: "#505050"
        font.pixelSize: 13
    }

    Rectangle {
        id: badge
        width: 120
        height: 28
        radius: 14
        z: 5
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 16
        color: "#26282a"
        Text {
            anchors.centerIn: parent
            text: qsTr("z: 5")
            color: "white"
            font.pixelSize: 12
        }
    }
}
