pragma ComponentBehavior: Bound

import QtQuick
import QtTest
import MyMail
import "mock" as Core

// An event and the form of one in windows of their own (DESIGN §3.28, §3.29).
TestCase {
    id: testCase

    name: "EventWindow"
    width: 300
    height: 200
    visible: true
    when: windowShown

    Component {
        id: eventComponent

        EventWindow {
            property int asked: 0

            visible: true
            details: Core.EventDetails {}
            question: Core.CalendarQuestion {}
            target: Core.CalendarTarget {}
            meetingProposal: Core.MeetingProposal {}
            onCloseRequested: asked += 1
        }
    }
    Component {
        id: noticeComponent

        CalendarNotice {
            width: 280
            notice: ({ icon: "warning", title: "Were the others told?", text: "my-mail isn't sure." })
        }
    }
    Component {
        id: formComponent

        EventFormWindow {
            visible: true
            owner: "5"
            parts: EventFormParts {
                form: Core.EventDraft { formId: "5" }
                repeat: Core.EventRepeat {}
                startDay: Core.EventDay {}
                endDay: Core.EventDay { end: "end" }
                untilDay: Core.EventDay { end: "until" }
                zones: Core.EventZones {}
                people: Core.EventGuests {}
                optionalPeople: Core.EventGuests { field: "optional" }
                words: Core.EventWords {}
                suggestions: Core.EventSuggestions {}
                files: Core.EventDraftFiles {}
                freeTimes: Core.FreeTimes {}
            }
            question: Core.CalendarQuestion {}
        }
    }

    function init() {
        Session.reset()
        failOnWarning(/TypeError|ReferenceError|Binding loop/)
        // The window of the test before is gone, and the keyboard back: else it still wanders while the next one has it.
        testCase.Window.window.requestActivate()
        tryCompare(testCase.Window, "active", true)
    }
    function cleanupTestCase() {
        Session.reset()
    }
    function part(owner: var, name: string): var {
        const found = findChild(owner, name) ?? (owner.contentItem ? findChild(owner.contentItem, name) : null)
        verify(found, name)
        return found
    }
    function open(component: Component): var {
        const window = createTemporaryObject(component, testCase)
        window.requestActivate()
        tryCompare(window, "active", true)
        return window
    }

    function test_an_event_has_its_people_beside_it() {
        const window = open(eventComponent)
        window.details.show("review", true)
        waitForRendering(window.page)
        compare(window.width, Theme.messageWindowWidth)
        compare(window.title, window.details.title)
        tryCompare(window.page, "activeFocus", true)
        const aside = part(window, "eventAside")
        verify(aside.visible)
        const left = aside.mapToItem(window.page, 0, 0).x
        verify(left > part(window, "eventPageTitle").mapToItem(window.page, 0, 0).x)
        verify(part(window, "person0").mapToItem(window.page, 0, 0).x >= left)
        window.width = 520
        // Under the text where there is no room beside it.
        tryVerify(() => part(window, "eventPeople").mapToItem(window.page, 0, 0).x < 100)
    }

    // The page gives the keyboard to its first button, or to the one of its bar that was used last: neither takes a press that was meant for
    // what was there before.
    function test_a_quick_second_press_neither_answers_nor_deletes_data(): var {
        return [{ tag: "answers", shows: "invitationInFull", button: "action-accept", call: "act accept" },
                { tag: "deletes", shows: "own", button: "tool-delete", call: "act delete" }]
    }
    function test_a_quick_second_press_neither_answers_nor_deletes(data: var) {
        const window = open(eventComponent)
        window.details.show(data.shows, true)
        waitForRendering(window.page)
        const button = part(window, data.button)
        // Used before, it is the one of the bar the keyboard comes back to.
        button.forceActiveFocus(Qt.TabFocusReason)
        part(window, "eventPageTitle").forceActiveFocus(Qt.TabFocusReason)
        window.details.calls = []
        window.page.focusPage(Qt.TabFocusReason)
        verify(button.activeFocus)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(button.hold.gap + 20)
        compare(window.details.calls, [])
        keyClick(Qt.Key_Return)
        tryCompare(window.details, "calls", [data.call])
    }

    function test_it_closes_with_its_key_and_not_with_escape() {
        const window = open(eventComponent)
        window.details.show("standUp", true)
        keyClick(Qt.Key_Escape)
        compare(window.asked, 0)
        keyClick(Qt.Key_W, Qt.ControlModifier)
        compare(window.asked, 1)
        // The core lets it go first.
        window.close()
        compare(window.asked, 2)
        verify(window.visible)
        window.released = true
        window.close()
        tryCompare(window, "visible", false)
    }

    function test_its_menu_moves_it() {
        const window = open(eventComponent)
        window.details.show("own", true)
        waitForRendering(window.page)
        const more = part(window, "tool-more")
        mouseClick(more)
        const menu = part(window, "eventWindowMenu")
        tryCompare(menu, "opened", true)
        mouseClick(part(menu, "menu-move"))
        tryCompare(menu, "visible", false)
        compare(window.details.calls, ["openMenu more", "runMenu move"])
        tryCompare(window.target, "calls", ["open"])
        keyClick(Qt.Key_Escape)
        keyClick(Qt.Key_V, Qt.ControlModifier | Qt.ShiftModifier)
        tryVerify(() => window.target.calls.length === 2)
    }

    function test_another_time_is_proposed_in_it() {
        const window = open(eventComponent)
        window.owner = "event-2"
        window.details.show("invitationInFull", true)
        waitForRendering(window.page)
        const panel = part(window, "eventWindowProposal")
        const proposal = window.meetingProposal
        // One that was asked for in the calendar, or in another window.
        proposal.startAt("calendar", 1, "")
        proposal.startAt("event-3", -1, "")
        verify(!panel.visible)
        mouseClick(part(window, "tool-propose"))
        compare(window.details.calls, ["act propose"])
        proposal.startAt("event-2", -1, "")
        tryCompare(panel, "opened", true)
        verify(!window.listens)
        compare(panel.parent, window.page)
        tryVerify(() => part(panel, "dayGrid").activeFocus)
        keyClick(Qt.Key_Right)
        compare(part(panel, "proposalSummary").text, "Friday 18 December, 14:00–15:00")
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        verify(proposal.calls.includes("confirm"))
        verify(window.visible)
        // Another window has the one proposal there is.
        proposal.startAt("event-2", -1, "")
        tryCompare(panel, "opened", true)
        proposal.startAt("event-3", -1, "")
        tryCompare(panel, "visible", false)
    }

    function test_only_what_was_asked_for_here_opens_here() {
        const window = open(eventComponent)
        window.owner = "event-2"
        window.details.show("own", true)
        waitForRendering(window.page)
        window.question.owner = "event-3"
        window.question.show("cancel")
        verify(!part(window, "calendarQuestion").visible)
        window.question.answer("back")
        window.question.owner = "event-2"
        window.question.show("cancel")
        tryCompare(part(window, "calendarQuestion"), "opened", true)
        keyClick(Qt.Key_Escape)
        tryCompare(part(window, "calendarQuestion"), "visible", false)

        const picker = part(window, "eventWindowPicker")
        window.details.moveToCalendar()
        tryCompare(picker, "opened", true)
        // The core says whose it is a moment later.
        window.target.owner = "event-2"
        verify(picker.opened)
        // Another window asks for the same list.
        window.target.owner = "event-3"
        tryCompare(picker, "visible", false)
    }

    function test_its_keys_act_on_the_event() {
        const window = open(eventComponent)
        window.details.show("own", true)
        tryCompare(window.page, "activeFocus", true)
        keyClick(Qt.Key_Delete)
        compare(window.details.calls, ["act delete"])
        // Not under a question.
        window.question.show("cancel")
        tryCompare(part(window, "calendarQuestion"), "opened", true)
        keyClick(Qt.Key_V, Qt.ControlModifier | Qt.ShiftModifier)
        compare(window.details.calls, ["act delete"])
        keyClick(Qt.Key_Escape)
        tryCompare(part(window, "calendarQuestion"), "visible", false)
        // A meeting is called off in words, and not by a key.
        window.details.calls = []
        window.details.show("review", true)
        keyClick(Qt.Key_Delete)
        compare(window.details.calls, [])
    }

    function test_what_is_gone_is_said_and_the_window_goes_when_the_core_says_so() {
        const window = open(eventComponent)
        // On its way nothing is asked of the user.
        compare(part(window, "eventNothingWords").text, "")
        window.details.show("own", true)
        window.details.clean()
        window.details.title = ""
        window.details.gone()
        compare(part(window, "eventNothingWords").text, "This meeting isn't in your calendar any more.")
        compare(window.title, "Event")
        compare(window.asked, 0)
        window.details.finished()
        compare(window.asked, 1)
        window.closeForQuit()
        tryCompare(window, "visible", false)
    }

    function test_its_question_opens_at_the_button() {
        const window = open(eventComponent)
        window.details.show("own", true)
        waitForRendering(window.page)
        const edit = part(window, "tool-more")
        mouseClick(edit)
        keyClick(Qt.Key_Escape)
        window.question.show("which")
        const menu = part(window, "calendarWhich")
        tryCompare(menu, "opened", true)
        compare(menu.parent, edit)
        keyClick(Qt.Key_Escape)
        tryVerify(() => window.question.calls.includes("back"))
        window.question.show("cancel")
        tryCompare(part(window, "calendarQuestion"), "opened", true)
    }

    // The later meetings were let go, but the guests may have mail already (§3.29).
    function test_what_guests_may_have_got_is_said_over_the_event() {
        const window = open(eventComponent)
        window.details.show("letGo", true)
        const notice = part(window, "calendarNotice")
        verify(notice.visible)
        compare(notice.Accessible.name, "The 4 people may have got an invitation for the later meetings, and the old ones may have been called off. "
                + "Nothing has changed in your calendar.")
        compare(notice.color, Theme.pane)
        compare(notice.radius, Theme.radiusCard)
        const got = part(notice, "action-got-it")
        waitForRendering(window.page)
        verify(got.mapToItem(notice, 0, 0).y >= part(notice, "calendarNoticeWords").height)
        tryCompare(window.page, "activeFocus", true)
        const mail = part(notice, "action-mail-everyone")
        mail.forceActiveFocus(Qt.TabFocusReason)
        verify(mail.activeFocus)
        keyClick(Qt.Key_Tab)
        tryCompare(got, "activeFocus", true)
        keyClick(Qt.Key_Space)
        verify(window.details.calls.includes("act got-it"))
    }

    // A move to another calendar takes several steps, and the event says how far it is (§3.29).
    function test_a_move_that_isnt_done_is_said_over_the_event() {
        const window = open(eventComponent)
        window.details.show("beingMoved", true)
        const notice = part(window, "calendarNotice")
        verify(notice.visible)
        compare(notice.Accessible.name, "Still being moved. Other devices may show it in both calendars. my-mail goes on by itself.")
        verify(!part(notice, "calendarNoticeActions").visible)
        window.details.show("movedLate", true)
        verify(notice.Accessible.name.startsWith("Not moved completely my-mail keeps trying."))
        waitForRendering(window.page)
        part(notice, "action-got-it").click()
        verify(window.details.calls.includes("act got-it"))
        window.details.show("notMoved", true)
        verify(notice.Accessible.name.startsWith("This event wasn't moved Google refused it."))
        waitForRendering(window.page)
        const again = part(notice, "action-again")
        again.forceActiveFocus(Qt.TabFocusReason)
        for (const id of ["mail-everyone", "got-it"]) {
            keyClick(Qt.Key_Tab)
            tryCompare(part(notice, "action-" + id), "activeFocus", true)
        }
        again.click()
        verify(window.details.calls.includes("act again"))
    }

    // Each step of a download is a new list: the card with the keyboard is the same one.
    function test_a_download_leaves_the_keyboard_where_it_is() {
        const window = open(eventComponent)
        const details = window.details
        details.show("review", true)
        details.files = [details.file("photos.zip", "Downloading… 4.1 of 12 MB", "downloading", 0.34)]
        waitForRendering(window.page)
        const card = part(window, "eventFile0")
        card.forceActiveFocus(Qt.TabFocusReason)
        verify(card.activeFocus)
        details.files = [details.file("photos.zip", "Downloading… 8 of 12 MB", "downloading", 0.66)]
        wait(20)
        verify(card.activeFocus)
        verify(part(window, "eventFile0") === card)
        compare(card.progress, 0.66)
    }

    // The words of the notice change while it stands: they are said, the same ones only once.
    function test_a_notice_that_changes_is_said() {
        const notice = createTemporaryObject(noticeComponent, testCase)
        const said = []
        notice.announced.connect(text => said.push(text))
        tryVerify(() => said.length === 1)
        notice.notice = { icon: "warning", title: "Were the others told?", text: "Nobody was told." }
        tryVerify(() => said.length === 2)
        verify(said[1].endsWith("Nobody was told."))
        notice.visible = false
        notice.visible = true
        tryVerify(() => said.length === 3)
    }

    function test_the_files_of_an_event_are_opened_and_saved() {
        const window = open(eventComponent)
        const details = window.details
        details.show("review", true)
        details.files = [
            details.file("drawings.pdf", "2.4 MB", "ready"), details.file("setup.sh", "3 KB · my-mail doesn't open programs", "program"),
            details.file("Plan", "Link to a file · opens drive.example.com", "link"), details.file("Lunch", "Can't be opened from here", "elsewhere"),
            details.file("photos.zip", "Downloading… 4.1 of 12 MB", "downloading", 0.34), details.file("notes.docx", "Couldn't download.", "failed")
        ]
        waitForRendering(window.page)
        const card = (at) => part(window, "eventFile" + at)
        const button = (at) => findChild(card(at), "attachmentAction")
        for (const at of [0, 1, 2, 3, 5])
            card(at).click()
        // A program is only saved, and of what is elsewhere there is only the name.
        compare(details.calls, ["openFile 0", "openFile 2", "retryFile 5"])
        details.calls = []
        for (const at of [0, 1, 5])
            button(at).clicked()
        compare(details.calls, ["saveFile 0", "saveFile 1", "retryFile 5"])
        verify(!button(2).visible && !button(3).visible)
        compare(card(3).Accessible.name, "Lunch, Can't be opened from here")
        compare(card(3).focusPolicy, Qt.NoFocus)
        verify(findChild(card(4), "attachmentProgress").visible)
        for (let at = 0; at < 6; at++)
            verify(card(at).mapToItem(window.page, card(at).width, 0).x <= window.page.width)
        details.show("own", true)
        verify(!part(window, "eventFiles").visible)
    }

    // The server's answer was lost: the user decides, and each way says what it leads to (§3.29).
    function test_whether_the_others_were_told_is_asked_over_the_event() {
        const window = open(eventComponent)
        window.details.show("untold", true)
        const notice = part(window, "calendarNotice")
        verify(notice.visible)
        verify(notice.Accessible.name.startsWith("Were the others told? “Offsite” is saved, but the server's answer was lost."))
        waitForRendering(window.page)
        const send = part(notice, "action-send-by-mail")
        const leave = part(notice, "action-leave-it")
        compare(send.variant, Button.Secondary)
        compare(leave.variant, Button.Secondary)
        compare(send.Accessible.description, "They may get it twice.")
        compare(leave.Accessible.description, "If the server didn't tell them, they don't know.")
        send.forceActiveFocus(Qt.TabFocusReason)
        tryCompare(part(send, "tip-send-by-mail"), "visible", true)
        compare(part(send, "tip-send-by-mail").text, "They may get it twice.")
        keyClick(Qt.Key_Tab)
        tryCompare(leave, "activeFocus", true)
        keyClick(Qt.Key_Space)
        verify(window.details.calls.includes("act leave-it"))
        mouseClick(send)
        verify(window.details.calls.includes("act send-by-mail"))
    }

    function test_the_form_keeps_what_was_written() {
        const window = open(formComponent);
        compare(window.title, "New event")
        compare(window.width, Theme.eventFormWidth)
        compare(window.minimumWidth, Theme.eventFormMinWidth)
        tryCompare(part(window, "formTitle"), "activeFocus", true)
        for (const key of "Offsite")
            keyClick(key)
        compare(window.title, "Offsite")
        window.close()
        verify(window.visible)
        compare(window.parts.form.calls, ["close"])
        verify(window.parts.words.calls.some(call => call.startsWith("setContent")))
        window.closeForQuit()
        tryCompare(window, "visible", false)
        compare(window.parts.form.calls, ["close"])
    }

    function test_a_form_asks_in_its_own_window() {
        const window = open(formComponent)
        // The calendar's own question.
        window.question.show("cancel")
        waitForRendering(window.view)
        verify(!part(window, "calendarQuestion").visible)
        window.question.owner = "5"
        window.question.show("cancel")
        tryCompare(part(window, "calendarQuestion"), "opened", true)
        keyClick(Qt.Key_Escape)
        tryCompare(part(window, "calendarQuestion"), "visible", false)
        compare(window.question.calls, ["back"])
    }

    function test_the_title_bar_is_ours_or_the_desktop_s() {
        const window = open(eventComponent)
        window.details.show("own", true)
        verify(part(window, "windowTitle").visible)
        Session.ownTitleBar = false
        tryVerify(() => !part(window, "windowTitle").visible)
    }
}
