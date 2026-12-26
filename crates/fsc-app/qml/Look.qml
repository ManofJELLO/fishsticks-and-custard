pragma Singleton

import QtQuick
import dev.fsc.app

// How the popup's shapes are drawn (`[ui] style`): FSC's own hairline pills
// (original), or one of HyprCustard's three styles, worked out from the
// popup's colours as HyprCustard works them out from its own (its
// crates/custard-gui/qml/Theme.qml). The numbers are HyprCustard's
// style/spec.toml, written into the block below and draw/spec.rs by its
// `make style-spec FSC=<this repo>`; they are committed here, so building
// and running need nothing of HyprCustard's.
QtObject {
    id: look

    readonly property string style: Backend.style
    readonly property bool original: style !== "neumorphic" && style !== "neubrutalism" && style !== "acrylic"
    readonly property bool neu: style === "neumorphic"
    readonly property bool brutal: style === "neubrutalism"
    readonly property bool acrylic: style === "acrylic"
    // Acrylic is frosted sheets floating over the blur: the visualiser and
    // the text field are sheets raised off the panel there, not wells.
    readonly property bool wellsRaised: acrylic
    readonly property bool mac: Qt.platform.os === "osx" || Qt.platform.os === "macos"
    // The text field's caret (`[ui] caret`, Caret.qml): "acrylic", "red"
    // (Linux's original look: acrylic's glow in FSC's red), "brutal", "neu",
    // or "plain" (a thin accent line). The Mac's original look takes
    // acrylic's: its glowing line is the system launcher's.
    readonly property string caret: !Backend.styledCaret ? "plain"
                                    : acrylic || (original && mac) ? "acrylic"
                                    : original ? "red"
                                    : brutal ? "brutal" : neu ? "neu" : "plain"

    readonly property color bg: Backend.bg
    readonly property color fg: Backend.fg
    readonly property bool dark: _luma(bg) < 0.5

    // BEGIN style-spec: written from style/spec.toml by `make style-spec`. Do not edit
    // here: change the spec, which the window, the bar and Qt share.
    readonly property real specAcrylicCardCoat: dark ? 0.4 : 0.2
    readonly property int specAcrylicChosenRaised: 1
    readonly property real specAcrylicDropAlpha: dark ? 0.55 : 0.22
    readonly property real specAcrylicDropBlur: 1.6
    readonly property real specAcrylicDropOffset: 0.8
    readonly property real specAcrylicFaceShade: dark ? 0.07 : 0.5
    readonly property real specAcrylicInnerAlpha: dark ? 0.6 : 0.2
    readonly property real specAcrylicRimAlpha: dark ? 0.11 : 0.6
    readonly property real specAcrylicWellExtra: 0.05
    readonly property real specAcrylicWellShade: dark ? -0.45 : -0.12
    readonly property real specBrutalFaceShade: dark ? 0.2 : 0.75
    readonly property real specBrutalInkShade: -1.0
    readonly property int specBrutalInkWidth: 3
    readonly property int specBrutalLift: 2
    readonly property real specBrutalPopFillLuminance: 0.42
    readonly property real specBrutalPopSaturation: 0.8
    readonly property real specBrutalPopTextLuminance: dark ? 0.36 : 0.1
    readonly property int specBrutalRadius: 0
    readonly property int specBrutalShadow: 5
    readonly property int specBrutalShadowLarge: 8
    readonly property int specBrutalShadowSmall: 3
    readonly property int specDepthInset: 4
    readonly property int specDepthNormal: 4
    readonly property int specDepthSmall: 3
    readonly property real specNeuConvex: dark ? 0.05 : 0.035
    readonly property real specNeuFloatAlpha: dark ? 0.8 : 0.35
    readonly property real specNeuFloatBlur: 2.5
    readonly property real specNeuFloatOffset: 1.0
    readonly property real specNeuInnerDarkAlpha: dark ? 0.9 : 0.6
    readonly property real specNeuInnerDarkShade: dark ? -0.75 : -0.32
    readonly property real specNeuInnerLightAlpha: dark ? 0.55 : 0.8
    readonly property real specNeuInnerLightShade: dark ? 0.2 : 1.0
    readonly property real specNeuPopupShade: 0.07
    readonly property real specNeuRaisedBlur: 0.9
    readonly property real specNeuShadowDarkAlpha: dark ? 1.0 : 1.0
    readonly property real specNeuShadowDarkShade: dark ? -0.75 : -0.28
    readonly property real specNeuShadowLightAlpha: dark ? 0.85 : 0.95
    readonly property real specNeuShadowLightShade: dark ? 0.22 : 1.0
    readonly property real specNeuSunkBlur: 1.1
    readonly property real specNeuSunkOffset: 0.6
    readonly property real specNeuWellShade: dark ? -0.16 : -0.05
    // END style-spec

    // --- colours ---------------------------------------------------------

    // Acrylic: how opaque the panel's own tint is (`[ui] opacity`, 0.3 to
    // 0.95), and a sheet in all: its coat over that tint, so it stands
    // apart. `_coat` is the alpha that takes a coat over the tint to `a`.
    readonly property real _tint: Math.max(0.2, Math.min(0.95, Backend.frost))
    readonly property real frost: _tint + (1 - _tint) * specAcrylicCardCoat
    function _coat(a) {
        return Math.max(0, (a - _tint) / (1 - _tint))
    }

    // A raised shape's face.
    readonly property color face: brutal ? _shade(bg, specBrutalFaceShade)
                                         : (acrylic ? wash(_shade(bg, specAcrylicFaceShade), _coat(frost)) : bg)
    // The floor of a pressed-in shape.
    readonly property color well: acrylic ? wash(_shade(bg, specAcrylicWellShade),
                                                 _coat(Math.min(0.95, frost + specAcrylicWellExtra)))
                                          : _shade(bg, specNeuWellShade)
    // Neumorphic's shadows, worked out from the background.
    readonly property color shadowDark: wash(_shade(bg, specNeuShadowDarkShade), specNeuShadowDarkAlpha)
    readonly property color shadowLight: wash(_shade(bg, specNeuShadowLightShade), specNeuShadowLightAlpha)
    readonly property color innerDark: wash(_shade(bg, specNeuInnerDarkShade), specNeuInnerDarkAlpha)
    readonly property color innerLight: wash(_shade(bg, specNeuInnerLightShade), specNeuInnerLightAlpha)
    readonly property real convex: specNeuConvex
    // Acrylic's: one shadow straight down, a lit rim, and the shade inside
    // a pressed-in sheet.
    readonly property color dropShadow: Qt.rgba(0, 0, 0, specAcrylicDropAlpha)
    readonly property color rim: Qt.rgba(1, 1, 1, specAcrylicRimAlpha)
    readonly property color innerShadow: Qt.rgba(0, 0, 0, specAcrylicInnerAlpha)
    // The layer popup's own shadow (Shadow.qml), as HyprCustard's bar casts
    // its menus' (its bar/Neu.qml, `floating`): one plain dark shadow, not a
    // dark and a light one, as it falls on whatever is behind. The original
    // style takes it too.
    readonly property color floatShadow: acrylic ? dropShadow : Qt.rgba(0, 0, 0, specNeuFloatAlpha)
    readonly property real floatOffset: specDepthNormal * (acrylic ? specAcrylicDropOffset : specNeuFloatOffset)
    readonly property real floatBlur: specDepthNormal * (acrylic ? specAcrylicDropBlur : specNeuFloatBlur)
    // Neubrutalism's outline and hard shadow: black on any background.
    readonly property color ink: _shade(bg, specBrutalInkShade)
    readonly property int inkWidth: specBrutalInkWidth

    // Neubrutalism's accent at full strength: as a fill under black text
    // (pop), or as text on the background (popText). Others: as it is.
    function pop(c) {
        return brutal ? _pop(c, specBrutalPopFillLuminance) : c
    }
    function popText(c) {
        return brutal ? _pop(c, specBrutalPopTextLuminance) : c
    }

    // --- metrics ---------------------------------------------------------

    readonly property int depth: brutal ? specBrutalShadow : specDepthNormal
    readonly property int depthSmall: brutal ? specBrutalShadowSmall : specDepthSmall
    readonly property int depthInset: specDepthInset
    readonly property int lift: brutal ? specBrutalLift : 0
    readonly property real raisedBlur: acrylic ? specAcrylicDropBlur : specNeuRaisedBlur
    readonly property int radius: brutal ? specBrutalRadius : 12
    readonly property int radiusSmall: brutal ? specBrutalRadius : 8

    // --- the settings window ---------------------------------------------
    //
    // In one of HyprCustard's styles it's laid out and drawn as HyprCustard's
    // own window is. packaging/release/check.py says when a part of that
    // changes.

    // Its accent, as text or a mark: neubrutalism's is at full strength.
    readonly property color accent: popText(Backend.accent)
    // The chosen one among several (the page on show) is raised in acrylic,
    // a sheet lifted above the others, and pressed in otherwise.
    readonly property bool raiseChosen: acrylic && specAcrylicChosenRaised === 1
    // An open list's face: solid, as nothing blurs what's under it.
    readonly property color popupFill: brutal ? face : dark ? _shade(bg, specNeuPopupShade) : bg
    // The line pointed at in it: the accent, on a wash of it, where that can
    // be read (a scheme's usually can; FSC's red on near black can't).
    readonly property color popupLit: {
        const on = luminance(_mix(accent, popupFill, 0.16)), a = luminance(accent)
        return (Math.max(on, a) + 0.05) / (Math.min(on, a) + 0.05) >= 4.5 ? accent : fg
    }
    // How far a raised shape's shadow reaches past its edge.
    function shadowReach(d) {
        return brutal ? d : d + Math.ceil(d * raisedBlur * 2)
    }
    readonly property int pad: 16
    readonly property int gap: 10
    readonly property int rowHeight: original ? 30 : 34
    // Around a page, so its card's shadow fades out before the well's edge.
    readonly property int pageMargin: Math.max(pad, shadowReach(depth) + 2)

    // --- helpers ---------------------------------------------------------

    function _luma(c) {
        return 0.299 * c.r + 0.587 * c.g + 0.114 * c.b
    }
    function _mix(a, b, amount) {
        return Qt.rgba(a.r * amount + b.r * (1 - amount),
                       a.g * amount + b.g * (1 - amount),
                       a.b * amount + b.b * (1 - amount),
                       1)
    }
    function _shade(c, amount) {
        return amount >= 0 ? _mix(Qt.rgba(1, 1, 1, 1), c, amount)
                           : _mix(Qt.rgba(0, 0, 0, 1), c, -amount)
    }
    function _lin(v) {
        return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4)
    }
    function luminance(c) {
        return 0.2126 * _lin(c.r) + 0.7152 * _lin(c.g) + 0.0722 * _lin(c.b)
    }
    function _pop(c, target) {
        let k = Qt.color(c)
        let h = Math.max(0, k.hslHue)
        let sat = k.hslSaturation < 0.08 ? k.hslSaturation : Math.max(k.hslSaturation, specBrutalPopSaturation)
        let lo = 0, hi = 1
        for (let i = 0; i < 18; i++) {
            let mid = (lo + hi) / 2
            if (luminance(Qt.hsla(h, sat, mid, 1)) < target)
                lo = mid
            else
                hi = mid
        }
        return Qt.hsla(h, sat, (lo + hi) / 2, 1)
    }
    function opaque(c) {
        return Qt.rgba(c.r, c.g, c.b, 1)
    }
    function wash(c, amount) {
        return Qt.rgba(c.r, c.g, c.b, amount === undefined ? 0.18 : amount)
    }
}
