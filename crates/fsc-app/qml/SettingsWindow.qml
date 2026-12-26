// FSC's own settings window: the pages on the left, the chosen page's rows
// on the right, and Restart below. An ordinary window, which the desktop
// places and decorates.
//
// In one of HyprCustard's styles (Look) it looks as HyprCustard's own window
// does: a header with the name and Restart, the pages on the left, and the
// page a card in a well pressed into the window (its Main.qml, and its
// components: Card, Toggle, Dropdown, PillButton, LineEdit). In acrylic the
// desktop shows through it on Linux, where something blurs it; elsewhere
// it's solid. The original style is FSC's own, and the Mac's.
//
// What's in it comes from Backend.settings (JSON; see settings.rs). A page
// keeps its rows, so a change only changes what they say: nothing moves
// under the pointer, and it scrolls only when you scroll it, or go through
// it with the Tab key.
import QtQuick
import QtQuick.Controls.Basic as C
import QtQuick.Effects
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
    readonly property var rows: win.shown.pages[win.page]?.rows ?? []

    // Not the popup's: desktops' rules for that go by its title.
    title: Backend.tr("Settings…", Backend.lang).replace("…", "").trim() + " · Custard Fish"
    flags: Qt.Window
    visible: false
    width: 820
    height: 690
    minimumWidth: 660
    minimumHeight: 380
    // See-through has to be asked for before the window's first shown, and
    // the style can change: the ground below is what's seen.
    color: win.linux ? "transparent" : Look.opaque(Backend.bg)

    readonly property bool linux: Qt.platform.os === "linux"
    // Something blurs what's behind a see-through window. (Asked once.)
    property bool blurs: false
    Component.onCompleted: win.blurs = win.linux && Backend.windowsBlur()
    readonly property bool through: Look.acrylic && win.blurs
    property bool blurDue: true
    onThroughChanged: {
        win.blurDue = true
        win.update()
    }
    onFrameSwapped: {
        if (!win.blurDue || !win.visible) return
        win.blurDue = false
        Backend.blurWindow(win, win.through)
        win.update() // it counts from the next frame
    }

    // The styles' header, and the sidebar with its margins.
    readonly property int headHeight: 58
    readonly property int sideWidth: 188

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
        Qt.inputMethod.commit()
        for (let i = 0; i < rowsOf.count; i++) rowsOf.itemAt(i).commit()
        win.visible = false
        Backend.blurWindow(null, false)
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

        Rectangle {
            anchors.fill: parent
            color: win.through ? Look.wash(Look.bg, Look._tint) : Look.opaque(Look.bg)
        }

        Text {
            visible: !Look.original
            x: Look.pad
            height: win.headHeight
            verticalAlignment: Text.AlignVCenter
            text: "custard<font color='" + Look.opaque(Look.accent) + "'>fish</font>"
            textFormat: Text.StyledText
            font.family: Backend.fontFamily
            font.pixelSize: 19
            font.weight: Look.brutal ? Font.Black : Font.DemiBold
            color: Backend.fg
        }

        ColumnLayout {
            id: side
            x: Look.original ? 20 : Look.gap
            y: Look.original ? 20 : win.headHeight
            width: Look.original ? 164 : win.sideWidth - 2 * Look.gap
            height: root.height - y - (Look.original ? 20 : Look.gap)
            spacing: Look.original ? 6 : 2

            Repeater {
                model: win.shown.pages.length
                delegate: C.AbstractButton {
                    id: tab
                    required property int index
                    readonly property bool chosen: tab.index === win.page
                    Layout.fillWidth: true
                    implicitHeight: Look.original ? 34 : 38
                    leftPadding: Look.original ? 14 : Look.pad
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
                        font.weight: tab.chosen && !Look.original ? Font.DemiBold : Font.Normal
                        color: Look.original || !tab.chosen ? win.fg(tab.chosen || tab.hovered ? 0.95 : 0.72)
                               : Look.brutal ? Look.ink : Look.accent
                    }
                    background: Item {
                        Face {
                            anchors.fill: parent
                            visible: Look.original && (tab.chosen || tab.hovered || tab.visualFocus)
                            hovered: tab.hovered
                            ringed: tab.visualFocus
                            down: tab.down || tab.chosen
                        }
                        // The one accent there is, for where you are.
                        Rectangle {
                            visible: Look.original && tab.chosen
                            width: 3
                            height: 14
                            x: 5
                            anchors.verticalCenter: parent.verticalCenter
                            radius: 1.5
                            color: Backend.accent
                        }
                        // HyprCustard's: washed with the accent under the
                        // pointer; the chosen one is pressed in, raised in
                        // acrylic, a block of the accent in neubrutalism.
                        Rectangle {
                            anchors.fill: parent
                            visible: !Look.original && !tab.chosen
                            radius: Look.radiusSmall
                            color: tab.hovered ? Look.wash(Look.accent, 0.07) : "transparent"
                            border.width: tab.visualFocus ? 2 : 0
                            border.color: Look.accent
                        }
                        Raised {
                            anchors.fill: parent
                            visible: !Look.original && tab.chosen
                            sunk: !Look.raiseChosen && !Look.brutal
                            depth: sunk ? Look.depthInset : Look.depthSmall
                            radius: Look.radiusSmall
                            ring: tab.visualFocus
                            fill: Look.brutal ? Look.pop(Backend.accent) : sunk ? Look.well : Look.face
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

        // Where the page is: in the styles, a shallow well pressed into the
        // window. It scrolls under the well's rim, drawn over it below.
        Item {
            id: pages
            x: Look.original ? side.x + side.width + 12 : win.sideWidth
            y: Look.original ? 0 : win.headHeight
            width: root.width - x - (Look.original ? 0 : Look.gap)
            height: root.height - y - (Look.original ? foot.height : Look.gap)
            clip: true
            // In acrylic the rim can't paint the window's colour over the
            // well's corners, as that's see-through: the page is cut to the
            // well's shape instead. (Not when drawing in software: it can't.)
            layer.enabled: Look.acrylic && GraphicsInfo.api !== GraphicsInfo.Software
            layer.effect: MultiEffect {
                maskEnabled: true
                maskSource: wellShape
                maskThresholdMin: 0.5
                maskSpreadAtMin: 1.0
            }

            Flickable {
                id: view
                anchors.fill: parent
                contentWidth: width
                contentHeight: Look.original ? list.height + 40 : card.height + 2 * Look.pageMargin
                boundsBehavior: Flickable.StopAtBounds
                interactive: false
                C.ScrollBar.vertical: C.ScrollBar {
                    policy: view.contentHeight > view.height ? C.ScrollBar.AlwaysOn : C.ScrollBar.AlwaysOff
                    // (Clear of the well's edge.)
                    rightPadding: Look.original ? 2 : 5
                    topPadding: Look.original ? 2 : 8
                    bottomPadding: Look.original ? 2 : 8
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
                Raised {
                    id: card
                    visible: !Look.original
                    x: Look.pageMargin
                    y: Look.pageMargin
                    width: view.width - 2 * Look.pageMargin
                    height: list.y - y + list.height + Look.pad
                    Text {
                        id: heading
                        x: Look.pad
                        y: Look.pad
                        text: win.shown.pages[win.page]?.title ?? ""
                        textFormat: Text.PlainText
                        font.family: Backend.fontFamily
                        font.pixelSize: 16
                        font.weight: Look.brutal ? Font.Black : Font.DemiBold
                        color: Backend.fg
                    }
                }
                Column {
                    id: list
                    x: Look.original ? 12 : card.x + Look.pad
                    y: Look.original ? 20 : card.y + heading.y + heading.height + Look.pad
                    width: view.width - (Look.original ? 36 : 2 * x)
                    spacing: 20

                    Repeater {
                        id: rowsOf
                        // Made anew for another page, not for a change.
                        model: win.rows.length
                        delegate: SettingRow {
                            required property int index
                            width: list.width
                            row: win.rows[index] ?? null
                            onChanged: win.problem = problem
                            onReached: (item) => view.reveal(item)
                        }
                    }
                }
            }
        }

        Item {
            id: wellShape
            anchors.fill: pages
            visible: false
            layer.enabled: pages.layer.enabled
            Rectangle {
                anchors.fill: parent
                radius: Look.radius
                color: "black"
            }
        }
        Raised {
            visible: !Look.original
            anchors.fill: pages
            sunk: true
            framed: !Look.acrylic
            fill: "transparent"
            depth: Look.depth + 2
        }

        // Below the page, or in the styles' header.
        Item {
            id: foot
            x: pages.x + (Look.original ? 12 : Look.pageMargin)
            y: Look.original ? root.height - height : 0
            width: root.width - x - (Look.original ? 24 : Look.gap + Look.pageMargin)
            height: Look.original ? 64 : win.headHeight

            Rectangle {
                visible: Look.original
                width: parent.width
                height: 1
                color: win.fg(0.12)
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
                color: win.problem !== "" ? Look.popText(Backend.error) : win.fg(0.72)
            }
            PillButton {
                id: again
                anchors { right: parent.right; verticalCenter: parent.verticalCenter }
                app: true
                implicitHeight: Look.original ? 28 : Look.rowHeight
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
