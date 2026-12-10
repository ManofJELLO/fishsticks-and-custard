pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import dev.fsc.app

// The text field's caret drawn in the popup's style (Look.caret), as
// HyprCustard's Caret.qml draws it:
//  - acrylic (and the Mac's original look, like the system's launcher): a
//    bright line in a soft glow, cool blue at the top shading to warm amber
//    at the bottom;
//  - red (Linux's original look): the same, a red line in a red glow, FSC's
//    red (style.rs NOTHING_RED) whatever the accent;
//  - neubrutalism: a thick accent block with a hard ink shadow;
//  - neumorphic: a softly lit accent line.
// The field places it and sets its height; it only blinks, and never
// shifts the text or anything else.
Item {
    id: caret

    // The field it is the caret of: a TextInput, or a control built on one.
    readonly property TextInput field: caret.parent as TextInput
    readonly property bool shown: caret.field !== null && caret.field.activeFocus
                                  && !caret.field.readOnly
                                  && caret.field.selectionStart === caret.field.selectionEnd
    readonly property bool acrylic: Look.caret === "acrylic"
    readonly property bool red: Look.caret === "red"
    // Drawn in a blurred glow.
    readonly property bool glows: caret.acrylic || caret.red
    readonly property color nothingRed: "#d71921"
    readonly property bool brutal: Look.caret === "brutal"

    width: caret.brutal ? 3 : 2
    visible: caret.shown

    // Blinking, at the desktop's rate, fading rather than snapping. A
    // moving caret stays lit, as Qt's own does.
    property bool lit: true
    opacity: caret.lit ? 1 : 0
    Behavior on opacity {
        NumberAnimation { duration: 140; easing.type: Easing.InOutQuad }
    }
    Timer {
        id: blink
        interval: Application.styleHints.cursorFlashTime / 2
        running: caret.shown && interval > 0
        repeat: true
        onTriggered: caret.lit = !caret.lit
        onRunningChanged: caret.lit = true
    }
    Connections {
        target: caret.field
        function onCursorPositionChanged() {
            caret.lit = true
            if (blink.running)
                blink.restart()
        }
    }

    // Acrylic's spectrum: cool blue at the top, a hint of teal, warm amber at
    // the bottom. It holds still; only the blink changes it.
    component Spectrum: Gradient {
        GradientStop { position: 0; color: Qt.rgba(0.36, 0.70, 1.0, 1) }
        GradientStop { position: 0.5; color: Qt.rgba(0.55, 0.86, 0.76, 1) }
        GradientStop { position: 1; color: Qt.rgba(1.0, 0.70, 0.30, 1) }
    }

    // Red's: brighter at the top, FSC's red (nothingRed) below. Written out:
    // an inline component can't see `caret`.
    component Ember: Gradient {
        GradientStop { position: 0; color: "#ff4d55" }
        GradientStop { position: 1; color: "#d71921" }
    }

    // The glow: the spectrum (or red) drawn as a line a little wider and
    // longer than the caret, out of sight, then blurred around it.
    Item {
        id: spectrumLine
        readonly property int spread: 24
        x: -spectrumLine.spread
        y: -spectrumLine.spread
        width: caret.width + 2 * spectrumLine.spread
        height: caret.height + 2 * spectrumLine.spread
        visible: false
        // Always on in acrylic: switched off as the caret hid, the blur
        // below did not pick the layer up again (HyprCustard found this).
        layer.enabled: caret.glows
        Rectangle {
            anchors.centerIn: parent
            width: 6
            height: caret.height + 6
            radius: 3
            gradient: caret.red ? ember : spectrum
            Spectrum { id: spectrum }
            Ember { id: ember }
        }
    }
    MultiEffect {
        visible: caret.glows
        source: spectrumLine
        anchors.fill: spectrumLine
        autoPaddingEnabled: false
        blurEnabled: true
        blurMax: 20
        blur: 1
    }

    // Neumorphic's glow, the accent's, a little wider than the caret.
    Rectangle {
        visible: !caret.brutal && !caret.glows
        width: 6
        height: caret.height + 3
        x: (caret.width - width) / 2
        y: -1.5
        radius: width / 2
        opacity: 0.18
        color: Backend.accent
    }

    // Neubrutalism's hard shadow, down and to the right.
    Rectangle {
        visible: caret.brutal
        x: 2
        y: 2
        width: caret.width
        height: caret.height
        color: Look.ink
    }

    // The caret itself.
    Rectangle {
        anchors.fill: parent
        radius: caret.brutal ? 0 : 1
        // In acrylic a plain bright line: white on dark, the text's colour on
        // light. Red's is a lighter red than its glow, so it reads as the core.
        color: caret.acrylic ? (Look.dark ? "white" : Look.fg)
               : caret.red ? Qt.lighter(caret.nothingRed, 1.25) : Backend.accent
        gradient: caret.glows || caret.brutal ? null : coreLit
        Gradient {
            id: coreLit
            GradientStop { position: 0; color: Qt.lighter(Backend.accent, 1.35) }
            GradientStop { position: 1; color: Backend.accent }
        }
    }
}
