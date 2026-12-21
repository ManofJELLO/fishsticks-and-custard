// The marker (MarkerPill) as a window that never takes focus (macOS and
// Windows): low in the middle of the main screen, over every window, so
// what's dictated goes to the app that had the keyboard. Clicks go through.
import QtQuick
import QtQuick.Window
import dev.fsc.app

Window {
    id: win

    title: "Fishsticks & Custard: marker"
    color: "transparent"
    flags: Qt.ToolTip | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint | Qt.WindowDoesNotAcceptFocus
           | Qt.WindowTransparentForInput
    visible: Backend.marker !== ""
    width: pill.implicitWidth + 6
    height: pill.implicitHeight + 6

    readonly property bool mac: Qt.platform.os === "osx" || Qt.platform.os === "macos"
    // Above the Dock on a Mac, the taskbar on Windows.
    x: win.screen ? win.screen.virtualX + Math.round((win.screen.width - win.width) / 2) : 0
    y: win.screen ? win.screen.virtualY + win.screen.height - win.height - (win.mac ? 120 : 72) : 0

    MarkerPill {
        id: pill
        x: 0
        y: 0
    }
}
