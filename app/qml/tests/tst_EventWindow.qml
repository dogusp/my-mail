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
            onCloseRequested: asked += 1
        }
    }
    Component {
        id: formComponent

        EventFormWindow {
            visible: true
            form: Core.EventForm {}
            repeat: Core.EventRepeat {}
            freeTimes: Core.FreeTimes {}
            startDay: Core.RepliesDay {}
            endDay: Core.RepliesDay {}
            zones: Core.RepliesZones {}
            people: Core.Recipients {}
            optionalPeople: Core.Recipients {}
            suggestions: Core.Suggestions {}
            files: Core.DraftFiles {}
            words: Core.Draft { hasSignature: false }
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
        compare(window.form.calls, ["close"])
        verify(window.words.calls.some(call => call.startsWith("setContent")))
        window.closeForQuit()
        tryCompare(window, "visible", false)
        compare(window.form.calls, ["close"])
    }

    function test_the_title_bar_is_ours_or_the_desktop_s() {
        const window = open(eventComponent)
        window.details.show("own", true)
        verify(part(window, "windowTitle").visible)
        Session.ownTitleBar = false
        tryVerify(() => !part(window, "windowTitle").visible)
    }
}
