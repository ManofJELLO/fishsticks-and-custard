// The marker (MarkerPill) as a layer-shell surface (Wayland): low in the
// middle of the screen in use, over every window. It never takes the
// keyboard, so what's dictated goes to the app that had it, and clicks go
// through it.
import QtQuick
import QtQuick.Window
import org.kde.layershell 1.0 as LayerShell
import dev.fsc.app

Window {
    id: win

    title: "Fishsticks & Custard: marker"
    color: "transparent"
    flags: Qt.FramelessWindowHint | Qt.WindowDoesNotAcceptFocus | Qt.WindowTransparentForInput
    visible: Backend.marker !== ""
    // Room for neubrutalism's hard shadow.
    width: pill.implicitWidth + 6
    height: pill.implicitHeight + 6

    LayerShell.Window.scope: "fsc-marker"
    LayerShell.Window.layer: LayerShell.Window.LayerOverlay
    LayerShell.Window.keyboardInteractivity: LayerShell.Window.KeyboardInteractivityNone
    LayerShell.Window.anchors: LayerShell.Window.AnchorBottom
    LayerShell.Window.exclusionZone: -1
    LayerShell.Window.wantsToBeOnActiveScreen: true
    LayerShell.Window.activateOnShow: false

    Component.onCompleted: Backend.markerMargins(LayerShell.Window)

    MarkerPill {
        id: pill
        x: 0
        y: 0
    }
}
