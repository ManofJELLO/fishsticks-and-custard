// What the marker shows: a small pill saying what FSC is doing in the app
// in use (dictating, typing, reading aloud), drawn in the popup's style and
// colours. A dot pulses while the mic is recording. Nothing in it can be
// clicked, and it never takes the keyboard.
import QtQuick
import dev.fsc.app

Item {
    id: pill

    implicitWidth: row.implicitWidth + 36
    implicitHeight: 32

    // Solid enough to read over whatever is behind it.
    Rectangle {
        anchors.fill: parent
        radius: Look.brutal ? 0 : height / 2
        color: Qt.rgba(Backend.bg.r, Backend.bg.g, Backend.bg.b, 0.94)
    }

    Face {
        anchors.fill: parent
    }

    Row {
        id: row
        anchors.centerIn: parent
        spacing: 8

        Rectangle {
            visible: Backend.markerLive
            width: 8
            height: 8
            radius: 4
            anchors.verticalCenter: parent.verticalCenter
            color: Backend.error
            SequentialAnimation on opacity {
                running: Backend.markerLive && pill.visible
                loops: Animation.Infinite
                NumberAnimation { to: 0.35; duration: 700; easing.type: Easing.InOutSine }
                NumberAnimation { to: 1.0; duration: 700; easing.type: Easing.InOutSine }
            }
        }

        Text {
            text: Backend.marker
            textFormat: Text.PlainText
            anchors.verticalCenter: parent.verticalCenter
            font.family: Backend.fontFamily
            font.pixelSize: 11
            font.letterSpacing: 2
            font.bold: Look.brutal
            color: Look.wash(Backend.fg, 0.9)
        }
    }
}
