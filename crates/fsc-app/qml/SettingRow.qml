// One row of the settings window: what it is on the left, with a note below
// it, and its control on the right: a switch, a list to pick from, text to
// type, or buttons. A row stays the kind, and the size, it is.
import QtQuick
import QtQuick.Controls.Basic as C
import dev.fsc.app

Item {
    id: line

    // {kind, label, note, enabled, act, …} (settings.rs, `Acts::json`).
    property var row: null
    // What's wrong with the last change made here. (The window says it, in a
    // place kept for that: put here, it would push the rows below down.)
    property string problem: ""
    // A change was made, or given up: `problem` is about the last one.
    signal changed()
    // The Tab key reached this control.
    signal reached(Item item)

    readonly property int controlWidth: 250
    readonly property int textSize: Look.original ? 12 : 13
    readonly property string kind: line.row?.kind ?? ""
    readonly property bool usable: line.row?.enabled ?? false

    implicitHeight: Math.max(words.height, control.height, 28)

    function fg(a) { return Qt.rgba(Backend.fg.r, Backend.fg.g, Backend.fg.b, a) }

    // Do what a control says: true if that went well.
    function act(n, text) {
        line.settle(Backend.settingsAct(n, text ?? ""))
        return line.problem === ""
    }
    // What's being typed here counts: the window is closing.
    function commit() { if (line.kind === "text") control.item.commit() }
    function settle(problem) {
        line.problem = problem
        line.changed()
    }

    Column {
        id: words
        anchors { left: parent.left; right: control.left; rightMargin: 20; verticalCenter: parent.verticalCenter }
        spacing: 3
        Text {
            width: parent.width
            visible: text !== ""
            text: line.row?.label ?? ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            font.family: Backend.fontFamily
            font.pixelSize: 13
            color: line.fg(line.usable ? 0.95 : 0.45)
        }
        Text {
            width: parent.width
            visible: text !== ""
            text: line.row?.note ?? ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            font.family: Backend.fontFamily
            font.pixelSize: 11
            color: line.fg(line.usable ? 0.6 : 0.4)
        }
    }

    Loader {
        id: control
        anchors { right: parent.right; verticalCenter: parent.verticalCenter }
        sourceComponent: ({ "switch": switchPart, "pick": pickPart, "text": textPart, "buttons": buttonsPart })[line.kind] ?? null
    }

    Component {
        id: switchPart
        C.AbstractButton {
            id: toggle
            readonly property bool on: line.row?.on ?? false
            implicitWidth: Look.original ? 44 : 42
            implicitHeight: Look.original || Look.brutal ? 24 : 22
            enabled: line.usable
            opacity: enabled ? 1 : 0.45
            focusPolicy: Qt.StrongFocus
            Accessible.role: Accessible.CheckBox
            Accessible.name: line.row?.label ?? ""
            Accessible.checkable: true
            Accessible.checked: toggle.on
            onVisualFocusChanged: if (visualFocus) line.reached(line)
            onClicked: line.act(line.row.act)
            background: Item {
                Rectangle {
                    visible: Look.original
                    anchors.fill: parent
                    radius: height / 2
                    color: toggle.on ? Backend.accent : line.fg(0.04)
                    border.width: 1
                    border.color: toggle.visualFocus ? line.fg(0.9) : toggle.on ? Backend.accent : line.fg(toggle.hovered ? 0.55 : 0.3)
                }
                // HyprCustard's: a pressed-in track with a raised knob. On,
                // the track fills with the accent and the knob takes it too.
                Raised {
                    visible: !Look.original
                    anchors.fill: parent
                    sunk: true
                    radius: Look.brutal ? 0 : height / 2
                    ring: toggle.visualFocus
                    fill: !toggle.on ? Look.well : Look.brutal ? Look.pop(Backend.accent) : Look.wash(Backend.accent, 0.45)
                }
                Rectangle {
                    visible: Look.original
                    width: 16
                    height: 16
                    radius: 8
                    x: toggle.on ? parent.width - width - 4 : 4
                    anchors.verticalCenter: parent.verticalCenter
                    color: toggle.on ? Backend.accentText : line.fg(0.72)
                }
                Raised {
                    // Neubrutalism's is clear of the track's outline.
                    readonly property int inset: Look.brutal ? Look.inkWidth + 2 : 3
                    visible: !Look.original
                    x: toggle.on ? parent.width - width - inset : inset
                    y: inset
                    width: parent.height - 2 * inset
                    height: width
                    outline: 2
                    radius: Look.brutal ? 0 : 8
                    depth: Look.brutal ? 0 : 2
                    fill: toggle.on && !Look.brutal ? Backend.accent : Look.face
                    Behavior on x {
                        NumberAnimation { duration: 110; easing.type: Easing.OutCubic }
                    }
                }
            }
        }
    }

    Component {
        id: textPart
        C.TextField {
            id: field
            readonly property string value: line.row?.value ?? ""
            // What was last put here; other than that, something was typed.
            property string put: ""
            function take() {
                field.put = field.value
                field.text = field.value
            }
            function commit() {
                if (field.text.trim() === field.put) {
                    if (line.problem !== "") line.settle("")
                    field.take()
                } else {
                    // (It can be in use, though it couldn't be saved.)
                    const was = field.value
                    if (line.act(line.row.act, field.text) || field.value !== was) field.take()
                }
            }
            Component.onCompleted: field.take()
            // Changed elsewhere: shown, unless you're typing.
            onValueChanged: if (field.text === field.put) field.take()
            implicitWidth: line.controlWidth
            implicitHeight: Look.rowHeight
            leftPadding: Look.original ? 14 : Look.gap
            rightPadding: Look.original ? 14 : Look.gap
            enabled: line.usable
            selectByMouse: true
            maximumLength: 80
            font.family: Backend.fontFamily
            font.pixelSize: line.textSize
            color: line.fg(0.95)
            // Drawn in the style, as the popup's is. (One for each: see
            // Popup.qml. None: Qt's own.)
            cursorDelegate: Look.original ? null : ({ "acrylic": acrylicCaret, "brutal": brutalCaret, "neu": neuCaret })[Look.caret] ?? null
            Component { id: acrylicCaret; Caret {} }
            Component { id: brutalCaret; Caret {} }
            Component { id: neuCaret; Caret {} }
            selectionColor: Backend.accent
            selectedTextColor: Backend.accentText
            Accessible.name: line.row?.label ?? ""
            background: Face {
                field: true
                app: true
                hovered: field.hovered
                focused: field.activeFocus
                Rectangle {
                    visible: line.problem !== ""
                    anchors.fill: parent
                    radius: Look.brutal ? 0 : Look.original ? height / 2 : Look.radiusSmall
                    color: "transparent"
                    border.width: 2
                    border.color: Backend.error
                }
            }
            onActiveFocusChanged: if (activeFocus && (focusReason === Qt.TabFocusReason || focusReason === Qt.BacktabFocusReason)) line.reached(line)
            // Enter, or going elsewhere. What can't be used stays, to be put right.
            // (Another window taking the keyboard isn't that: you may be back.)
            onEditingFinished: if (field.Window.active) field.commit()
            // Esc first gives back what it was; then it closes the window.
            Keys.onEscapePressed: (event) => {
                event.accepted = text !== put
                line.settle("")
                take()
            }
        }
    }

    Component {
        id: buttonsPart
        Row {
            spacing: 10
            Repeater {
                model: line.row?.options?.length ?? 0
                delegate: PillButton {
                    id: pill
                    required property int index
                    readonly property var option: line.row?.options?.[index] ?? null
                    app: true
                    implicitHeight: Look.original ? 28 : Look.rowHeight
                    // Not by what it says, which changes: the words beside
                    // it would move.
                    readonly property real room: Math.min(300, line.width * 0.6)
                    width: (line.row?.options?.length ?? 1) < 2 ? room : (room - 10) * (index === 0 ? 0.6 : 0.4)
                    leftPadding: 12
                    rightPadding: 12
                    focusPolicy: Qt.StrongFocus
                    tracking: 0
                    text: option?.label ?? ""
                    enabled: line.usable && (option?.enabled ?? false)
                    opacity: enabled ? 1 : 0.45
                    onVisualFocusChanged: if (visualFocus) line.reached(line)
                    onClicked: line.act(option.act)
                }
            }
        }
    }

    Component {
        id: pickPart
        C.AbstractButton {
            id: pick
            readonly property var options: line.row?.options ?? []
            readonly property int selected: line.row?.selected ?? -1
            implicitWidth: line.controlWidth
            implicitHeight: Look.rowHeight
            leftPadding: Look.original ? 14 : Look.gap
            rightPadding: 30
            enabled: line.usable
            opacity: enabled ? 1 : 0.45
            focusPolicy: Qt.StrongFocus
            // (With nothing to choose, the list's one line says why.)
            text: options[selected]?.label ?? (options[0]?.act === -1 ? options[0].label : "")
            Accessible.role: Accessible.ComboBox
            Accessible.name: (line.row?.label ?? "") + ": " + text
            onVisualFocusChanged: if (visualFocus) line.reached(line)
            // What it offers is looked up when you make for it, so it's there
            // when the list opens: that doesn't change then.
            readonly property bool near: hovered || activeFocus
            onNearChanged: if (near && (line.row?.fresh ?? false)) Backend.settingsLook()
            onClicked: menu.opened ? menu.close() : menu.open()
            Keys.onDownPressed: menu.open()

            contentItem: Text {
                text: pick.text
                textFormat: Text.PlainText
                elide: Text.ElideRight
                verticalAlignment: Text.AlignVCenter
                font.family: Backend.fontFamily
                font.pixelSize: line.textSize
                color: line.fg(0.95)
                transform: Translate { x: face.shift; y: face.shift }
            }
            background: Item {
                Raised {
                    visible: !Look.original
                    anchors.fill: parent
                    // Down while the list is open, too.
                    sunk: pick.down || menu.opened
                    radius: Look.radiusSmall
                    depth: sunk ? Look.depthInset : Look.depthSmall
                    shadowed: !sunk && pick.enabled
                    ring: pick.visualFocus
                }
                Face {
                    id: face
                    visible: Look.original
                    anchors.fill: parent
                    hovered: pick.hovered
                    ringed: pick.visualFocus
                    down: pick.down || menu.opened
                }
                // A chevron, drawn: two strokes.
                Item {
                    x: parent.width - 24 + face.shift
                    y: parent.height / 2 - 3 + face.shift
                    width: 10
                    height: 6
                    Rectangle { x: -0.5; y: 2; width: 7; height: 1.5; rotation: 45; color: line.fg(0.72) }
                    Rectangle { x: 3.9; y: 2; width: 7; height: 1.5; rotation: -45; color: line.fg(0.72) }
                }
            }

            // The list: opens with the chosen one in view, and then stays as
            // it is. Pointing at an option only lights it up; the wheel, the
            // bar and the arrow keys scroll. It stays open after a click, so
            // voices can be tried one after another; Esc, or a click
            // elsewhere, closes it.
            C.Popup {
                id: menu

                readonly property int rowHeight: 30
                // As it was opened. Something else in the list (a mic
                // plugged in) waits until it's opened again; the same ones
                // in other words (a voice's download) show at once.
                property var options: []
                property int key: -1

                function acts(list) { return list.map(o => o.act).join() }
                function keyTo(i) {
                    menu.key = Math.max(0, Math.min(menu.options.length - 1, i))
                    list.positionViewAtIndex(menu.key, ListView.Contain)
                }
                function choose(i) {
                    const o = menu.options[i]
                    if (o && o.enabled) line.act(o.act)
                }

                // Room for a voice's licence, and its download.
                width: Math.max(pick.width, 410)
                height: Math.min(menu.options.length * menu.rowHeight, 300) + topPadding + bottomPadding
                padding: 6
                margins: 8
                modal: true
                dim: false
                focus: true
                closePolicy: C.Popup.CloseOnEscape | C.Popup.CloseOnPressOutside

                onAboutToShow: {
                    menu.options = pick.options
                    menu.key = pick.selected
                    const top = pick.mapToItem(null, 0, 0).y
                    menu.x = pick.width - menu.width
                    const below = pick.Window.window.height - top - pick.height - 12
                    menu.y = below >= menu.height || below >= top ? pick.height + 4 : -menu.height - 4
                    // Before it's seen, the chosen one is put in the middle.
                    const room = menu.options.length * menu.rowHeight - menu.availableHeight
                    list.contentY = Math.max(0, Math.min(room, pick.selected * menu.rowHeight - (menu.availableHeight - menu.rowHeight) / 2))
                }
                // While it's open the list stays where it is in the window: a
                // Style chosen in it lays that out anew, and the next one can
                // be tried. Seen to in each frame, once everything has its
                // place in it. Only when the window is made another size
                // does it go with its button.
                property point spot
                property size within
                function mark() {
                    menu.within = Qt.size(pick.Window.contentItem.width, pick.Window.contentItem.height)
                    menu.spot = pick.mapToItem(null, menu.x, menu.y)
                }
                onOpened: menu.mark()
                function hold() {
                    if (!menu.opened) return
                    // (The contents: the window can say its new size first.)
                    const all = pick.Window.contentItem
                    const at = pick.mapToItem(null, menu.x, menu.y)
                    if (all.width !== menu.within.width || all.height !== menu.within.height) {
                        menu.mark()
                    } else if (at.x !== menu.spot.x || at.y !== menu.spot.y) {
                        menu.x += menu.spot.x - at.x
                        menu.y += menu.spot.y - at.y
                    }
                }
                Connections {
                    target: pick.Window.window
                    enabled: menu.visible
                    function onAfterAnimating() { menu.hold() }
                }
                Connections {
                    target: pick
                    function onOptionsChanged() {
                        if (menu.visible && menu.acts(pick.options) === menu.acts(menu.options)) menu.options = pick.options
                    }
                }

                background: Item {
                    Rectangle {
                        visible: Look.original
                        anchors.fill: parent
                        radius: 12
                        color: Look.opaque(Look._mix(Backend.fg, Backend.bg, 0.06))
                        border.width: 1
                        border.color: line.fg(0.22)
                    }
                    Raised {
                        visible: !Look.original
                        anchors.fill: parent
                        fill: Look.popupFill
                        radius: Look.radiusSmall
                        depth: Look.depthSmall
                    }
                }

                contentItem: ListView {
                    id: list
                    clip: true
                    focus: true
                    model: menu.options.length
                    // Never follows a "current" one: only `keyTo` scrolls it.
                    currentIndex: -1
                    highlightFollowsCurrentItem: false
                    keyNavigationEnabled: false
                    boundsBehavior: Flickable.StopAtBounds
                    interactive: false
                    ScrollBy { view: list }
                    C.ScrollBar.vertical: C.ScrollBar {
                        policy: list.contentHeight > list.height ? C.ScrollBar.AlwaysOn : C.ScrollBar.AlwaysOff
                        contentItem: Rectangle {
                            implicitWidth: 5
                            radius: Look.brutal ? 0 : 2.5
                            color: line.fg(0.3)
                        }
                    }
                    Keys.onDownPressed: menu.keyTo(menu.key + 1)
                    Keys.onUpPressed: menu.keyTo(menu.key - 1)
                    Keys.onReturnPressed: menu.choose(menu.key)
                    Keys.onEnterPressed: menu.choose(menu.key)
                    Keys.onSpacePressed: menu.choose(menu.key)

                    delegate: C.AbstractButton {
                        id: option
                        required property int index
                        readonly property var value: menu.options[index] ?? null
                        readonly property bool chosen: menu.acts(pick.options) === menu.acts(menu.options) ? index === pick.selected : false
                        width: list.width
                        height: menu.rowHeight
                        focusPolicy: Qt.NoFocus
                        enabled: value?.enabled ?? false
                        text: value?.label ?? ""
                        Accessible.role: Accessible.ListItem
                        leftPadding: 24
                        rightPadding: 14
                        readonly property bool lit: option.hovered || option.index === menu.key
                        background: Rectangle {
                            radius: Look.original ? Look.radiusSmall : Look.brutal ? 0 : 4
                            color: !option.lit ? "transparent" : Look.original ? line.fg(option.down ? 0.16 : 0.09)
                                   : Look.wash(Look.accent, option.down ? 0.26 : 0.16)
                            Rectangle {
                                visible: option.chosen
                                x: 9
                                width: 6
                                height: 6
                                radius: Look.brutal ? 0 : 3
                                anchors.verticalCenter: parent.verticalCenter
                                color: Look.accent
                            }
                        }
                        contentItem: Text {
                            text: option.text
                            textFormat: Text.PlainText
                            elide: Text.ElideRight
                            verticalAlignment: Text.AlignVCenter
                            font.family: Backend.fontFamily
                            font.pixelSize: line.textSize
                            color: option.lit && option.enabled && !Look.original ? Look.popupLit : line.fg(option.enabled ? 0.95 : 0.4)
                        }
                        onClicked: {
                            menu.key = index
                            menu.choose(index)
                        }
                    }
                }
            }
        }
    }
}
