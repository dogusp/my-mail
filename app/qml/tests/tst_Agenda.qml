import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The agenda and the chosen event (DESIGN §3.15; ARCHITECTURE §9.10).
TestCase {
    id: testCase

    name: "Agenda"
    width: 1100
    height: 760
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Row {
            id: host

            property alias agenda: agenda
            property alias details: details
            property alias list: list
            property alias pane: pane
            property int wanted: 0
            property int backs: 0

            Core.Agenda { id: agenda }
            Core.AgendaDetails { id: details }
            AgendaList {
                id: list

                width: 384
                height: 720
                agenda: agenda
                onDetailsRequested: host.wanted += 1
            }
            AgendaMeeting {
                id: pane

                width: 640
                height: 720
                details: details
                onBackRequested: host.backs += 1
            }
        }
    }

    function make(): var {
        const host = createTemporaryObject(hostComponent, testCase)
        host.agenda.fill()
        waitForRendering(host)
        host.agenda.calls = []
        return host
    }

    function part(owner: var, name: string): var {
        const found = findChild(owner, name)
        verify(found, name)
        return found
    }

    function row(host: var, index: int): var {
        return part(host.list, "agendaRow" + index)
    }

    // The view is there before the core has said anything.
    function test_the_keys_work_when_the_rows_come_later() {
        const host = createTemporaryObject(hostComponent, testCase)
        compare(part(host.list, "agendaControl").focusRow, -1)
        host.agenda.fill()
        const control = part(host.list, "agendaControl")
        compare(control.focusRow, 1)
        control.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        compare(host.agenda.currentRow, 1)
    }

    function test_the_rows() {
        const host = make()
        compare(part(host.list, "agendaDate").text, "Tuesday 15 December")
        compare(part(row(host, 0), "agendaDay").text, "Today")
        compare(part(row(host, 1), "agendaAllDay").text, "All day")
        compare(part(row(host, 1), "agendaTitle").text, "Release week 2.4")
        const past = part(row(host, 2), "agendaTitle")
        verify(Qt.colorEqual(past.color, Theme.muted))
        compare(past.font.weight, Theme.weightRegular)
        compare(part(row(host, 4), "agendaTitle").font.weight, Theme.weightMedium)
        verify(part(row(host, 4), "agendaJoin").visible)
        verify(!part(row(host, 5), "agendaJoin").visible)
        verify(part(row(host, 5), "agendaOverlap").visible)
        verify(!part(row(host, 4), "agendaOverlap").visible)
        verify(Qt.colorEqual(part(row(host, 3), "agendaNow").color, Theme.accent))
        compare(row(host, 3).Accessible.name, "Now, 09:48")
        compare(row(host, 0).Accessible.role, Accessible.Heading)
    }

    // The times have one column, and a longer clock makes it wider in every row.
    function test_the_column_of_the_times() {
        const host = make()
        compare(row(host, 4).timeWidth, Theme.agendaTimeWidth)
        host.agenda.widestTime = "10:00 AM"
        verify(row(host, 4).timeWidth > Theme.agendaTimeWidth)
        compare(row(host, 1).timeWidth, row(host, 4).timeWidth)
        for (const at of [2, 4, 5])
            verify(part(row(host, at), "agendaStart").implicitWidth <= row(host, at).timeWidth)
    }

    function test_the_keys() {
        const host = make()
        host.list.focusList(Qt.TabFocusReason)
        const control = part(host.list, "agendaControl")
        verify(control.activeFocus)
        verify(row(host, 1).focusShown)
        keyClick(Qt.Key_Down)
        compare(host.agenda.currentRow, 1)
        keyClick(Qt.Key_Down)
        compare(host.agenda.currentRow, 2)
        // The now line is passed over, and so is a day's heading.
        keyClick(Qt.Key_Down)
        compare(host.agenda.currentRow, 4)
        for (let at = 0; at < 4; ++at)
            keyClick(Qt.Key_Down)
        compare(host.agenda.currentRow, 9)
        keyClick(Qt.Key_Up)
        compare(host.agenda.currentRow, 7)
        keyClick(Qt.Key_End)
        compare(host.agenda.currentRow, 14)
        keyClick(Qt.Key_Down)
        compare(host.agenda.currentRow, 14)
        keyClick(Qt.Key_Home)
        compare(host.agenda.currentRow, 1)
        keyClick(Qt.Key_Up)
        compare(host.agenda.currentRow, 1)
        keyClick(Qt.Key_Return)
        compare(host.wanted, 1)
    }

    function test_a_page_down_moves_by_what_is_seen() {
        const host = make()
        host.list.height = 260
        host.list.focusList(Qt.TabFocusReason)
        keyClick(Qt.Key_Home)
        keyClick(Qt.Key_PageDown)
        const at = host.agenda.currentRow
        verify(at > 2 && at < 14, at)
        for (let i = 0; i < 5; ++i)
            keyClick(Qt.Key_PageDown)
        compare(host.agenda.currentRow, 14)
        for (let i = 0; i < 6; ++i)
            keyClick(Qt.Key_PageUp)
        compare(host.agenda.currentRow, 1)
    }

    function test_the_pointer() {
        const host = make()
        mouseClick(part(row(host, 5), "agendaTitle"))
        compare(host.agenda.currentRow, 5)
        verify(part(row(host, 5), "agendaSelection").visible)
        verify(!row(host, 5).focusShown)
        // Join does not choose the row.
        mouseClick(part(row(host, 4), "agendaJoin"))
        compare(host.agenda.calls, ["selectRow 5", "join 4"])
        // Neither a heading nor the now line can be chosen.
        mouseClick(row(host, 0))
        mouseClick(row(host, 3))
        compare(host.agenda.currentRow, 5)
    }

    function test_two_more_opens() {
        const host = make()
        host.list.focusList(Qt.TabFocusReason)
        host.agenda.selectRow(10)
        keyClick(Qt.Key_Down)
        compare(host.agenda.currentRow, 11)
        keyClick(Qt.Key_Return)
        verify(host.agenda.calls.includes("showMore 11"))
        compare(host.wanted, 0)
        tryVerify(() => findChild(host.list, "agendaRow12") !== null && !host.agenda.isMore(11))
        waitForRendering(host.list)
        compare(part(row(host, 11), "agendaTitle").text, "Office party")
        verify(row(host, 12).groupEnd)
    }

    function test_the_present_time_stands_a_third_from_the_top() {
        const host = make()
        host.list.height = 260
        const rows = part(host.list, "agendaRows")
        host.agenda.revealRequested(7)
        tryVerify(() => Math.abs(row(host, 7).y - rows.contentY - rows.height * Theme.nowLinePlace) < 1)
        // The first rows cannot go lower than they are.
        host.agenda.revealRequested(1)
        tryVerify(() => rows.contentY === rows.originY)
    }

    function test_a_day_without_a_meeting() {
        const host = make()
        host.agenda.fillNothing()
        waitForRendering(host.list)
        compare(part(row(host, 1), "agendaNothing").text, "Nothing today")
        compare(part(row(host, 1), "agendaNothingNote").text, "The next meeting is tomorrow at 09:30.")
        compare(host.agenda.nextRow(-1, 1), 3)
    }

    function test_pages_data() {
        return [
            { tag: "loading", action: false },
            { tag: "offline", action: true },
            { tag: "failed", action: true },
            { tag: "none", action: false }
        ]
    }

    function test_pages(data) {
        const host = make()
        host.agenda.page(data.tag)
        const page = part(host.list, "agendaPage")
        verify(page.visible)
        verify(!part(host.list, "agendaControl").visible)
        const button = part(host.list, "emptyPictureAction")
        compare(button.visible, data.action)
        host.list.focusList(Qt.TabFocusReason)
        if (data.action) {
            verify(button.activeFocus)
            keyClick(Qt.Key_Return)
            tryCompare(host.agenda, "calls", ["tryAgain"])
        } else {
            // The keyboard is seen, and a screen reader hears what stands there.
            const words = part(host.list, "agendaWords")
            verify(words.visible && words.activeFocus)
            verify(part(words, "focusRing").visible)
            compare(words.Accessible.name, data.tag === "none"
                ? "No calendar. None of your accounts has one that my-mail can read." : "Loading your agenda…")
        }
        compare(page.glyph, data.tag === "offline" ? "empty-offline" : "empty-agenda")
    }

    // The keyboard goes along when the agenda loads and when nothing is left in it, with its ring or without.
    function test_the_keyboard_is_never_on_what_is_hidden_data() {
        return [
            { tag: "keyboard", reason: Qt.TabFocusReason, ring: true },
            { tag: "pointer", reason: Qt.OtherFocusReason, ring: false }
        ]
    }

    function test_the_keyboard_is_never_on_what_is_hidden(data) {
        const host = make()
        const list = part(host.list, "agendaControl")
        const words = part(host.list, "agendaWords")
        host.agenda.page("loading")
        host.list.focusList(data.reason)
        verify(words.activeFocus)
        host.agenda.fill()
        tryVerify(() => list.activeFocus)
        compare(list.visualFocus, data.ring)
        host.agenda.page("none")
        tryVerify(() => words.activeFocus)
        compare(words.visualFocus, data.ring)
        host.agenda.page("failed")
        tryVerify(() => part(host.list, "emptyPictureAction").activeFocus)
        // Not when it was somewhere else.
        host.pane.focusPane(Qt.TabFocusReason)
        host.agenda.fill()
        wait(0)
        verify(host.pane.activeFocus && !list.activeFocus)
    }

    function test_the_details_of_nothing_have_the_keyboard_in_sight() {
        const host = make()
        host.pane.focusPane(Qt.TabFocusReason)
        const words = part(host.pane, "agendaMeetingWords")
        verify(words.visible && words.activeFocus && part(words, "focusRing").visible)
        compare(words.Accessible.name, "Select a meeting to see its details")
        host.details.fill()
        tryVerify(() => part(host.pane, "detailsJoin").activeFocus || part(host.pane, "agendaScroller").activeFocus)
        host.details.state = "gone"
        tryVerify(() => words.activeFocus)
        compare(words.Accessible.name, "This meeting isn't in your calendar any more.")
    }

    // The core tells the time only while the agenda is seen.
    function test_the_core_knows_when_it_is_seen() {
        const host = make()
        host.list.visible = false
        host.list.visible = true
        compare(host.agenda.calls, ["setShown false", "setShown true"])
    }

    function test_the_details() {
        const host = make()
        verify(part(host.pane, "agendaNoEvent").visible)
        verify(!part(host.pane, "agendaScroller").visible)
        host.details.fill()
        waitForRendering(host.pane)
        verify(!part(host.pane, "agendaNoEvent").visible)
        compare(part(host.pane, "agendaDetailsTitle").text, "Weekly stand-up")
        compare(part(part(host.pane, "detailsWhen"), "factWords").text, "Today, 10:00–10:15 · in 12 min")
        compare(part(host.pane, "detailsPlace").glyph, "video")
        host.details.repeatsText = ""
        verify(!part(host.pane, "detailsRepeats").visible)
        compare(part(host.pane, "personAnswer").text, "Organiser")
        host.details.state = "gone"
        compare(part(host.pane, "agendaNoEvent").text, "This meeting isn't in your calendar any more.")
    }

    function test_the_acts_of_the_details() {
        const host = make()
        host.details.fill()
        waitForRendering(host.pane)
        host.pane.focusPane(Qt.TabFocusReason)
        verify(part(host.pane, "detailsJoin").activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(host.details, "calls", ["join"])
        const copy = part(host.pane, "detailsCopyLink")
        const width = copy.width
        mouseClick(copy)
        compare(copy.text, "Copied")
        compare(copy.width, width)
        mouseClick(part(host.pane, "mailEveryone"))
        mouseClick(part(host.pane, "openInBrowser"))
        compare(host.details.calls, ["join", "copyLink", "mailEveryone", "openInBrowser"])
        keyClick(Qt.Key_Escape)
        compare(host.backs, 1)
    }

    // Nobody was invited, so nothing stands at the left of the bar.
    function test_the_button_at_the_right_stands_in_the_middle_alone_too() {
        const host = make()
        host.details.fill()
        const bar = part(host.pane, "agendaToolbar")
        const button = part(host.pane, "openInBrowser")
        const middle = () => button.mapToItem(bar, 0, button.height / 2).y
        for (const several of [true, false]) {
            host.details.canMailEveryone = several
            waitForRendering(host.pane)
            compare(part(host.pane, "mailEveryone").visible, several)
            fuzzyCompare(middle(), bar.height / 2, 0.5)
        }
    }

    function test_narrow_details() {
        const host = make()
        host.details.fill()
        host.pane.width = 260
        waitForRendering(host.pane)
        verify(!part(host.pane, "openInBrowser").visible)
        verify(part(host.pane, "openInBrowserIcon").visible)
        const name = part(host.pane, "personName")
        verify(name.width > 40)
        verify(!part(host.pane, "agendaDetailsTitle").truncated)
    }

    function test_the_details_scroll_with_the_keys() {
        const host = make()
        host.details.fill()
        host.details.joinable = false
        host.pane.height = 240
        waitForRendering(host.pane)
        const scroller = part(host.pane, "agendaScroller")
        host.pane.focusPane(Qt.TabFocusReason)
        verify(scroller.activeFocus)
        keyClick(Qt.Key_Down)
        compare(scroller.contentY, Theme.space40)
        keyClick(Qt.Key_End)
        compare(scroller.contentY, scroller.contentHeight - scroller.height)
        host.details.replaced()
        compare(scroller.contentY, 0)
    }

    function test_long_and_right_to_left_titles() {
        const host = make()
        host.agenda.setProperty(4, "title", "ישיבת צוות שבועית על התקציב לשנה הבאה ועל כל מה שנשאר פתוח מהשנה")
        waitForRendering(host.list)
        const title = part(row(host, 4), "agendaTitle")
        verify(title.truncated)
        compare(title.effectiveHorizontalAlignment, Text.AlignLeft)
        const join = part(row(host, 4), "agendaJoin")
        verify(title.mapToItem(host.list, title.width, 0).x <= join.mapToItem(host.list, 0, 0).x)
    }
}
