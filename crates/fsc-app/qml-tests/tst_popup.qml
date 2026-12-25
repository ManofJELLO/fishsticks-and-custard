import QtQuick
import QtTest
import dev.fsc.app

Item {
    id: stage
    width: 680
    height: 900

    Popup {
        id: popup
        width: 680
        height: implicitHeight
    }

    TestCase {
        id: t
        name: "Popup"
        when: windowShown

        property int nextKey: 0
        // The conversation as Rust has it.
        property var list: []

        function init() {
            Backend.busy = false
            Backend.calls = []
            Backend.historyClear()
            list = []
            if (popup.pastOpen) popup.togglePast()
            if (popup.expanded) popup.toggleSize()
            popup.focusEntry()
        }

        function block(kind, text, more) {
            return Object.assign({ key: ++nextKey, group: 1, kind: kind, text: text, shown: true, gap: 6, finished: false, reading: false,
                                   askId: "", action: "", below: false, detail: "", buttons: "", answered: false, note: "" }, more ?? {})
        }
        function insert(i, b) {
            list.splice(i, 0, b)
            Backend.historyInsert(i, JSON.stringify(b))
            return b
        }
        function add(b) { return insert(list.length, b) }
        function change(b, more) {
            Object.assign(b, more)
            Backend.historyUpdate(list.indexOf(b), JSON.stringify(b))
        }
        // As the controller does it: put in empty, then filled in.
        function ask(i, id) {
            const b = insert(i, block("ask", "BASH · ALLOW?"))
            change(b, { askId: id, action: "Run a command.", detail: "ls " + id, buttons: "ALLOW,ALWAYS,DENY" })
            Backend.scrollToEnd(false)
            return b
        }
        function settled() { waitForRendering(popup, 200); wait(30) }

        // Every item under `item` for which `f` holds.
        function find(item, f) {
            let found = f(item) ? [item] : []
            for (const c of item.children) found = found.concat(find(c, f))
            return found
        }
        function shownText(text) { return find(popup, i => i.text === text && i.visible)[0] }
        function buttons(label) { return find(popup, i => i.primary !== undefined && i.field === undefined && i.text === label && i.visible) }
        function view() { return find(popup, i => i.stick !== undefined)[0] }
        function yOf(item) { return item.mapToItem(popup, 0, 0).y }

        function longReply(lines) {
            let s = ""
            for (let i = 0; i < lines; i++) s += (i ? "\n" : "") + "Line " + i + " of an answer"
            return s
        }

        // A prompt is sent, and its reply is on the way, `lines` of it in.
        function turn(lines) {
            Backend.busy = true
            add(block("prompt", "› hello"))
            const reply = add(block("reply", longReply(lines), { shown: lines > 0 }))
            Backend.scrollToEnd(true)
            settled()
            return reply
        }

        function test_the_answer_that_allows_is_the_main_one_in_every_language() {
            const reply = turn(0)
            const b = insert(1, block("ask", "BASH · ERLAUBEN?"))
            change(b, { askId: "1", action: "x", buttons: "ERLAUBEN,IMMER,ABLEHNEN" })
            settled()
            compare(buttons("ERLAUBEN")[0].primary, true)
            compare(buttons("IMMER")[0].primary, false)
            compare(buttons("ABLEHNEN")[0].primary, false)
        }

        function test_a_question_comes_into_view() {
            turn(60)
            ask(1, "1")
            settled()
            const allow = buttons("ALLOW")[0], v = view()
            verify(yOf(allow) >= yOf(v), "above the view: " + yOf(allow))
            verify(yOf(allow) + allow.height <= yOf(v) + v.height, "below the view: " + yOf(allow))
        }

        function test_the_answers_stay_put_while_a_question_waits() {
            const reply = turn(4)
            const first = ask(1, "1")
            settled()
            const allow = buttons("ALLOW")[0]
            const y = yOf(allow)
            // Another tool at work, a second question, and more of the reply.
            for (let i = 0; i < 8; i++) insert(2, block("tool", "SEARCH " + i))
            Backend.scrollToEnd(false)
            settled()
            compare(yOf(allow), y)
            const second = ask(list.length - 1, "2")
            settled()
            compare(yOf(allow), y)
            change(reply, { text: longReply(40) })
            Backend.scrollToEnd(false)
            settled()
            compare(yOf(allow), y)
            // Answered: the next question comes into view…
            change(first, { buttons: "", answered: true, note: "ALLOWED" })
            settled()
            const next = buttons("ALLOW")
            compare(next.length, 1)
            const v = view()
            verify(yOf(next[0]) >= yOf(v) && yOf(next[0]) + next[0].height <= yOf(v) + v.height)
            // …and after the last, the end.
            change(second, { buttons: "", answered: true, note: "ALLOWED" })
            settled()
            verify(v.atEnd())
            change(reply, { text: longReply(60) })
            settled()
            verify(v.atEnd())
        }

        function test_a_report_asked_for_comes_into_view_whole_or_by_its_buttons() {
            add(block("reply", longReply(40), { finished: true }))
            settled()
            const b = add(block("ask", "PERFORMANCE REPORT"))
            change(b, { askId: "fsc-report-1", action: "Send this?", below: true, detail: longReply(60), buttons: "SEND,DON'T SEND" })
            Backend.scrollToEnd(true)
            settled()
            const send = buttons("SEND")[0], v = view()
            verify(yOf(send) >= yOf(v) && yOf(send) + send.height <= yOf(v) + v.height)
            // What it asks is by the buttons, under the long detail.
            const asks = shownText("Send this?")
            verify(yOf(asks) >= yOf(v) && yOf(asks) < yOf(send))
        }

        function test_reading_further_up_stays_put() {
            const old = add(block("reply", longReply(40), { finished: true }))
            const reply = turn(0)
            const v = view()
            v.contentY = 100
            settled()
            compare(v.stick, false)
            // Tool lines come before the reply, which has nothing to show yet.
            insert(2, block("tool", "SEARCH"))
            settled()
            compare(v.contentY, 100)
            insert(3, block("tool", "SEARCH"))
            settled()
            compare(v.contentY, 100)
            // A line put in above moves the view with it.
            const y = yOf(shownText(old.text))
            insert(0, block("note", "— NOTE —"))
            settled()
            compare(yOf(shownText(old.text)), y)
        }

        function test_a_highlight_lasts_while_the_reply_grows() {
            const reply = turn(3)
            const line = shownText(reply.text)
            line.select(0, 6)
            compare(line.selectedText, "Line 0")
            change(reply, { text: longReply(5) })
            settled()
            compare(line.text, reply.text)
            compare(line.selectedText, "Line 0")
            keyClick(Qt.Key_C, Qt.ControlModifier)
            compare(Backend.calls, [["copyText", "Line 0"]])
        }

        function test_ctrl_c_copies_no_highlight_you_cant_see() {
            const reply = turn(3)
            shownText(reply.text).select(0, 6)
            popup.togglePast()
            settled()
            keyClick(Qt.Key_C, Qt.ControlModifier)
            compare(Backend.calls, [["stopAll"]])
        }

        function test_text_from_outside_isnt_markup() {
            Backend.meta = "<b>BOLD</b>"
            compare(shownText(Backend.meta).textFormat, Text.PlainText)
            Backend.meta = ""
        }
    }
}
