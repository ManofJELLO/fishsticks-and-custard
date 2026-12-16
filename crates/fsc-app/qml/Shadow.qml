// The soft shadow the layer popup's panel casts on what's behind it. A
// window's comes from the compositor; layers get none. Only the shadow, and
// only outside the panel, which may be see-through and is drawn elsewhere
// (draw/panel.rs). Neubrutalism's hard shadow is the panel's own.
//
// HyprCustard's shader, so there is none under the software renderer.
import QtQuick
import dev.fsc.app

Item {
    id: shadow

    readonly property int _room: Backend.shadowRoom
    // The original style's panel is drawn half a pixel in, on its hairline.
    readonly property real _in: Look.original ? 0.5 : 0

    ShaderEffect {
        visible: !Look.brutal && shadow._room > 0 && GraphicsInfo.api !== GraphicsInfo.Software
        x: -shadow._room
        y: -shadow._room
        width: shadow.width + shadow._room * 2
        height: shadow.height + shadow._room * 2

        readonly property size size: Qt.size(width, height)
        readonly property rect shape: Qt.rect(shadow._room + shadow._in, shadow._room + shadow._in,
                                              shadow.width - 2 * shadow._in, shadow.height - 2 * shadow._in)
        readonly property real radius: Backend.panelRadius
        readonly property real offset: Look.floatOffset
        readonly property real blur: Look.floatBlur
        readonly property real sunk: 0
        readonly property color fill: "transparent"
        readonly property color dark: Look.floatShadow
        readonly property color light: "transparent"
        readonly property color ground: Look.bg
        readonly property real convex: 0
        readonly property real framed: 0
        readonly property real glass: Look.acrylic ? 1 : 0
        readonly property real outside: 1

        fragmentShader: "qrc:/qt/qml/dev/fsc/app/shaders/neu.frag.qsb"
    }
}
