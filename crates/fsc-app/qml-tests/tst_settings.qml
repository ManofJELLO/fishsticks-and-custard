import QtQuick
import QtTest
import dev.fsc.app

Item {
    id: stage
    width: 200
    height: 200

    Settings { id: maker }
    Window { id: other; width: 100; height: 100 }

    TestCase {
        id: t
        name: "Settings"
        when: windowShown

        // Twelve voices, the ninth chosen.
        property int chosen: 8
        property string busy: ""
        property bool restart: false
        property string phrase: "custard fish"
        property var mics: ["System default", "USB"]

        function voices() {
            const all = []
            for (let i = 0; i < 24; i++) all.push({ label: "Voice " + i + (i === t.chosen ? t.busy : ""), enabled: true, act: 100 + i })
            return all
        }
        function send() {
            Backend.settings = JSON.stringify({ restart: t.restart, pages: [
                { title: "Talking", rows: [
                    { kind: "text", label: "Wake phrase", note: "What you say.", enabled: true, act: 1, value: t.phrase },
                    { kind: "switch", label: "Interrupt", note: "", enabled: true, act: 2, on: true },
                    { kind: "pick", label: "Microphone", note: "", enabled: true, fresh: true, selected: 0,
                      options: t.mics.map((m, i) => ({ label: m, enabled: true, act: 50 + (m === "USB" ? 1 : m === "New" ? 2 : 0) })) },
                    { kind: "buttons", label: "My voice", note: "", enabled: true,
                      options: [{ label: "Learn", enabled: true, act: 3 }, { label: "Forget", enabled: false, act: 4 }] },
                ] },
                { title: "Replies", rows: Array.from({ length: 14 }, (_, i) =>
                    ({ kind: "pick", label: "Voice " + i, note: "", enabled: true, selected: t.chosen, options: t.voices() })) },
            ] })
        }

        function init() {
            t.chosen = 8
            t.busy = ""
            t.restart = false
            t.phrase = "custard fish"
            t.mics = ["System default", "USB"]
            Backend.problem = ""
            send()
            Backend.showSettings()
            tryVerify(() => maker.window && maker.window.visible)
            waitForRendering(maker.window.contentItem, 300)
            tryVerify(() => maker.window.active)
            Backend.calls = []
        }
        function cleanup() {
            Backend.style = "original"
            if (maker.window) maker.window.close()
            tryVerify(() => maker.window === null)
        }

        function find(item, f) {
            let found = f(item) ? [item] : []
            for (const c of item.children) found = found.concat(find(c, f))
            return found
        }
        function rows() { return find(maker.window.contentItem, i => i.controlWidth !== undefined) }
        function control(n) { return find(rows()[n], i => i.sourceComponent !== undefined)[0].item }
        function menuOf(c) { return c.data.concat(Array.from(c.resources)).find(o => o.rowHeight !== undefined) }
        function tabs() { return find(maker.window.contentItem, i => i.chosen !== undefined && i.Accessible.role === Accessible.PageTab) }
        function view() { return find(maker.window.contentItem, i => i.reveal !== undefined)[0] }

        function test_a_switch_says_what_was_asked() {
            mouseClick(control(1))
            compare(Backend.calls, [["settingsAct", 2, ""]])
        }

        function test_only_buttons_that_can_be_used_do_anything() {
            const pills = find(rows()[3], i => i.primary !== undefined && i.option !== undefined)
            compare(pills.length, 2)
            mouseClick(pills[1])
            compare(Backend.calls, [])
            mouseClick(pills[0])
            compare(Backend.calls, [["settingsAct", 3, ""]])
        }

        function test_typed_text_is_taken_on_enter_and_a_bad_one_is_kept() {
            const field = control(0)
            mouseClick(field)
            field.text = "hey you"
            keyClick(Qt.Key_Return)
            compare(Backend.calls, [["settingsAct", 1, "hey you"]])
            Backend.problem = "too short"
            field.text = "x"
            keyClick(Qt.Key_Return)
            compare(rows()[0].problem, "too short")
            compare(maker.window.problem, "too short")
            compare(field.text, "x")
            // Esc gives back what it was, and leaves the window up.
            keyClick(Qt.Key_Escape)
            compare(field.text, "custard fish")
            compare(rows()[0].problem, "")
            compare(maker.window.problem, "")
            verify(maker.window.visible)
            keyClick(Qt.Key_Escape)
            tryVerify(() => maker.window === null)
            compare(Backend.calls[Backend.calls.length - 1], ["settingsClosed"])
        }

        function test_whats_being_typed_counts_when_the_window_closes() {
            const field = control(0)
            mouseClick(field)
            field.text = "hey you"
            maker.window.close()
            compare(Backend.calls[0], ["settingsAct", 1, "hey you"])
        }

        function test_whats_wrong_moves_nothing() {
            const at = () => rows().map(r => r.mapToItem(null, 0, 0).y + ":" + r.height).join()
            const before = at()
            Backend.problem = "a long story about what is wrong with this, ".repeat(6)
            mouseClick(control(1))
            waitForRendering(maker.window.contentItem, 300)
            verify(maker.window.problem !== "")
            compare(at(), before)
        }

        // Another window has the keyboard: what's half typed waits.
        function test_half_typed_text_waits_while_youre_elsewhere() {
            const field = control(0)
            mouseClick(field)
            field.text = "hey"
            other.show()
            other.requestActivate()
            tryVerify(() => !maker.window.active)
            compare(Backend.calls, [])
            compare(field.text, "hey")
            maker.window.requestActivate()
            tryVerify(() => maker.window.active)
            compare(Backend.calls, [["settingsSeen"]])
            field.text = "hey you"
            keyClick(Qt.Key_Return)
            compare(Backend.calls[1], ["settingsAct", 1, "hey you"])
            other.close()
        }

        // Closed from the taskbar, say.
        function test_half_typed_text_counts_when_closed_from_elsewhere() {
            mouseClick(control(0))
            control(0).text = "hey you"
            other.show()
            other.requestActivate()
            tryVerify(() => !maker.window.active)
            maker.window.close()
            compare(Backend.calls[0], ["settingsAct", 1, "hey you"])
            other.close()
        }

        function test_a_field_you_left_as_it_was_shows_whats_changed_elsewhere() {
            const field = control(0)
            mouseClick(field)
            field.text = "hey you"
            t.phrase = "hey you"
            send()
            keyClick(Qt.Key_Return)
            compare(Backend.calls, [["settingsAct", 1, "hey you"]])
            t.phrase = "hey fish"
            send()
            compare(field.text, "hey fish")
            mouseClick(control(1))
            compare(Backend.calls.slice(1), [["settingsAct", 2, ""]])
        }

        function test_microphones_are_looked_up_before_the_list_opens() {
            const pick = control(2)
            // By the pointer coming near, or (a finger) by the press. (Which
            // of the two it is here depends on Qt's version.)
            mouseMove(pick, 20, 10)
            mousePress(pick, 20, 10)
            tryVerify(() => Backend.calls.length > 0)
            compare(Backend.calls[0], ["settingsLook"])
            verify(!menuOf(pick).visible)
            mouseRelease(pick, 20, 10)
            tryVerify(() => menuOf(pick).opened)
            menuOf(pick).close()
        }

        function test_a_change_from_elsewhere_doesnt_make_the_rows_anew() {
            const before = rows()
            const field = control(0)
            t.phrase = "computer"
            t.restart = true
            send()
            compare(rows(), before)
            compare(control(0), field)
            compare(field.text, "computer")
        }

        // Opens on the chosen one, and pointing at others doesn't scroll it.
        function test_a_list_keeps_still() {
            mouseClick(tabs()[1])
            wait(50)
            const pick = control(0)
            mouseClick(pick)
            const menu = menuOf(pick)
            tryVerify(() => menu.opened)
            const list = menu.contentItem
            const at = list.contentY
            verify(at > 0)
            const y = t.chosen * menu.rowHeight - at
            verify(y >= 0 && y + menu.rowHeight <= list.height, "the chosen one is in view: " + y)
            for (const y of [1, 20, 80, list.height - 2, list.height / 2, 1]) {
                mouseMove(list, 40, y)
                wait(20)
                compare(list.contentY, at)
            }
            // A click chooses, and it stays up, where it was, to try another.
            mouseClick(list, 40, 5)
            compare(Backend.calls.length, 1)
            const n = Backend.calls[0][1] - 100
            compare(n, Math.floor((at + 5) / menu.rowHeight))
            t.chosen = n
            t.busy = " · downloading 5%"
            send()
            verify(menu.opened)
            compare(list.contentY, at)
            compare(menu.options[n].label, "Voice " + n + " · downloading 5%")
            // Esc closes the list, not the window.
            keyClick(Qt.Key_Escape)
            tryVerify(() => !menu.visible)
            verify(maker.window.visible)
        }

        // In each of HyprCustard's styles it's laid out as HyprCustard is,
        // and does the same.
        function test_a_style_changes_only_the_look() {
            const before = rows()
            for (const style of ["neumorphic", "neubrutalism", "acrylic", "original"]) {
                Backend.style = style
                waitForRendering(maker.window.contentItem, 300)
                compare(rows(), before)
                const pages = maker.window.contentItem
                for (const r of before) {
                    const at = r.mapToItem(pages, 0, 0)
                    verify(at.x > tabs()[0].mapToItem(pages, tabs()[0].width, 0).x, style)
                    verify(at.x + r.width < pages.width, style)
                    verify(r.width > r.controlWidth + 100, style)
                }
                Backend.calls = []
                mouseClick(control(1))
                compare(Backend.calls, [["settingsAct", 2, ""]], style)
                const again = find(pages, i => i.primary !== undefined && i.text === "Restart")[0]
                Backend.calls = []
                mouseClick(again)
                compare(Backend.calls, [["settingsRestart"]], style)
            }
        }

        // Styles are tried one after another from an open list, while the
        // window is laid out anew round it.
        function test_an_open_list_stays_put_as_the_style_changes() {
            const pick = control(2)
            mouseClick(pick)
            const menu = menuOf(pick)
            tryVerify(() => menu.opened)
            const at = () => menu.contentItem.mapToItem(null, 0, 0)
            const was = at(), button = pick.mapToItem(null, 0, 0)
            for (const style of ["neumorphic", "neubrutalism", "acrylic", "original"]) {
                Backend.style = style
                wait(50)
                compare(at(), was, style)
                if (style === "acrylic") verify(pick.mapToItem(null, 0, 0).y !== button.y)
            }
            // The window is made wider: the list goes with its button, and
            // stays there.
            maker.window.width += 100
            tryVerify(() => at().x === was.x + 100)
            wait(50)
            Backend.style = "acrylic"
            wait(50)
            compare(at().x, was.x + 100)
            maker.window.width -= 100
            menu.close()
        }

        function test_an_open_list_waits_with_new_options() {
            const pick = control(2)
            mouseClick(pick)
            const menu = menuOf(pick)
            tryVerify(() => menu.opened)
            t.mics = ["System default", "New", "USB"]
            send()
            compare(menu.options.length, 2)
            menu.close()
            tryVerify(() => !menu.visible)
            mouseClick(pick)
            tryVerify(() => menu.opened)
            compare(menu.options.length, 3)
            menu.close()
        }

        function test_the_page_scrolls_only_when_asked() {
            mouseClick(tabs()[1])
            wait(50)
            waitForRendering(maker.window.contentItem, 300)
            const v = view()
            verify(v.contentHeight > v.height)
            mouseWheel(v, 100, 100, 0, -240)
            tryVerify(() => v.contentY > 0)
            tryVerify(() => !v.moving)
            const at = v.contentY
            t.chosen = 3
            send()
            wait(50)
            compare(v.contentY, at)
            // Another page starts at its top.
            mouseClick(tabs()[0])
            compare(v.contentY, 0)
        }

        // By a finger too, though it starts on a control.
        function test_the_page_scrolls_by_touch() {
            mouseClick(tabs()[1])
            wait(50)
            waitForRendering(maker.window.contentItem, 300)
            const v = view()
            const on = control(4)
            Backend.calls = []
            const touch = touchEvent(on)
            touch.press(0, on, 20, 10).commit()
            for (let y = 0; y >= -120; y -= 20) touch.move(0, on, 20, 10 + y).commit()
            touch.release(0, on, 20, -110).commit()
            verify(v.contentY > 0)
            compare(Backend.calls, [])
        }

        // With the Tab key, you can see which button you're at.
        function test_a_button_shows_it_has_the_keyboard() {
            const learn = find(rows()[3], i => i.primary !== undefined && i.option !== undefined)[0]
            mouseClick(control(1))
            verify(!learn.background.ringed)
            keyClick(Qt.Key_Tab)
            keyClick(Qt.Key_Tab)
            verify(learn.activeFocus)
            verify(learn.background.ringed)
        }

        function test_restart() {
            const again = find(maker.window.contentItem, i => i.primary !== undefined && i.text === "Restart")[0]
            mouseClick(again)
            compare(Backend.calls, [["settingsRestart"]])
        }
    }
}
