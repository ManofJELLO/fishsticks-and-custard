// A shape raised out of the panel, or with `sunk` pressed into it, in the
// style chosen (Look): HyprCustard's Raised.qml, drawn the same way.
//
// - neumorphic: lit at the top left, soft light and dark shadows; pressed
//   in, shaded along the top and left.
// - acrylic: a frosted sheet with one soft shadow straight down and a lit
//   rim; pressed in, a darker sheet shaded along its top.
// - neubrutalism: a flat face, a thick black outline, a hard shadow to the
//   bottom right; pressed in, the outline and no shadow, unless `shadowed`
//   (the visualiser's box: a well that still casts one). A button under the
//   pointer lifts toward the top left and, held, sits down into its shadow;
//   `shift` says how far, for what is on it to follow.
//
// The soft shading is one shader (shaders/neu.frag, HyprCustard's). The
// software renderer can't run it and gets a flat shape.
import QtQuick
import dev.fsc.app

Item {
    id: neu

    property bool sunk: false
    property real radius: Look.radius
    property real depth: neu.sunk ? Look.depthInset : Look.depth
    // Neubrutalism: the hard shadow, which a pressed-in shape has only when
    // asked, as deep as a raised one's.
    property bool shadowed: !neu.sunk
    readonly property real _drop: neu.sunk ? Look.depth : neu.depth
    property color fill: neu.sunk ? Look.well : Look.face
    // Has the keyboard: deeper, or in neubrutalism ringed in `ringColor`.
    property bool ring: false
    property color ringColor: Backend.accent
    // Neubrutalism: the outline's colour, when it isn't the ink, and width.
    property color edge: "transparent"
    property int outline: Look.inkWidth
    // Pressed in: the background is painted around the shape, inside this
    // item's own rectangle. A well that things scroll in is drawn over them
    // with a clear `fill` and this, which hides them in its round corners.
    property bool framed: false
    // Neubrutalism: under the pointer, and held down.
    property bool hovered: false
    property bool pressed: false
    readonly property real shift: !Look.brutal || neu.sunk ? 0
                                  : neu.pressed ? Math.round(neu.depth)
                                  : neu.hovered ? -Look.lift : 0

    readonly property bool _lift: neu.ring && !Look.brutal
    readonly property real _depth: neu.sunk
        ? Math.min(neu.depth + (neu._lift ? 2 : 0), Math.min(neu.width, neu.height) / 4)
        : neu.depth + (neu._lift ? 1.5 : 0)
    readonly property real _strength: neu._lift && !neu.sunk ? 1.5 : 1
    readonly property real _blur: Math.max(1, neu._depth * (neu.sunk ? Look.specNeuSunkBlur : Look.raisedBlur))
    readonly property real _room: neu.sunk ? 0 : Math.ceil(neu._depth + neu._blur * 3)
    readonly property bool _software: GraphicsInfo.api === GraphicsInfo.Software

    ShaderEffect {
        visible: !neu._software && !Look.brutal
        x: -neu._room
        y: -neu._room
        width: neu.width + neu._room * 2
        height: neu.height + neu._room * 2

        readonly property size size: Qt.size(width, height)
        readonly property rect shape: Qt.rect(neu._room, neu._room, neu.width, neu.height)
        readonly property real radius: neu.radius
        readonly property real offset: neu.sunk ? neu._depth * Look.specNeuSunkOffset
                                                : neu._depth * (Look.acrylic ? Look.specAcrylicDropOffset : 1)
        readonly property real blur: neu._blur
        readonly property real sunk: neu.sunk ? 1 : 0
        readonly property color fill: neu.fill
        readonly property color dark: neu._stronger(Look.acrylic
            ? (neu.sunk ? Look.innerShadow : Look.dropShadow)
            : (neu.sunk ? Look.innerDark : Look.shadowDark))
        readonly property color light: neu._stronger(Look.acrylic
            ? Look.rim
            : (neu.sunk ? Look.innerLight : Look.shadowLight))
        readonly property color ground: Look.bg
        readonly property real convex: neu.sunk || Look.acrylic ? 0 : Look.convex
        readonly property real framed: neu.sunk && neu.framed ? 1 : 0
        readonly property real glass: Look.acrylic ? 1 : 0
        // The panel may be see-through: a raised face's shadows stay
        // outside it, so they don't show through.
        readonly property real outside: Look.acrylic ? 1 : 0

        fragmentShader: "qrc:/qt/qml/dev/fsc/app/shaders/neu.frag.qsb"
    }

    // The flat stand-in for the software renderer.
    Rectangle {
        visible: neu._software && !Look.brutal
        anchors.fill: parent
        radius: neu.radius
        color: neu.fill
        border.width: 1
        border.color: neu.ring ? Look.wash(neu.ringColor, 0.7) : Look.wash(Look.fg, 0.08)
    }

    // Neubrutalism: the hard shadow, then the outlined face. A faded shape
    // (a greyed-out button) lies flat: its shadow would show through.
    Rectangle {
        visible: Look.brutal && neu.shadowed && !neu.pressed && neu._drop > 0 && neu.opacity >= 1
        x: Math.round(neu._drop)
        y: Math.round(neu._drop)
        width: neu.width
        height: neu.height
        radius: neu.radius
        color: Look.ink
    }
    Rectangle {
        visible: Look.brutal
        x: neu.shift
        y: neu.shift
        width: neu.width
        height: neu.height
        radius: neu.radius
        color: neu.fill
        border.width: neu.outline
        border.color: neu.edge.a > 0 ? Look.opaque(neu.edge) : Look.ink
    }
    // Its focus ring, outside the outline so the two don't merge.
    Rectangle {
        visible: neu.ring && Look.brutal
        x: neu.shift - (Look.inkWidth + 2)
        y: neu.shift - (Look.inkWidth + 2)
        width: neu.width + 2 * (Look.inkWidth + 2)
        height: neu.height + 2 * (Look.inkWidth + 2)
        radius: neu.radius > 0 ? neu.radius + Look.inkWidth + 2 : 0
        color: "transparent"
        border.width: 2
        border.color: neu.ringColor
    }

    function _stronger(c) {
        return neu._strength === 1 ? c : Qt.rgba(c.r, c.g, c.b, Math.min(1, c.a * neu._strength))
    }
}
