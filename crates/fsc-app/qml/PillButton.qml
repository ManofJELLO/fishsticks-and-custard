// A permission card's answer: a pill outline, or filled with the accent
// for the main one (ALLOW); in another style, its raised shape (Face).
// Never takes focus from the text field.
import QtQuick
import QtQuick.Controls.Basic
import dev.fsc.app

Button {
    id: button

    property bool primary: false
    // Between the letters.
    property real tracking: 2
    // In the settings window (Face.app).
    property bool app: false
    readonly property bool large: button.app && !Look.original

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
        font.pixelSize: button.large ? 13 : 11
        font.letterSpacing: button.large ? 0 : button.tracking
        font.weight: Look.brutal ? Font.Bold : button.large && button.primary ? Font.DemiBold : Font.Normal
        color: Look.original ? (button.primary ? Backend.accentText : button.fg(0.95)) : face.text
        // Where the button's width is set: smaller, then cut short.
        fontSizeMode: Text.HorizontalFit
        minimumPixelSize: 9
        elide: Text.ElideRight
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }

    background: Face {
        id: face
        hovered: button.hovered
        ringed: button.visualFocus
        down: button.down
        primary: button.primary
        app: button.app
        faded: !button.enabled
    }
}
