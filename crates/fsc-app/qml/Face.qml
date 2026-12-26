// What a button or the text field is drawn on, in the style chosen (Look).
// Original: FSC's hairline pill. The others: a small raised shape, pressed
// in while held (neubrutalism: sits down into its shadow), and the text
// field pressed in (in acrylic, a raised sheet: Look.wellsRaised). `shift` is how far the face moved, for its label.
import QtQuick
import dev.fsc.app

Item {
    id: face

    property bool hovered: false
    property bool down: false
    // ALLOW: the accent's.
    property bool primary: false
    // The text field: pressed in, ringed while it has the keyboard.
    property bool field: false
    property bool focused: false
    // A button the Tab key went to.
    property bool ringed: false
    // In the settings window: the shapes and sizes of HyprCustard's window,
    // whose controls stand on a card, not the popup's small ones.
    property bool app: false
    // It can't be used: it lies flat.
    property bool faded: false

    readonly property real shift: raised.visible ? raised.shift : 0
    // The label's colour on it.
    readonly property color text: {
        if (face.primary && Look.original) return Backend.accentText
        if (face.primary && Look.brutal) return Look.ink
        if (face.primary) return Backend.accent
        if (face.app) return Backend.fg
        return Look.wash(Backend.fg, face.hovered ? 0.95 : 0.72)
    }

    function fg(a) { return Qt.rgba(Backend.fg.r, Backend.fg.g, Backend.fg.b, a) }

    Rectangle {
        visible: Look.original
        anchors.fill: parent
        radius: height / 2
        color: face.primary
               ? Qt.rgba(Backend.accent.r, Backend.accent.g, Backend.accent.b, face.hovered ? 0.85 : 1.0)
               : face.field ? face.fg(0.04)
               : (face.hovered ? face.fg(0.04) : "transparent")
        border.width: face.ringed ? 2 : 1
        border.color: face.ringed ? face.fg(0.95) : face.primary ? Backend.accent
                      : (face.hovered || face.focused) ? face.fg(0.55) : face.fg(0.22)
    }

    Raised {
        id: raised
        visible: !Look.original
        anchors.fill: parent
        sunk: (face.field && (face.app || !Look.wellsRaised)) || (!Look.brutal && face.down)
        shadowed: !raised.sunk && !face.faded
        pressed: face.down
        hovered: face.hovered && !face.field
        ring: face.ringed || (face.field && face.focused)
        radius: Look.brutal ? 0 : face.field || face.app ? Look.radiusSmall : height / 2
        depth: face.field ? (sunk ? Look.depthInset : Look.depthSmall)
               : face.app ? (Look.brutal ? Look.depth : face.hovered && !face.down ? Look.depthSmall + 1 : Look.depthSmall)
               : Look.brutal ? Look.depthSmall
               : face.down ? 1 : (face.hovered ? 3 : 2)
        outline: face.field || face.app ? Look.inkWidth : 2
        fill: face.primary && Look.brutal ? Look.pop(Backend.accent)
              : sunk ? Look.well : Look.face
    }
}
