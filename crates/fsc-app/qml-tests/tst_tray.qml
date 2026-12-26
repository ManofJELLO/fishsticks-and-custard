import QtQuick
import QtTest
import Qt.labs.platform as P
import dev.fsc.app

Item {
    TrayIcon { id: tray }

    TestCase {
        name: "TrayIcon"

        function menu(mics) {
            return JSON.stringify([
                { kind: "action", label: "Talk", enabled: true, act: 0 },
                { kind: "choice", label: "Microphone", enabled: true, selected: 0, options: mics.map((m, i) => ({ label: m, enabled: true, act: 10 + i })) },
            ])
        }
        function labels() { return tray.entries[1].options.map(o => o.text) }

        // (On macOS these come when the menu opens: tray-clicks.swift.)
        function test_a_left_click_opens_the_popup() {
            Backend.calls = []
            tray.activated(P.SystemTrayIcon.Context)
            tray.activated(P.SystemTrayIcon.DoubleClick)
            compare(Backend.calls, [])
            tray.activated(P.SystemTrayIcon.Trigger)
            compare(Backend.calls, tray.mac ? [] : [["trayClicked"]])
        }

        function test_an_open_menus_list_is_redone_once_its_closed_and_the_click_is_in() {
            Backend.trayMenu = menu(["Default"])
            compare(labels(), ["Default"])
            const entry = tray.entries[1].options[0]
            tray.menu.aboutToShow()
            Backend.trayMenu = menu(["Default", "USB"])
            compare(labels(), ["Default"])
            tray.menu.aboutToHide()
            // The system says which entry was chosen just after the menu closes.
            compare(tray.entries[1].options[0], entry)
            tryVerify(() => labels().length === 2)
            compare(labels(), ["Default", "USB"])
        }
    }
}
