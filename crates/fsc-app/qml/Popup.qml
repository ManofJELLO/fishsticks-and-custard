// The popup's content, the same in both kinds of window: the drawn panel
// behind, then the status line, the visualiser, the conversation and the
// text field. Everything it shows comes from Backend; everything you do in
// it goes back there.
import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import QtQuick.Window
import dev.fsc.app

FocusScope {
    id: root

    readonly property int padX: 24
    // The text line whose highlight Ctrl+C copies (the one last selected in).
    property Item picked: null
    // The conversation area at its larger size, for reading long replies.
    // Only the button changes it.
    property bool expanded: false
    // Saved conversations shown in the conversation's place (Past.qml).
    // Only the PAST button, Ctrl+H and Esc change it.
    property bool pastOpen: false

    implicitWidth: Backend.popupWidth
    implicitHeight: content.implicitHeight + content.anchors.topMargin + content.anchors.bottomMargin

    function fg(a) { return Qt.rgba(Backend.fg.r, Backend.fg.g, Backend.fg.b, a) }
    function accentA(a) { return Qt.rgba(Backend.accent.r, Backend.accent.g, Backend.accent.b, a) }

    function focusEntry() { entry.forceActiveFocus() }

    // Keys the popup answers wherever focus is in it.
    function handleKey(event) {
        const ctrl = event.modifiers & Qt.ControlModifier
        const shift = event.modifiers & Qt.ShiftModifier
        if (event.key === Qt.Key_Escape) {
            // Back a step: from one saved conversation to the list, from
            // the list to this one; then hide.
            if (root.pastOpen && past.reading) past.showList()
            else if (root.pastOpen) root.togglePast()
            else Backend.close()
        } else if (ctrl && event.key === Qt.Key_H) {
            root.togglePast()
        } else if (ctrl && shift && event.key === Qt.Key_C) {
            // Ctrl+Shift+C: the whole conversation. Caps Lock's "C" without
            // Shift is still Ctrl+C.
            Backend.copyHistory()
        } else if (ctrl && event.key === Qt.Key_C && entry.selectedText.length === 0) {
            // Ctrl+C copies what's highlighted in the conversation; with
            // nothing highlighted anywhere it stops everything, like a terminal.
            if (root.picked && root.picked.selectedText.length > 0) {
                Backend.copyText(root.picked.selectedText)
            } else {
                Backend.stopAll()
            }
        } else if (ctrl && event.key === Qt.Key_N) {
            Backend.newConversation()
        } else {
            return
        }
        event.accepted = true
    }

    function toggleSize() {
        root.expanded = !root.expanded
        history.settle()
    }

    function togglePast() {
        if (!root.pastOpen && !Backend.pastEnabled) return
        // Ctrl+C mustn't copy a highlight that's out of sight.
        root.dropPick()
        root.pastOpen = !root.pastOpen
        if (root.pastOpen) past.showList()
        else history.settle()
        root.paintPanelSoon()
    }

    // Saved conversations, or back to this one. Always in the layout
    // (hidden when there are none to show), so it moves nothing.
    component PastButton: Button {
        id: pastButton
        focusPolicy: Qt.NoFocus
        enabled: Backend.pastEnabled
        opacity: enabled ? 1 : 0
        text: root.pastOpen ? Backend.tr("CURRENT", Backend.lang) : Backend.tr("PAST", Backend.lang)
        Accessible.name: root.pastOpen ? Backend.tr("Back to this conversation", Backend.lang) : Backend.tr("Saved conversations", Backend.lang)
        leftPadding: 10
        rightPadding: 10
        topPadding: 0
        bottomPadding: 0
        // As wide as its longer label, so switching labels moves nothing.
        implicitWidth: Math.max(pastCurrent.advanceWidth, pastPast.advanceWidth) + leftPadding + rightPadding
        implicitHeight: 18
        TextMetrics {
            id: pastCurrent
            font: pastLabel.font
            text: Backend.tr("CURRENT", Backend.lang)
        }
        TextMetrics {
            id: pastPast
            font: pastLabel.font
            text: Backend.tr("PAST", Backend.lang)
        }
        contentItem: Text {
            id: pastLabel
            text: pastButton.text
            font.family: Backend.fontFamily
            font.pixelSize: 9
            font.letterSpacing: 2
            font.bold: Look.brutal
            // A question waiting in the conversation behind shows here.
            color: root.pastOpen && history.askKey !== 0 ? Look.popText(Backend.accent) : root.fg(pastButton.hovered ? 0.95 : 0.72)
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            transform: Translate { x: pastButtonFace.shift; y: pastButtonFace.shift }
        }
        background: Face {
            id: pastButtonFace
            hovered: pastButton.hovered
            down: pastButton.down
        }
        onClicked: root.togglePast()
    }

    // The button that gives the conversation more room, or takes it back.
    // Always in the layout (hidden while there's no conversation), so its
    // coming and going moves nothing else.
    component SizeButton: Button {
        id: sizeButton
        focusPolicy: Qt.NoFocus
        enabled: Backend.historyShown || root.pastOpen
        opacity: enabled ? 1 : 0
        text: root.expanded ? Backend.tr("COLLAPSE", Backend.lang) : Backend.tr("EXPAND", Backend.lang)
        Accessible.name: root.expanded ? Backend.tr("Make the conversation smaller", Backend.lang) : Backend.tr("Make the conversation bigger", Backend.lang)
        leftPadding: 10
        rightPadding: 10
        topPadding: 0
        bottomPadding: 0
        // As wide as its longer label, so switching labels moves nothing.
        implicitWidth: Math.max(widestCollapse.advanceWidth, widestExpand.advanceWidth) + leftPadding + rightPadding
        implicitHeight: 18
        TextMetrics {
            id: widestCollapse
            font: label.font
            text: Backend.tr("COLLAPSE", Backend.lang)
        }
        TextMetrics {
            id: widestExpand
            font: label.font
            text: Backend.tr("EXPAND", Backend.lang)
        }
        contentItem: Text {
            id: label
            text: sizeButton.text
            font.family: Backend.fontFamily
            font.pixelSize: 9
            font.letterSpacing: 2
            font.bold: Look.brutal
            color: root.fg(sizeButton.hovered ? 0.95 : 0.72)
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            transform: Translate { x: sizeButtonFace.shift; y: sizeButtonFace.shift }
        }
        background: Face {
            id: sizeButtonFace
            hovered: sizeButton.hovered
            down: sizeButton.down
        }
        onClicked: root.toggleSize()
    }

    // A line in the conversation was highlighted in: it's the one Ctrl+C
    // copies, and the line before loses its highlight.
    function pick(item) {
        if (root.picked && root.picked !== item) {
            root.picked.deselect()
        }
        root.picked = item
    }
    function dropPick() {
        if (root.picked) root.picked.deselect()
        root.picked = null
    }

    Keys.onPressed: (event) => handleKey(event)

    // Where the header, visualiser and text sit, for the panel's gradient.
    function paintPanel() {
        if (width < 2 || height < 2) {
            return
        }
        const headerBottom = header.mapToItem(root, 0, header.height).y
        const vizTop = viz.mapToItem(root, 0, 0).y
        const vizBottom = viz.mapToItem(root, 0, viz.height).y
        const textItem = history.visible ? history : past.visible ? past : entry
        const textTop = textItem.mapToItem(root, 0, 0).y
        Backend.paintPanel(width, height, headerBottom, vizTop, vizBottom, textTop)
    }
    function paintPanelSoon() { Qt.callLater(root.paintPanel) }
    onWidthChanged: paintPanelSoon()
    onHeightChanged: paintPanelSoon()
    Component.onCompleted: paintPanelSoon()

    Connections {
        target: Backend
        function onRepaint(part) {
            if (part === "panel") panel.update()
            else if (part === "status") status.update()
            else if (part === "viz") viz.update()
        }
        function onBgChanged() { root.paintPanelSoon() }
        function onStyleChanged() { root.paintPanelSoon() }
        function onFgChanged() { root.paintPanelSoon() }
        function onHistoryShownChanged() {
            if (Backend.historyShown) history.settle()
            root.paintPanelSoon()
        }
        function onShowPopup(focus) { history.settle() }
        // `fsc history --open [N]`.
        function onShowPast(path) {
            if (!root.pastOpen) root.togglePast()
            if (path !== "") past.open(path)
            else past.showList()
        }
        // Hidden: it opens on this conversation next time.
        function onHidePopup() { if (root.pastOpen) root.togglePast() }
        // You sent a prompt: show this conversation, where its reply goes.
        function onScrollToEnd(force) { if (force && root.pastOpen) root.togglePast() }
        function onClearPick() { root.dropPick() }
    }

    // The desktop's colours, followed live.
    SystemPalette {
        id: sys
        colorGroup: SystemPalette.Active
        function send() { Backend.setSystemColors(sys.window, sys.windowText, sys.accent) }
        onWindowChanged: send()
        onWindowTextChanged: send()
        onAccentChanged: send()
        Component.onCompleted: send()
    }

    // Animation runs only while the popup is up and something in it moves:
    // drawing the same picture over and over keeps a slow PC busy.
    FrameAnimation {
        running: Backend.moving && (root.Window.window ? root.Window.window.visible : false)
        onTriggered: Backend.frame(frameTime, viz.width, viz.height, status.width, status.height)
    }

    // Drawn at the screen's pixel density, so it stays sharp when scaled.
    Binding {
        target: Backend
        property: "scale"
        value: Screen.devicePixelRatio
    }
    Connections {
        target: Backend
        function onScaleChanged() {
            Backend.moving = true
            root.paintPanelSoon()
        }
    }

    Raster {
        id: panel
        part: "panel"
        anchors.fill: parent
    }

    ColumnLayout {
        id: content
        anchors.fill: parent
        anchors.topMargin: 20
        // Neubrutalism's hard shadow takes the panel's right and bottom.
        anchors.bottomMargin: 20 + Backend.panelShadow
        anchors.leftMargin: root.padX
        anchors.rightMargin: root.padX + Backend.panelShadow
        spacing: 16

        RowLayout {
            id: header
            Layout.fillWidth: true
            spacing: 12
            onHeightChanged: root.paintPanelSoon()

            Raster {
                id: status
                part: "status"
                onWidthChanged: Backend.moving = true
                onHeightChanged: Backend.moving = true
                // Room for the widest status word in the language shown: a
                // long message beside it shortens with "…" instead of
                // cutting a word off.
                Layout.preferredWidth: Backend.statusWidth
                Layout.preferredHeight: Backend.statusHeight
            }
            Text {
                Layout.alignment: Qt.AlignVCenter
                Layout.fillWidth: true
                horizontalAlignment: Text.AlignRight
                elide: Text.ElideRight
                text: Backend.meta
                textFormat: Text.PlainText
                color: root.fg(0.72)
                font.family: Backend.fontFamily
                font.pixelSize: 10
                font.letterSpacing: 2
                // A soft halo so it reads over the visualiser's glow.
                style: Text.Outline
                styleColor: Qt.rgba(Backend.bg.r, Backend.bg.g, Backend.bg.b, 0.5)
            }
            // In the header wherever the popup is. Pinned to the bottom edge
            // it grows upward, and EXPAND moves up with the header: only
            // after it's clicked, which is fine.
            PastButton { Layout.alignment: Qt.AlignVCenter }
            SizeButton { Layout.alignment: Qt.AlignVCenter }
        }

        Raster {
            id: viz
            part: "viz"
            onWidthChanged: Backend.moving = true
            onHeightChanged: Backend.moving = true
            Layout.fillWidth: true
            Layout.preferredHeight: Backend.vizHeight
            // Neubrutalism's well casts its hard shadow below the box: room
            // for it, so the text field's focus ring doesn't touch it.
            Layout.bottomMargin: Look.brutal ? Look.depth + 1 : 0
            onYChanged: root.paintPanelSoon()

            // In another style the visualiser sits in a well, or in acrylic
            // on a raised sheet. Neubrutalism's well casts a hard shadow.
            Raised {
                z: -1
                visible: !Look.original
                sunk: !Look.wellsRaised
                shadowed: !sunk || Look.brutal
                anchors.fill: parent
                anchors.leftMargin: -10
                anchors.rightMargin: -10
                anchors.topMargin: -6
                anchors.bottomMargin: -6
            }
        }

        Flickable {
            id: history
            Layout.fillWidth: true
            Layout.preferredHeight: held
            visible: Backend.historyShown && !root.pastOpen
            clip: true
            contentWidth: width
            contentHeight: blocks.implicitHeight
            boundsBehavior: Flickable.StopAtBounds
            onYChanged: root.paintPanelSoon()

            // Follow new text only while you're at the end. Scrolled up to
            // read, the text stays still: nothing moves unless you move it.
            property bool stick: true
            property bool placing: false
            function atEnd() { return contentY >= contentHeight - height - 4 }
            function toEnd() {
                placing = true
                contentY = Math.max(0, contentHeight - height)
                placing = false
            }
            onContentYChanged: if (!placing) stick = atEnd()
            onContentHeightChanged: follow()
            onHeightChanged: if (stick) { if (askKey !== 0) showAsk(); else toEnd() }

            // While a card's question waits (a permission, or a report to
            // send), the view doesn't follow the end: more text, another
            // tool or a second question coming in below would move its
            // buttons from under your pointer, and put another question's
            // there. `askKey`: the question's block (0: none waiting),
            // `askHeight` its height as last shown.
            property int askKey: 0
            property real askHeight: 0
            function follow() {
                if (!stick) return
                if (askKey === 0) { toEnd(); return }
                // Its own size is settled a moment after it's put in.
                const item = lines.itemAt(askIndex())
                if (item && item.height !== askHeight) showAsk()
            }
            function askIndex() {
                for (let i = 0; i < blockModel.count; i++) {
                    const b = blockModel.get(i)
                    if (b.kind === "ask" && b.buttons !== "") return i
                }
                return -1
            }
            // Bring the waiting question into view: at the end, or as far
            // up as shows it whole (its buttons, if it's taller than that).
            function showAsk() {
                const item = lines.itemAt(askIndex())
                if (!item) return
                blocks.forceLayout()
                askHeight = item.height
                const top = item.height <= height ? item.y : item.y + item.height - height
                placing = true
                contentY = Math.max(0, Math.min(top, contentHeight - height))
                placing = false
            }
            // A card came, was answered or went: the first one waiting is
            // the one being asked.
            function asksChanged() {
                const i = askIndex()
                const key = i < 0 ? 0 : blockModel.get(i).key
                if (key === askKey) return
                askKey = key
                if (!stick) return
                if (key !== 0) showAsk()
                else toEnd()
            }

            // The area's height. It changes only when you act: open the
            // popup, send a prompt, press EXPAND or COLLAPSE. Streamed text
            // never resizes it, so the text field and the ALLOW/DENY buttons
            // stay where your pointer is headed.
            property real held: 0
            function limit() {
                if (!root.expanded) return Backend.maxHeight
                // Expanded: the whole popup takes about 70% of the screen.
                const others = content.anchors.topMargin + content.anchors.bottomMargin
                             + header.implicitHeight + viz.Layout.preferredHeight
                             + entryRow.implicitHeight + 3 * content.spacing
                return Math.max(Backend.maxHeight, Math.floor(root.Screen.height * 0.7) - others)
            }
            // Fit what's there, or, with a reply on its way, all it may hold.
            function settle() {
                blocks.forceLayout()
                held = Backend.busy ? limit() : Math.min(blocks.implicitHeight, limit())
            }

            // Scrolled up to read: lines added, removed or resized above
            // the view (old exchanges trimmed, a card answered, a tool line
            // put above the reply) move the view by as much, so the text
            // you're reading stays put. (A hidden line has no place of its
            // own: the next one shown has.)
            function topOf(i) {
                for (; i < lines.count; i++) {
                    const item = lines.itemAt(i)
                    if (item && item.visible) return item.y
                }
                return blocks.implicitHeight
            }
            function shiftBy(d) {
                if (d === 0) return
                blocks.forceLayout()
                placing = true
                contentY = Math.max(0, Math.min(contentY + d, contentHeight - height))
                placing = false
            }
            function insertLine(index, data) {
                if (stick && askKey === 0) { blockModel.insert(index, data); return }
                blocks.forceLayout()
                const at = topOf(index)
                blockModel.insert(index, data)
                const item = lines.itemAt(index)
                if (item && at <= contentY) shiftBy(item.height)
            }
            function updateLine(index, data) {
                const item = stick && askKey === 0 ? null : lines.itemAt(index)
                if (!item) {
                    blockModel.set(index, data)
                } else {
                    blocks.forceLayout()
                    const above = topOf(index) + item.height <= contentY
                    const before = item.height
                    blockModel.set(index, data)
                    if (above) shiftBy(item.height - before)
                }
                if (data.kind === "ask") asksChanged()
            }
            function removeLines(index, count) {
                if (stick && askKey === 0) { blockModel.remove(index, count); return }
                blocks.forceLayout()
                const top = topOf(index)
                const bottom = topOf(index + count)
                blockModel.remove(index, count)
                shiftBy(-Math.max(0, Math.min(bottom, contentY) - top))
                asksChanged()
            }

            Connections {
                target: Backend
                function onScrollToEnd(force) {
                    // Forced: you sent a prompt, or asked for a report. Make
                    // room for the reply. A question that waits stays in view.
                    if (force) {
                        history.stick = true
                        history.settle()
                    }
                    if (!force) history.follow()
                    else if (history.askKey !== 0) history.showAsk()
                    else history.toEnd()
                }
            }

            // Thin, and only there while scrolling or pointed at, like an
            // overlay scrollbar.
            ScrollBar.vertical: ScrollBar {
                id: bar
                policy: ScrollBar.AsNeeded
                width: 6
                padding: 0
                background: null
                contentItem: Rectangle {
                    implicitWidth: 3
                    radius: 99
                    color: root.fg(0.14)
                    opacity: bar.active && bar.size < 1.0 ? 1 : 0
                    Behavior on opacity { NumberAnimation { duration: 200 } }
                }
            }

            Column {
                id: blocks
                width: history.width

                Repeater {
                    id: lines
                    model: ListModel { id: blockModel }
                    delegate: Block {
                        width: blocks.width
                        popup: root
                    }
                }
            }

            Connections {
                target: Backend
                function onHistoryInsert(index, json) { history.insertLine(index, JSON.parse(json)) }
                function onHistoryUpdate(index, json) { history.updateLine(index, JSON.parse(json)) }
                function onHistoryRemove(index, count) { history.removeLines(index, count) }
                function onHistoryClear() {
                    root.picked = null
                    blockModel.clear()
                    history.askKey = 0
                    history.stick = true
                }
            }
        }

        Past {
            id: past
            popup: root
            visible: root.pastOpen
            Layout.fillWidth: true
            Layout.preferredHeight: root.pastOpen ? history.limit() : 0
            onYChanged: root.paintPanelSoon()
        }

        RowLayout {
            id: entryRow
            Layout.fillWidth: true
            spacing: 12
            onYChanged: root.paintPanelSoon()

            TextField {
                id: entry
                Layout.fillWidth: true
                focus: true
                // While live text shows, it stands in for the placeholder.
                placeholderText: Backend.liveText !== "" ? "" : Backend.attached ? Backend.tr("Ask about the screenshot…", Backend.lang) : Backend.tr("Ask anything…", Backend.lang)
                placeholderTextColor: root.fg(0.35)
                color: root.fg(0.95)
                selectionColor: root.accentA(0.35)
                selectedTextColor: root.fg(0.95)
                font.family: Backend.fontFamily
                font.pixelSize: 14
                leftPadding: 18
                rightPadding: 18
                topPadding: 8
                bottomPadding: 8
                implicitHeight: 26 + topPadding + bottomPadding
                background: Face {
                    field: true
                    focused: entry.activeFocus
                }
                // In the style (Look.caret), or a thin accent line. A new
                // caret for each look: a glow's hidden layer didn't redraw
                // when the colour changed (acrylic to red lost its glow).
                cursorDelegate: ({ "acrylic": acrylicCaret, "red": redCaret, "brutal": brutalCaret, "neu": neuCaret })[Look.caret]
                                ?? plainCaret
                Component {
                    id: plainCaret
                    Rectangle {
                        width: 1.5
                        color: Backend.accent
                        visible: entry.cursorVisible
                        SequentialAnimation on opacity {
                            running: entry.cursorVisible
                            loops: Animation.Infinite
                            NumberAnimation { to: 1; duration: 0 }
                            PauseAnimation { duration: 530 }
                            NumberAnimation { to: 0; duration: 0 }
                            PauseAnimation { duration: 530 }
                        }
                    }
                }
                Component { id: acrylicCaret; Caret {} }
                Component { id: redCaret; Caret {} }
                Component { id: brutalCaret; Caret {} }
                Component { id: neuCaret; Caret {} }
                Keys.onPressed: (event) => root.handleKey(event)
                onAccepted: {
                    if (Backend.submit(text)) {
                        text = ""
                    }
                }
                onTextChanged: Backend.setEntryEmpty(text.length === 0)

                // What's being said, as it's said ([voice] live_text): one
                // line in the field's own place, the start cut off so the
                // newest words show. Nothing moves for it.
                Text {
                    anchors.fill: parent
                    anchors.leftMargin: entry.leftPadding
                    anchors.rightMargin: entry.rightPadding
                    verticalAlignment: Text.AlignVCenter
                    visible: entry.text.length === 0 && Backend.liveText !== ""
                    text: Backend.liveText
                    textFormat: Text.PlainText
                    elide: Text.ElideLeft
                    maximumLineCount: 1
                    color: root.fg(0.6)
                    font: entry.font
                }
            }
        }
    }
}
