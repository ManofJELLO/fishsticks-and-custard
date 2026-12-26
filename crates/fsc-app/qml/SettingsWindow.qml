// FSC's own settings window: the pages on the left, the chosen page's rows
// on the right, and Restart below. An ordinary window, which the desktop
// places and decorates.
//
// What's in it comes from Backend.settings (JSON; see settings.rs). A page
// keeps its rows, so a change only changes what they say: nothing moves
// under the pointer, and it scrolls only when you scroll it, or go through
// it with the Tab key.
import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Layouts
import QtQuick.Window
import dev.fsc.app

Window {
    id: win

    // Closed: it can be let go.
    signal gone()

    readonly property var shown: Backend.settings === "" ? ({ pages: [], restart: false }) : JSON.parse(Backend.settings)
    property int page: 0
    // What's wrong with the last change.
    property string problem: ""
    property bool leaving: false
    readonly property var rows: win.shown.pages[win.page]?.rows ?? []

    // Not the popup's: desktops' rules for that go by its title.
    title: Backend.tr("Settings…", Backend.lang).replace("…", "").trim() + " · Custard Fish"
    flags: Qt.Window
    visible: false
    width: 760
    height: 690
    minimumWidth: 600
    minimumHeight: 380
    color: Look.opaque(Backend.bg)

    function fg(a) { return Qt.rgba(Backend.fg.r, Backend.fg.g, Backend.fg.b, a) }

    function present() {
        if (win.visibility === Window.Minimized) win.showNormal()
        else win.show()
        Backend.comeForward()
        win.raise()
        win.requestActivate()
    }

    function leave() {
        // What's still being typed counts, as it does when you click elsewhere.
        win.leaving = true
        root.forceActiveFocus()
        win.visible = false
        // Not at once: this may be one of its own controls' doing.
        Qt.callLater(win.gone)
    }

    onActiveChanged: if (win.active) Backend.settingsSeen()
    onClosing: (close) => {
        close.accepted = false
        win.leave()
    }

    // (No FocusScope: it takes the keyboard from a text field, whose text is
    // then saved.)
    Item {
        id: root
        anchors.fill: parent
        focus: true
        Keys.onEscapePressed: win.leave()

        ColumnLayout {
            id: side
            anchors { left: parent.left; top: parent.top; bottom: parent.bottom; margins: 20 }
            width: 164
            spacing: 6

            Repeater {
                model: win.shown.pages.length
                delegate: C.AbstractButton {
                    id: tab
                    required property int index
                    readonly property bool chosen: tab.index === win.page
                    Layout.fillWidth: true
                    implicitHeight: 34
                    leftPadding: 14
                    rightPadding: 14
                    focusPolicy: Qt.StrongFocus
                    Accessible.role: Accessible.PageTab
                    Accessible.name: tab.text
                    text: win.shown.pages[tab.index]?.title ?? ""
                    contentItem: Text {
                        text: tab.text
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        verticalAlignment: Text.AlignVCenter
                        font.family: Backend.fontFamily
                        font.pixelSize: 13
                        font.bold: Look.brutal
                        color: win.fg(tab.chosen || tab.hovered ? 0.95 : 0.72)
                        transform: Translate { x: tabFace.shift; y: tabFace.shift }
                    }
                    background: Item {
                        Face {
                            id: tabFace
                            anchors.fill: parent
                            visible: tab.chosen || tab.hovered || tab.visualFocus
                            hovered: tab.hovered
                            ringed: tab.visualFocus
                            down: tab.down || (tab.chosen && !Look.brutal)
                        }
                        // The one accent there is, for where you are.
                        Rectangle {
                            visible: tab.chosen
                            width: 3
                            height: 14
                            x: 5
                            anchors.verticalCenter: parent.verticalCenter
                            radius: Look.brutal ? 0 : 1.5
                            color: Look.popText(Backend.accent)
                        }
                    }
                    onClicked: {
                        win.problem = ""
                        root.forceActiveFocus() // what's being typed is saved first
                        if (tab.chosen) return
                        win.page = -1 // the old page's rows go
                        win.page = tab.index
                        view.contentY = 0
                    }
                }
            }
            Item { Layout.fillHeight: true }
        }

        Flickable {
            id: view
            anchors { left: side.right; right: parent.right; top: parent.top; bottom: foot.top; leftMargin: 12 }
            clip: true
            contentWidth: width
            contentHeight: list.height + 40
            boundsBehavior: Flickable.StopAtBounds
            interactive: false
            C.ScrollBar.vertical: C.ScrollBar {
                policy: view.contentHeight > view.height ? C.ScrollBar.AlwaysOn : C.ScrollBar.AlwaysOff
                contentItem: Rectangle {
                    implicitWidth: 6
                    radius: Look.brutal ? 0 : 3
                    color: win.fg(0.3)
                }
            }

            // Tab went to a control that's out of sight.
            function reveal(item) {
                const y = item.mapToItem(list, 0, 0).y + list.y
                if (y - 20 < view.contentY) view.contentY = Math.max(0, y - 20)
                else if (y + item.height + 20 > view.contentY + view.height)
                    view.contentY = Math.min(view.contentHeight - view.height, y + item.height + 20 - view.height)
            }

            ScrollBy { view: view }
            Column {
                id: list
                x: 12
                y: 20
                width: view.width - 36
                spacing: 20

                Repeater {
                    // Made anew for another page, not for a change.
                    model: win.rows.length
                    delegate: SettingRow {
                        required property int index
                        width: list.width
                        row: win.rows[index] ?? null
                        leaving: win.leaving
                        onChanged: win.problem = problem
                        onReached: (item) => view.reveal(item)
                    }
                }
            }
        }

        Item {
            id: foot
            anchors { left: side.right; right: parent.right; bottom: parent.bottom; leftMargin: 24; rightMargin: 24 }
            height: 64

            Rectangle {
                width: parent.width
                height: Look.brutal ? 2 : 1
                color: Look.brutal ? Look.ink : win.fg(0.12)
            }
            Text {
                anchors { left: parent.left; right: again.left; rightMargin: 16; verticalCenter: parent.verticalCenter }
                // Its place is kept.
                opacity: win.problem !== "" || win.shown.restart ? 1 : 0
                text: win.problem !== "" ? win.problem : Backend.tr("Some of your changes count once it has restarted.", Backend.lang)
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
                font.family: Backend.fontFamily
                font.pixelSize: 11
                color: win.problem !== "" ? Backend.error : win.fg(0.72)
            }
            PillButton {
                id: again
                anchors { right: parent.right; verticalCenter: parent.verticalCenter }
                implicitHeight: 28
                focusPolicy: Qt.StrongFocus
                primary: win.shown.restart
                text: Backend.tr("Restart", Backend.lang)
                onClicked: {
                    root.forceActiveFocus()
                    Backend.settingsRestart()
                }
            }
        }
    }
}
