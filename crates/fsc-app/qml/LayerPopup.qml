// The popup as a layer-shell surface (Wayland): an overlay at an edge or a
// corner of the screen, translucent, above every window. It only takes the
// keyboard when you click in it or it's opened to type.
import QtQuick
import QtQuick.Window
import org.kde.layershell 1.0 as LayerShell
import dev.fsc.app

Window {
    id: win

    title: "Fishsticks & Custard"
    color: "transparent"
    visible: false
    // The panel, and room round it for its shadow. The margins are less by
    // the same room (Backend.layerMargins), so the panel is where they say.
    width: Backend.popupWidth + 2 * Backend.shadowRoom
    height: popup.implicitHeight + 2 * Backend.shadowRoom

    LayerShell.Window.scope: "fsc"
    LayerShell.Window.layer: LayerShell.Window.LayerOverlay
    // On demand, not exclusive: other windows stay usable while it's up.
    LayerShell.Window.keyboardInteractivity: LayerShell.Window.KeyboardInteractivityOnDemand
    LayerShell.Window.anchors: Backend.anchors
    // `fsc show` mustn't take the keyboard; `fsc toggle`/`type` ask for it.
    LayerShell.Window.activateOnShow: false

    // For the log's timings: the first frame on screen after it was asked up.
    onFrameSwapped: if (Backend.awaitingFrame && win.visible) Backend.onScreen()

    Component.onCompleted: {
        Backend.layerMargins(LayerShell.Window)
        win.pickScreen()
    }

    // On the monitor named in the config, else wherever the compositor puts
    // it (the focused one). Again each time it opens: a monitor can be
    // plugged in, or unplugged, while fscd runs.
    property bool missing: false
    function pickScreen() {
        let found = null
        for (const s of Qt.application.screens) {
            if (s.name === Backend.monitor) found = s
        }
        const lost = Backend.monitor !== "" && !found
        if (lost && !win.missing) {
            console.warn("fsc: monitor " + Backend.monitor + " not found; using the focused one")
        }
        win.missing = lost
        if (found) {
            LayerShell.Window.wantsToBeOnActiveScreen = false
            win.screen = found
        } else {
            LayerShell.Window.wantsToBeOnActiveScreen = true
        }
    }

    // Clicks on the shadow go to what's behind it, and nothing is blurred
    // there. Again at every change of size, for the frame that shows it.
    function fit() {
        if (win.visible) Backend.fitLayer(win, win.width, win.height)
    }
    onWidthChanged: win.fit()
    onHeightChanged: win.fit()
    onVisibleChanged: if (!win.visible) Backend.layerHidden()

    Shadow {
        anchors.fill: popup
    }

    Popup {
        id: popup
        anchors.fill: parent
        anchors.margins: Backend.shadowRoom
        focus: true
    }

    onClosing: (close) => {
        close.accepted = false
        Backend.close()
    }

    Connections {
        target: Backend
        function onShowPopup(focus) {
            if (!win.visible && Backend.monitor !== "") win.pickScreen()
            win.visible = true
            win.fit()
            if (focus) {
                win.requestActivate()
                popup.focusEntry()
            }
        }
        function onHidePopup() { win.visible = false }
        // Another style may be see-through where this one wasn't, or square.
        function onStyleChanged() { Qt.callLater(win.fit) }
        // A new Position: the anchors follow Backend.anchors; the margins
        // go on the edges it's pinned to now.
        function onPlacementChanged() { Backend.layerMargins(win.LayerShell.Window) }
    }

    Shot { target: popup }
}
