// Saved conversations ([history] save), in the conversation's place: a list,
// newest first, or one of them to read. It's as tall as the conversation
// area at its size now and stays so: opening it, choosing one and going
// back move nothing but its own text, and each opens at its top.
import QtQuick
import QtQuick.Controls.Basic
import dev.fsc.app

Flickable {
    id: past

    // The popup, for its colours and the copy/highlight rules.
    property Item popup
    // The conversation being read, or "" for the list.
    property string path: ""
    property var entries: []
    property var shown: null

    readonly property bool reading: path !== ""

    function fg(a) { return popup.fg(a) }

    function showList() {
        path = ""
        shown = null
        entries = JSON.parse(Backend.pastList())
        contentY = 0
    }
    function open(p) {
        const c = JSON.parse(Backend.pastRead(p))
        if (!c) {
            showList()
            return
        }
        shown = c
        path = p
        contentY = 0
    }

    // "2026-12-07 16:30:12" -> "7 DEC 2026 · 16:30"
    function when(started) {
        const m = /^(\d{4})-(\d\d)-(\d\d) (\d\d):(\d\d)/.exec(started)
        if (!m) return started
        // The month in the language shown ("DEZ.", "12月").
        const month = Qt.locale(Backend.lang).standaloneMonthName(parseInt(m[2]) - 1, Locale.ShortFormat).toUpperCase()
        return parseInt(m[3]) + " " + month + " " + m[1] + " · " + m[4] + ":" + m[5]
    }

    clip: true
    contentWidth: width
    contentHeight: column.implicitHeight
    boundsBehavior: Flickable.StopAtBounds

    ScrollBar.vertical: ScrollBar {
        id: bar
        policy: ScrollBar.AsNeeded
        width: 6
        padding: 0
        background: null
        contentItem: Rectangle {
            implicitWidth: 3
            radius: 99
            color: past.fg(0.14)
            opacity: bar.active && bar.size < 1.0 ? 1 : 0
            Behavior on opacity { NumberAnimation { duration: 200 } }
        }
    }

    Column {
        id: column
        width: past.width
        spacing: 0

        // --- the list ---
        Text {
            visible: !past.reading && past.entries.length === 0
            width: parent.width
            text: Backend.tr("NO SAVED CONVERSATIONS YET", Backend.lang)
            font.family: Backend.fontFamily
            font.pixelSize: 11
            font.letterSpacing: 2
            color: past.fg(0.55)
        }
        Repeater {
            model: past.reading ? [] : past.entries
            delegate: Item {
                id: row
                required property var modelData
                required property int index
                width: column.width
                implicitHeight: rowText.implicitHeight + 16

                // Hover tints the row; nothing moves.
                Rectangle {
                    anchors.fill: parent
                    radius: 10
                    color: hover.containsMouse ? past.fg(0.05) : "transparent"
                }
                Column {
                    id: rowText
                    x: 10
                    y: 8
                    width: parent.width - 20
                    spacing: 3
                    Text {
                        width: parent.width
                        text: past.when(row.modelData.started) + " · " + row.modelData.computer.toUpperCase()
                        textFormat: Text.PlainText
                        elide: Text.ElideRight
                        font.family: Backend.fontFamily
                        font.pixelSize: 9
                        font.letterSpacing: 2
                        color: past.fg(0.55)
                    }
                    Text {
                        width: parent.width
                        text: row.modelData.title
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                        font.family: Backend.fontFamily
                        font.pixelSize: 14
                        color: past.fg(0.95)
                    }
                }
                MouseArea {
                    id: hover
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: past.open(row.modelData.path)
                }
            }
        }

        // --- one conversation ---
        Text {
            visible: past.reading
            width: parent.width
            bottomPadding: 10
            text: past.shown
                  ? "‹ " + Backend.tr("ALL", Backend.lang) + " · " + past.when(past.shown.started) + " · " + past.shown.computer.toUpperCase()
                    + " · " + past.shown.agent.toUpperCase()
                  : ""
            textFormat: Text.PlainText
            elide: Text.ElideRight
            font.family: Backend.fontFamily
            font.pixelSize: 9
            font.letterSpacing: 2
            color: back.containsMouse ? past.fg(0.95) : past.fg(0.55)
            MouseArea {
                id: back
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: past.showList()
            }
        }
        Repeater {
            model: past.reading && past.shown ? past.shown.exchanges : []
            delegate: Column {
                id: exchange
                required property var modelData
                required property int index
                width: column.width
                topPadding: index === 0 ? 0 : 16
                spacing: 6
                Line {
                    width: parent.width
                    // The same marks as the live conversation's prompts
                    // (󰍬 spoken, › typed).
                    content: (exchange.modelData.spoken ? "󰍬 " : "› ") + exchange.modelData.question
                    popup: past.popup
                    color: past.fg(0.55)
                    font.pixelSize: 13
                }
                Line {
                    visible: exchange.modelData.answer.length > 0
                    width: parent.width
                    content: exchange.modelData.answer
                    popup: past.popup
                    color: past.fg(0.95)
                    font.pixelSize: 15
                }
            }
        }
    }
}
