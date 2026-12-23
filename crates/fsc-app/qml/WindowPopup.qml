// The popup as a normal window: Hyprland's window rules (matched by the
// class dev.fsc.FishsticksAndCustard) float, place and decorate it. Also
// the root in headless mode, where it's never shown.
//
// On macOS and Windows it places itself where [ui] anchor and the margins
// say (the tray's Position menu). On macOS it floats like a launcher: on
// every Space and over full-screen apps. On Windows it stays on top, with
// no taskbar button (the tray icon is its button), and on Windows 11 the
// acrylic style has the system's blur behind it.
import QtQuick
import QtQuick.Window
import dev.fsc.app

Window {
    id: win

    title: "Fishsticks & Custard"
    flags: win.windows ? (Qt.Tool | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint) : (Qt.Window | Qt.FramelessWindowHint)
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
    readonly property bool windows: Qt.platform.os === "windows"
    // It sits where [ui] anchor says, rather than where the desktop puts it.
    readonly property bool placesItself: win.mac || win.windows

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
        if (Backend.awaitingFrame && win.visible) Backend.onScreen()
        if (win.restyleDue && win.visible) {
            win.restyleDue = false
            Backend.floatWindow(win, false)
        }
    }
    onHeightChanged: {
        // Pinned to the bottom, it grows upward; and it stays on screen.
        if (win.placesItself && win.visible) Backend.placeWindow(win, false)
        win.restyleSoon()
    }
    onActiveChanged: win.restyleSoon()

    // Windows 11: the system's blur behind acrylic, light or dark with the
    // theme, set again as those change. A hidden popup gets it as it opens.
    function reblur() {
        if (win.windows && win.visible) Backend.floatWindow(win, false)
    }

    // Closing it (e.g. Hyprland's killactive) hides it; the assistant keeps
    // running in the tray.
    onClosing: (close) => {
        close.accepted = false
        Backend.close()
    }

    Connections {
        target: Backend
        function onShowPopup(focus) {
            // Placed as it opens: once up, only a new Position moves it.
            if (win.placesItself && !win.visible) Backend.placeWindow(win, true)
            if (win.mac) {
                Backend.floatWindow(win, focus)
                win.restyleSoon()
            }
            if (win.windows) Backend.floatWindow(win, false)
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
            if (win.placesItself && win.visible) Backend.placeWindow(win, true)
        }
        function onBgChanged() { win.restyleSoon(); win.reblur() }
        function onStyleChanged() { win.restyleSoon(); win.reblur() }
    }

    Shot { target: popup }
}
