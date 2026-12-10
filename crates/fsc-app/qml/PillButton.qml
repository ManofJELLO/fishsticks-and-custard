// A permission card's answer: a pill outline, or filled with the accent
// for the main one (ALLOW); in another style, its raised shape (Face).
// Never takes focus from the text field.
import QtQuick
import QtQuick.Controls.Basic
import dev.fsc.app

Button {
    id: button

    property bool primary: false

    focusPolicy: Qt.NoFocus
    leftPadding: 16
    rightPadding: 16
    topPadding: 2
    bottomPadding: 2
    implicitHeight: Math.max(24, contentItem.implicitHeight + topPadding + bottomPadding)

    function fg(a) { return Qt.rgba(Backend.fg.r, Backend.fg.g, Backend.fg.b, a) }

    contentItem: Text {
        transform: Translate { x: face.shift; y: face.shift }
        text: button.text
        font.family: Backend.fontFamily
        font.pixelSize: 11
        font.letterSpacing: 2
        font.bold: Look.brutal
        color: Look.original ? (button.primary ? Backend.accentText : button.fg(0.95)) : face.text
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }

    background: Face {
        id: face
        hovered: button.hovered
        down: button.down
        primary: button.primary
    }
}
