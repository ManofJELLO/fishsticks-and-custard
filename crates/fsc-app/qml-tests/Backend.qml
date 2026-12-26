pragma Singleton

import QtQuick

// A stand-in for the Rust `Backend` (src/qt/bridge.rs): its properties and
// signals, and a record of what QML asked it to do.
QtObject {
    property string meta: ""
    property string lang: "en"
    property bool shown: true
    property bool historyShown: true
    property bool pastEnabled: true
    property bool attached: false
    property string liveText: ""
    property bool busy: false
    property string marker: ""
    property bool markerLive: false
    property bool canSpeak: true
    property color fg: "#f5f5f5"
    property color bg: "#080808"
    property color accent: "#3584e4"
    property color accentText: "white"
    property color error: "#d71921"
    property string fontFamily: "monospace"
    property string style: "original"
    property real frost: 0.6
    property int panelShadow: 0
    property int shadowRoom: 0
    property int panelRadius: 26
    property bool styledCaret: false
    property string surface: "window"
    property int popupWidth: 680
    property int maxHeight: 300
    property int anchors: 1
    property bool placed: true
    property string monitor: ""
    property int vizHeight: 88
    property int statusHeight: 20
    property int statusWidth: 160
    property bool awaitingFrame: false
    property string shot: ""
    property real scale: 1
    property bool moving: false
    property string trayIcon: ""
    property bool trayMask: false
    property string trayTip: ""
    property string trayMenu: ""
    property string settings: ""

    signal historyInsert(int index, string block)
    signal historyUpdate(int index, string block)
    signal historyRemove(int index, int count)
    signal historyClear()
    signal scrollToEnd(bool force)
    signal clearPick()
    signal showPast(string path)
    signal showPopup(bool focus)
    signal hidePopup()
    signal repaint(string part)
    signal placementChanged()
    signal showSettings()

    // What was asked of it: [name, argument, …].
    property var calls: []
    function record(...call) { calls = calls.concat([call]) }

    function submit(text) { record("submit", text); return true }
    function answer(id, label) { record("answer", id, label) }
    function close() { record("close") }
    function stopAll() { record("stopAll") }
    function newConversation() { record("newConversation") }
    function copyHistory() { record("copyHistory") }
    function tr(key, lang) { return key }
    function pastList() {
        return JSON.stringify([{ path: "a", title: "An old question", started: "2026-12-07 16:30:12", computer: "pc", agent: "Claude" }])
    }
    function pastRead(path) {
        return JSON.stringify({ title: "An old question", started: "2026-12-07 16:30:12", computer: "pc", agent: "Claude",
                                exchanges: [{ question: "An old question", spoken: false, answer: "An old answer." }] })
    }
    function copyText(text) { record("copyText", text) }
    function readAloud(key) { record("readAloud", key) }
    function trayClicked() { record("trayClicked") }
    function watchTray(me) {}
    function trayOpening() { record("trayOpening") }
    function trayActivate(act) { record("trayActivate", act) }
    // What `settingsAct` answers: what's wrong.
    property string problem: ""
    function settingsAct(act, text) { record("settingsAct", act, text); return problem }
    function settingsSeen() { record("settingsSeen") }
    function settingsLook() { record("settingsLook") }
    function settingsRestart() { record("settingsRestart") }
    function settingsClosed() { record("settingsClosed") }
    function comeForward() {}
    function setEntryEmpty(empty) {}
    function frame(dt, vw, vh, sw, sh) {}
    function paintPanel(w, h, a, b, c, d) {}
    function setSystemColors(a, b, c) {}
    function floatWindow(w, activate) {}
    function windowsBlur() { return false }
    function blurWindow(w, on) {}
    function placeWindow(w, opening) {}
    function onScreen() {}
}
