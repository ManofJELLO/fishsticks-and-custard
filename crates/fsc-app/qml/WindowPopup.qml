// The popup as a normal window: Hyprland's window rules (matched by the
// class dev.fsc.FishsticksAndCustard) float, place and decorate it. Also
// the root in headless mode, where it's never shown.
//
// On macOS it places itself where [ui] anchor and the margins say (the
// tray's Position menu), and floats like a launcher: on every Space and over
// full-screen apps.
import QtQuick
import QtQuick.Window
import dev.fsc.app

Window {
    id: win

    title: "Fishsticks & Custard"
    flags: Qt.Window | Qt.FramelessWindowHint
    color: "transparent"
    visible: false
    width: Backend.popupWidth
    height: popup.implicitHeight
    // A fixed size, as GTK's non-resizable window had: Hyprland floats a
    // window whose minimum and maximum sizes match, with no rule needed.
    // It still grows and shrinks with the conversation.
    minimumWidth: Backend.popupWidth
    maximumWidth: Backend.popupWidth
    minimumHeight: popup.implicitHeight
    maximumHeight: popup.implicitHeight

    readonly property bool mac: Qt.platform.os === "osx" || Qt.platform.os === "macos"

    Popup {
        id: popup
        anchors.fill: parent
        focus: true
    }

    // macOS: the window's shadow is cut from what's drawn, and the glass is
    // light or dark with the theme, so both are redone as those change: after
    // the next frame is on screen, as a shadow cut before that keeps the
    // window's square outline (macOS draws it crisply while it has focus).
    property bool restyleDue: false
    function restyleSoon() {
        if (win.mac) {
            win.restyleDue = true
            win.update()
        }
    }
    onFrameSwapped: {
        if (win.restyleDue && win.visible) {
            win.restyleDue = false
            Backend.floatWindow(win, false)
        }
    }
    onHeightChanged: {
        // Pinned to the bottom, it grows upward; and it stays on screen.
        if (win.mac && win.visible) Backend.placeWindow(win, false)
        win.restyleSoon()
    }
    onActiveChanged: win.restyleSoon()

    // Closing it (e.g. Hyprland's killactive) hides it; the assistant keeps
    // running in the tray.
    onClosing: (close) => {
        close.accepted = false
        Backend.close()
    }

    Connections {
        target: Backend
        function onShowPopup(focus) {
            if (win.mac) {
                // Placed as it opens: once up, only a new Position moves it.
                if (!win.visible) Backend.placeWindow(win, true)
                Backend.floatWindow(win, focus)
                win.restyleSoon()
            }
            win.visible = true
            win.raise()
            if (focus) {
                win.requestActivate()
                popup.focusEntry()
            }
        }
        function onHidePopup() { win.visible = false }
        // You picked a Position: move there now.
        function onPlacementChanged() {
            if (win.mac && win.visible) Backend.placeWindow(win, true)
        }
        function onBgChanged() { win.restyleSoon() }
        function onStyleChanged() { win.restyleSoon() }
    }

    Shot { target: popup }
}
