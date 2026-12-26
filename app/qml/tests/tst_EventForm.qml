pragma ComponentBehavior: Bound

import QtQuick
import QtTest
import QtQuick.Templates as T
import MyMail
import "mock" as Core

// The form of an event, its repeat panel and "When everybody can" (DESIGN §3.29, §3.44), over the stand-ins of the core.
TestCase {
    id: testCase

    name: "EventForm"
    width: 1040
    height: 720
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        FocusScope {
            // Only what the bridge has today.
            property bool bare: false
            property alias form: form
            property alias repeat: repeat
            property alias times: times
            property alias startDay: startDay
            property alias endDay: endDay
            property alias untilDay: untilDay
            property alias zones: zones
            property alias people: people
            property alias files: files
            property alias words: words
            property alias view: view

            focus: true

            Core.EventDraft { id: form }
            Core.EventRepeat { id: repeat }
            Core.FreeTimes { id: times }
            Core.EventDay { id: startDay }
            Core.EventDay { id: endDay; end: "end" }
            Core.EventDay { id: untilDay; end: "until" }
            Core.EventZones { id: zones }
            Core.EventGuests { id: people }
            Core.EventGuests { id: optional; field: "optional" }
            Core.EventSuggestions { id: suggestions }
            Core.EventDraftFiles { id: files }
            Core.EventWords { id: words }
            EventForm {
                id: view

                anchors.fill: parent
                focus: true
                form: form
                repeat: repeat
                freeTimes: bare ? null : times
                startDay: startDay
                endDay: endDay
                untilDay: untilDay
                zones: zones
                people: people
                optionalPeople: optional
                suggestions: bare ? null : suggestions
                files: bare ? null : files
                words: words
            }
        }
    }

    function init() {
        Session.reset()
        failOnWarning(/TypeError|ReferenceError|Binding loop/)
    }
    function cleanupTestCase() {
        Session.reset()
    }
    function make(width: int, fill: var, bare: var): var {
        const host = createTemporaryObject(hostComponent, testCase, { width: width, height: 700, bare: bare === true })
        host.form.meeting()
        host.times.everybody()
        host.people.fill(["Jonas Weber <jonas@example.com>", "Mara Lindqvist <mara@example.com>", "Sam Lee <sam@example.org>"])
        if (fill)
            fill(host)
        waitForRendering(host)
        host.view.focusStart()
        host.form.calls = []
        return host
    }
    function part(owner: var, name: string): var {
        const found = findChild(owner, name) ?? (owner.contentItem ? findChild(owner.contentItem, name) : null)
        verify(found, name)
        return found
    }
    // The open menu that has this line.
    function pick(owner: Item, line: string) {
        tryVerify(() => owner.menu.opened)
        mouseClick(part(owner.menu, "menu-" + line))
        tryCompare(owner.menu, "visible", false)
    }

    // --- The rows ---

    function test_it_starts_in_the_title_or_the_people() {
        const host = make(1040)
        verify(part(host, "formTitle").activeFocus)
        host.form.startsAt = "people"
        host.view.focusStart()
        verify(!part(host, "formTitle").activeFocus)
        for (const key of "ana@example.com,")
            keyClick(key)
        compare(host.people.count, 4)
    }

    // Each of a group answers on their own, so it becomes its people at once.
    function test_a_group_of_the_contacts_becomes_its_people() {
        const host = make(1040)
        host.view.suggestions.into = host.people
        host.view.suggestions.answer = [
            { name: "Platform team", address: "Group · 11 people · Work", kind: "group" },
            { name: "Search Example Ltd for “p”", kind: "ask-directory" }]
        part(host, "peopleInput").forceActiveFocus(Qt.TabFocusReason)
        keyClick("p")
        tryCompare(part(host, "completion"), "opened", true)
        verify(host.view.suggestions.calls.includes("search people p"))
        keyClick(Qt.Key_Return)
        compare(host.people.count, 3 + 11)
        verify(!part(host, "peopleChip3").isGroup)
    }

    function test_the_act_is_send_only_with_people() {
        const host = make(1040)
        compare(part(host, "formSend").text, "Send")
        compare(part(host, "formKept").text, "Kept on this computer until you send it")
        host.form.sends = false
        compare(part(host, "formSend").text, "Save")
        verify(!part(host, "formKept").visible)
    }

    function test_the_keys_act_from_anywhere_data(): var {
        return [{ tag: "send", key: Qt.Key_Return, held: Qt.ControlModifier, call: "send" }, { tag: "send too", key: Qt.Key_S, held: Qt.AltModifier, call: "send" },
                { tag: "attach", key: Qt.Key_A, held: Qt.ControlModifier | Qt.ShiftModifier, call: "attachFiles" },
                { tag: "discard", key: Qt.Key_D, held: Qt.ControlModifier | Qt.ShiftModifier, call: "discard" }]
    }
    function test_the_keys_act_from_anywhere(data: var) {
        const host = make(1040)
        for (const at of [part(host, "formTitle"), part(host, "formReminder"), part(host, "freeGrid")]) {
            at.forceActiveFocus()
            host.form.calls = []
            keyClick(data.key, data.held)
            compare(host.form.calls, [data.call])
        }
    }

    function test_what_is_still_being_typed_is_sent() {
        const host = make(1040)
        host.form.startsAt = "people"
        host.view.focusStart()
        for (const key of "ana@example.com")
            keyClick(key)
        compare(host.people.count, 3)
        mouseClick(part(host, "formSend"))
        compare(host.people.count, 4)
        verify(host.words.calls.some(call => call.startsWith("setContent")))
        compare(host.form.calls, ["send"])
    }

    // Undo and a decision about somebody else's change are about all of what was typed.
    function test_what_is_still_being_typed_counts_before_anything_else_is_done_data(): var {
        const press = (name) => (host) => mouseClick(part(host, name))
        return [{ tag: "discard", act: press("formDiscard"), call: "discard" },
                { tag: "its key", act: () => keyClick(Qt.Key_D, Qt.ControlModifier | Qt.ShiftModifier), call: "discard" },
                { tag: "the notice", act: press("action-keep-mine"), call: "act keep-mine" }]
    }
    function test_what_is_still_being_typed_counts_before_anything_else_is_done(data: var) {
        const host = make(1040, host => host.form.warn())
        host.form.startsAt = "people"
        host.view.focusStart()
        for (const key of "ana@example.com")
            keyClick(key)
        compare(host.people.count, 3)
        host.words.calls = []
        data.act(host)
        compare(host.people.count, 4)
        verify(host.words.calls.some(call => call.startsWith("setContent")))
        compare(host.form.calls, [data.call])
    }

    // The core says what can be done with it: an event that could not be read whole isn't sent, and can still be thrown away.
    function test_nothing_is_sent_of_what_could_not_be_read() {
        const host = make(1040, host => host.form.canSend = false)
        verify(!part(host, "formSend").enabled)
        verify(part(host, "formDiscard").enabled)
        verify(!part(host, "formTitle").readOnly)
        keyClick(Qt.Key_D, Qt.ControlModifier | Qt.ShiftModifier)
        compare(host.form.calls, ["discard"])
    }

    function test_discard_that_is_off_says_why() {
        const host = make(1040)
        const discard = part(host, "formDiscard")
        compare(discard.Accessible.description, "Shortcut: Ctrl+Shift+D")
        host.form.held = true
        host.form.keptText = "Sending…"
        verify(!discard.enabled)
        compare(discard.Accessible.description, "Sending…")
        verify(part(host, "formKept").visible)
        compare(part(host, "formKept").text, "Sending…")
        host.form.calls = []
        keyClick(Qt.Key_D, Qt.ControlModifier | Qt.ShiftModifier)
        compare(host.form.calls, [])
        // The event can't be changed any more, and what was written is still the user's to throw away.
        host.form.canDiscard = true
        keyClick(Qt.Key_D, Qt.ControlModifier | Qt.ShiftModifier)
        compare(host.form.calls, ["discard"])
    }

    function test_a_problem_gets_the_keyboard() {
        const host = make(1040)
        const end = part(host, "formUntil")
        end.input.forceActiveFocus()
        end.input.selectAll()
        for (const key of "10:00")
            keyClick(key)
        verify(end.input.invalid)
        compare(end.input.Accessible.description, "The end is before the start.")
        compare(part(host, "formWarning0").visible, true)
        part(host, "formTitle").forceActiveFocus()
        keyClick(Qt.Key_Return, Qt.ControlModifier)
        verify(end.input.activeFocus)
        host.form.problem("calendar", "Give the event a calendar.")
        keyClick(Qt.Key_Return, Qt.ControlModifier)
        verify(part(host, "formCalendar").activeFocus)
        verify(part(host, "formCalendar").invalid)
    }

    function test_the_times_are_typed_or_chosen() {
        const host = make(1040)
        const start = part(host, "formFrom")
        start.input.forceActiveFocus()
        start.input.selectAll()
        for (const key of "9")
            keyClick(key)
        compare(host.form.calls, ["setFrom 9"])
        host.form.setFrom("09:00")
        part(host, "formTitle").forceActiveFocus()
        compare(start.input.text, "09:00")
        const end = part(host, "formUntil")
        end.input.forceActiveFocus()
        keyClick(Qt.Key_Down)
        const menu = part(end, "eventTimes")
        tryCompare(menu, "opened", true)
        // It opens at the time there is, with what each would mean.
        tryVerify(() => part(menu, "menu-12:00").activeFocus)
        compare(part(menu, "menu-12:30").Accessible.name, "12:30, 1 h 30 min")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "visible", false)
        compare(host.form.untilText, "12:30")
        compare(end.input.Accessible.name, "End")
    }

    function test_the_half_hours_of_a_whole_day_scroll() {
        const host = make(1040)
        const start = part(host, "formFrom")
        start.input.forceActiveFocus()
        keyClick(Qt.Key_Down)
        const menu = part(start, "eventTimes")
        tryCompare(menu, "opened", true)
        verify(menu.height <= Theme.eventMenuRows * (Theme.menuRowHeight + Theme.menuGap) + 2 * Theme.menuPadding)
        const now = part(menu, "menu-11:00")
        tryVerify(() => now.activeFocus)
        const at = now.mapToItem(menu.contentItem, 0, 0).y
        verify(at >= 0 && at + now.height <= menu.contentItem.height)
    }

    function test_the_days_and_the_zone_have_their_panels() {
        const host = make(1040)
        const day = part(host, "formDay")
        day.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        const panel = part(host, "formDayPanel")
        tryCompare(panel, "opened", true)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        verify(host.startDay.calls.length > 0)
        compare(host.endDay.calls, [])
        tryCompare(day, "activeFocus", true)
        mouseClick(part(host, "formAllDay"))
        compare(host.form.allDay, true)
        verify(!part(host, "formFrom").visible)
        verify(!part(host, "formZone").visible)
        waitForRendering(host)
        mouseClick(part(host, "formUntilDay"))
        tryCompare(panel, "opened", true)
        verify(host.endDay.calls.length > 0)
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        host.form.setAllDay(false)
        waitForRendering(host)
        mouseClick(part(host, "formZone"))
        tryCompare(part(host, "formZonePanel"), "opened", true)
    }

    function test_the_choices_are_the_core_s() {
        const host = make(1040)
        const button = (name) => { const at = part(host, name); mouseClick(at); return at }
        pick(button("formShowsAs"), "0")
        pick(button("formReminder"), "1")
        pick(button("formCategory"), "2")
        pick(button("formRepeat"), "3")
        mouseClick(part(host, "formOnline"))
        mouseClick(part(host, "formPrivate"))
        mouseClick(part(host, "formAttach"))
        mouseClick(part(host, "formDiscard"))
        compare(host.form.calls, ["chooseShowsAs 0", "chooseReminder 1", "chooseCategory 2", "chooseRepeat week", "setOnline false", "setPrivate true",
                                  "attachFiles", "discard"])
        verify(part(host, "formPrivate").Accessible.checked)
        verify(part(host, "privateOn").visible)
        compare(part(host, "formReminder").Accessible.name, "Reminder: 15 minutes before")
    }

    function test_places_used_before_are_suggested() {
        const host = make(1040, host => host.form.setPlace(""))
        const place = part(host, "formPlace")
        place.forceActiveFocus()
        for (const key of "room")
            keyClick(key)
        const list = part(place, "placeList")
        tryCompare(list, "opened", true)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(list, "visible", false)
        compare(place.text, "Room 4")
        // It is chosen and not only typed: a room that can be booked is invited with it.
        verify(host.form.calls.includes("choosePlace 1"))
        verify(part(host, "formPlaceFree").visible)
        verify(place.activeFocus)
        // What nobody knows stays as it is typed.
        for (const key of "x")
            keyClick(key)
        compare(host.form.place, "Room 4x")
        verify(!list.visible)
        verify(!part(host, "formPlaceFree").visible)
    }

    function test_the_optional_people_come_when_asked_for() {
        const host = make(1040)
        verify(!part(host, "formOptional").visible)
        mouseClick(part(host, "formShowOptional"))
        verify(part(host, "formOptional").visible)
        verify(part(host, "formOptional").input.activeFocus)
        verify(!part(host, "formShowOptional").visible)
    }

    function test_somebody_else_s_meeting_keeps_one_s_own_part() {
        const host = make(1040, host => { host.form.ownPart = true; host.form.calendarNote = "Priya Raman organises it" })
        verify(part(host, "formTitle").readOnly)
        verify(part(host, "formPlace").readOnly)
        verify(part(host, "formCalendar").resting)
        for (const name of ["formDay", "formFrom", "formUntil", "formAllDay", "formRepeat", "formZone", "formOnline"])
            verify(!part(host, name).enabled, name)
        for (const name of ["formShowsAs", "formReminder", "formCategory", "formPrivate", "formSend"])
            verify(part(host, name).enabled, name)
        verify(!part(host, "formFormat").visible)
        verify(!part(host, "formAttach").visible)
        compare(part(host, "formCalendarNote").text, "Priya Raman organises it")
        host.form.held = true
        for (const name of ["formShowsAs", "formReminder", "formCategory", "formPrivate", "formSend", "formDiscard"])
            verify(!part(host, name).enabled, name)
    }

    function test_what_was_changed_elsewhere_is_offered() {
        const host = make(1040, host => host.form.warn())
        mouseClick(part(host, "action-keep-mine"))
        compare(host.form.calls, ["act keep-mine"])
        compare(part(host, "formWarning1").visible, true)
        verify(!findChild(host, "formWarning3"))
    }

    // The bridge has some of it only later: nothing of that is there, and nothing of it breaks the rest.
    function test_what_the_core_has_not_yet_is_not_there_data(): var {
        return [{ tag: "wide", width: 1040 }, { tag: "narrow", width: 500 }]
    }
    function test_what_the_core_has_not_yet_is_not_there(data: var) {
        const host = make(data.width, null, true)
        for (const name of ["formFindPage", "formFree", "formAttach"])
            verify(!part(host, name).visible, name)
        verify(!findChild(host, "formFreeTimes"))
        verify(!findChild(host, "formFiles"))
        compare(part(host, "formBody").width, data.width)
        keyClick(Qt.Key_A, Qt.ControlModifier | Qt.ShiftModifier)
        compare(host.form.calls, [])
        // Its address is typed.
        host.form.startsAt = "people"
        host.view.focusStart()
        for (const key of "ana@example.com")
            keyClick(key)
        keyClick(Qt.Key_Return)
        compare(host.people.count, 4)
        host.width = data.width === 500 ? 1040 : 500
        waitForRendering(host)
        verify(part(host, "formBody").visible)
        verify(!part(host, "formFindPage").visible)
        host.view.send()
        compare(host.form.calls, ["send"])
    }

    // An event that is saved goes there at once, but not away from what else was changed (§3.29).
    function test_other_changes_are_saved_before_it_goes_to_another_calendar() {
        const host = make(1040, host => { host.form.saved = true; host.form.calendarNote = "Save your other changes first." })
        const choice = part(host, "formCalendar")
        verify(choice.resting)
        const note = part(host, "formCalendarNote")
        verify(note.visible)
        compare(note.text, "Save your other changes first.")
        // Nor to a third one while it is on its way.
        host.form.calendarNote = "Still being moved."
        verify(choice.resting && note.visible)
        compare(note.text, "Still being moved.")
        host.form.calendarNote = ""
        verify(!choice.resting && !note.visible)
        // Somebody else's meeting, at a server that moves it as it is.
        host.form.ownPart = true
        verify(!choice.resting)
        host.form.held = true
        verify(choice.resting)
        host.form.held = false
        host.form.chooseCalendar(1)
        compare(host.form.calls, ["chooseCalendar 1"])
        compare(choice.text, "Work · Calendar")
    }

    // The button that was just used rests until the move is over, and the keyboard stays on it.
    function test_the_keyboard_stays_while_the_event_goes_to_another_calendar() {
        const host = make(1040, host => host.form.saved = true)
        const choice = part(host, "formCalendar")
        choice.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => choice.open)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => !choice.open)
        const calls = host.form.calls.slice()
        compare(calls.length, 1)
        verify(calls[0].startsWith("chooseCalendar"))
        // It is sent, and then on its way with nowhere else to go.
        host.form.held = true
        host.form.calendars = host.form.calendars.slice(0, 1)
        host.form.held = false
        host.form.calendarNote = "Still being moved."
        tryVerify(() => choice.activeFocus)
        verify(choice.visualFocus && choice.resting)
        compare(choice.Accessible.description, "Still being moved.")
        for (const key of [Qt.Key_Return, Qt.Key_Space, Qt.Key_Down]) {
            keyClick(key)
            verify(!choice.open)
        }
        mouseClick(choice)
        verify(!choice.open)
        compare(host.form.calls, calls)
        keyClick(Qt.Key_Tab)
        verify(!choice.activeFocus)
    }

    function test_with_one_calendar_there_is_nothing_to_choose() {
        const host = make(1040)
        verify(!part(host, "formCalendar").resting)
        host.form.calendars = host.form.calendars.slice(0, 1)
        verify(part(host, "formCalendar").resting)
        compare(part(host, "formCalendar").text, "Work · Calendar")
    }

    function test_what_the_calendar_doesn_t_keep_can_t_be_chosen() {
        const host = make(1040)
        host.form.showsAs = []
        host.form.categories = []
        host.form.canBePrivate = false
        host.form.onlineText = ""
        for (const name of ["formShowsAs", "formCategory", "formPrivate"])
            verify(!part(host, name).enabled, name)
        verify(!part(host, "formOnline").visible)
        verify(part(host, "formReminder").enabled)
    }

    // More people are in it than could be read: whoever is taken out or added would uninvite them.
    function test_people_who_can_t_all_be_read_stay() {
        const host = make(1040)
        verify(part(host, "formShowOptional").visible)
        verify(!part(host, "formPeopleNote").visible)
        host.form.peopleFixed = true
        host.form.peopleNote = "2 people in this meeting can't be shown here, so its people can't be changed."
        const note = part(host, "formPeopleNote")
        verify(note.visible)
        compare(note.text, host.form.peopleNote)
        verify(note.y + note.height <= note.parent.height)
        // The field says it too, to whoever comes there with the keyboard.
        compare(part(host, "peopleInput").Accessible.description, host.form.peopleNote)
        verify(part(host, "peopleInput").readOnly)
        verify(!part(host, "formShowOptional").visible)
        const chip = part(host, "peopleChip1")
        verify(!part(chip, "chipRemove").visible)
        chip.forceActiveFocus(Qt.TabFocusReason)
        for (const key of [Qt.Key_Delete, Qt.Key_Return, Qt.Key_Backspace])
            keyClick(key)
        compare(host.people.calls, [])
        compare(host.people.count, 3)
        // The rest of it can be changed.
        verify(!part(host, "formTitle").readOnly)
    }

    // --- Repeat ---

    function test_something_else_is_said_in_a_sentence() {
        const host = make(1040)
        mouseClick(part(host, "formRepeat"))
        pick(part(host, "formRepeat"), "6")
        const panel = part(host, "repeatPanel")
        tryCompare(panel, "opened", true)
        compare(panel.width, Theme.repeatPanelWidth)
        compare(part(panel, "repeatSummary").text, "Every second Wednesday, 8 times, until 31 March 2027")
        const wednesday = part(panel, "repeatDay2")
        compare(wednesday.Accessible.name, "Wednesday")
        verify(wednesday.current)
        mouseClick(wednesday)
        compare(part(panel, "repeatSummary").text, "Choose a day.")
        verify(!part(panel, "repeatDone").enabled)
        mouseClick(part(panel, "repeatDay0"))
        verify(part(panel, "repeatDone").enabled)
        mouseClick(part(panel, "repeatUnit"))
        pick(part(panel, "repeatUnit"), "2")
        verify(!wednesday.visible)
        mouseClick(part(panel, "repeatUntil"))
        pick(part(panel, "repeatUntil"), "2")
        const count = part(panel, "repeatTimes")
        verify(count.visible)
        count.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Up)
        compare(host.repeat.times, 11)
        mouseClick(part(panel, "repeatUntil"))
        pick(part(panel, "repeatUntil"), "1")
        const days = part(panel, "repeatDayPanel")
        tryCompare(days, "opened", true)
        compare(host.untilDay.calls, ["open"])
        keyClick(Qt.Key_Escape)
        tryCompare(days, "visible", false)
        verify(panel.visible)
        mouseClick(part(panel, "repeatDone"))
        tryCompare(panel, "visible", false)
        compare(host.repeat.calls, ["toggleDay 2", "toggleDay 0", "confirm"])
    }

    // --- When everybody can ---

    function test_the_columns_say_what_they_mean() {
        const host = make(1040)
        const panel = part(host, "formFreeTimes")
        compare(panel.width, Theme.freeTimesWidth)
        const mara = part(panel, "freeColumn2")
        verify(findChild(mara, "freeBlock-busy") && findChild(mara, "freeBlock-maybe") && findChild(mara, "freeStripes"))
        verify(findChild(part(panel, "freeColumn3"), "freeBlock-away"))
        const sam = part(panel, "freeColumn4")
        verify(part(sam, "freeUnknown").visible)
        compare(sam.Accessible.name, "Sam Lee: not known.")
        verify(!part(mara, "freeUnknown").visible)
        const frame = part(panel, "freeFrame")
        compare(frame.y, 11 * Theme.freeTimesHour)
        compare(frame.height, Theme.freeTimesHour)
        compare(frame.width, part(panel, "freeGrid").width)
    }

    // The names over the columns are there without a pointer.
    function test_whose_column_is_whose_by_keyboard() {
        const host = make(1040)
        const panel = part(host, "formFreeTimes")
        const faces = part(panel, "freeFaces")
        verify(faces.visible)
        faces.forceActiveFocus(Qt.TabFocusReason)
        const tip = (at) => part(part(faces, "freeFace" + at), "freeFaceName")
        tryCompare(tip(0), "opened", true)
        compare(tip(0).text, "You")
        keyClick(Qt.Key_Left)
        compare(faces.cursor, 0)
        keyClick(Qt.Key_Right)
        compare(faces.Accessible.description, "Jonas Weber")
        tryCompare(tip(1), "opened", true)
        tryCompare(tip(0), "visible", false)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Right)
        compare(faces.cursor, 4)
        keyClick(Qt.Key_Home)
        compare(faces.cursor, 0)
        // Fewer people: it stands on one of them.
        keyClick(Qt.Key_End)
        host.times.columns = host.times.columns.slice(0, 2)
        compare(faces.cursor, 1)
    }

    function test_the_chosen_time_is_on_screen() {
        const host = make(1040)
        const scroll = part(host, "freeScroll")
        const frame = part(host, "freeFrame")
        tryVerify(() => frame.y >= scroll.contentY && frame.y + frame.height <= scroll.contentY + scroll.height)
        const grid = part(host, "freeGrid")
        grid.forceActiveFocus(Qt.TabFocusReason)
        for (let i = 0; i < 40; ++i)
            keyClick(Qt.Key_Down)
        compare(host.times.from, 660 + 600)
        tryVerify(() => frame.y >= scroll.contentY && frame.y + frame.height <= scroll.contentY + scroll.height)
    }

    function test_the_keys_and_the_pointer_choose_a_time() {
        const host = make(1040)
        const list = part(host, "freeSuggestions")
        list.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Up)
        compare(host.times.calls, ["chooseSuggestion 1", "chooseSuggestion 0"])
        verify(part(list, "suggestion0").Accessible.checked)
        mouseClick(part(list, "suggestion2"))
        compare(host.times.from, 990)
        host.times.calls = []
        const grid = part(host, "freeGrid")
        grid.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Up)
        compare(host.times.timeText, "16:15–17:15")
        keyClick(Qt.Key_Down, Qt.ShiftModifier)
        compare(host.times.timeText, "16:15–17:30")
        compare(grid.Accessible.description, "16:15 to 17:30: three free, one not known.")
        keyClick(Qt.Key_Right)
        compare(host.times.calls, ["goDay 1"])
        const hour = Theme.freeTimesHour
        mousePress(grid, 30, 14 * hour + 2)
        mouseMove(grid, 30, 15 * hour - 1)
        mouseMove(grid, 30, 15 * hour + hour / 2 - 1)
        mouseRelease(grid, 30, 15 * hour + hour / 2 - 1)
        compare(host.times.timeText, "14:00–15:30")
        compare(host.times.calls[host.times.calls.length - 1], "release 14:00–15:30")
        mouseClick(part(host, "freeAfter"))
        mouseClick(part(host, "freeBefore"))
        compare(host.times.calls.slice(-2), ["goDay 1", "goDay -1"])
    }

    function test_without_people_it_is_one_s_own_day() {
        const host = make(1040, host => { host.times.suggestions = []; host.times.own(); host.times.note = "Personal can't show when others are free. This is your own day." })
        verify(!part(host, "freeSuggestions").visible)
        verify(part(host, "freeNote").visible)
        compare(part(host, "freeColumn0").width, part(host, "freeGrid").width)
        verify(!findChild(host, "freeColumn1"))
    }

    // --- Narrow ---

    function test_a_narrow_form_opens_the_times_as_a_page() {
        const host = make(500)
        verify(!part(host, "formFreeTimes").visible)
        compare(part(host, "formFreeText").text, "All free · Sam Lee isn't known")
        verify(part(host, "formFreeText").width > 0)
        verify(!part(host, "formKept").visible)
        compare(part(host, "formSend").Accessible.description, "Kept on this computer until you send it")
        const find = part(host, "formFind")
        find.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const page = part(host, "formFindPage")
        tryCompare(page, "visible", true)
        verify(part(page, "freeSuggestions").activeFocus)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Escape)
        verify(!page.visible)
        verify(find.activeFocus)
        compare(host.times.from, 660)
        mouseClick(find)
        mouseClick(part(page, "suggestion2"))
        mouseClick(part(page, "formUseTime"))
        verify(!page.visible)
        compare(host.times.calls[host.times.calls.length - 1], "use 16:30–17:30")
        host.view.find()
        mouseClick(part(page, "formFindBack"))
        verify(!page.visible)
        compare(host.times.calls[host.times.calls.length - 1], "putBack")
    }

    // --- Getting narrow and wide while something is open (§3.44) ---

    function resize(host: var, width: int) {
        host.width = width
        waitForRendering(host)
        wait(20)
    }

    // A time that is only looked at is neither taken nor put back by a width.
    function test_the_page_of_the_times_stays_in_every_width() {
        const host = make(500)
        const page = part(host, "formFindPage"), use = part(host, "formUseTime")
        mouseClick(part(host, "formFind"))
        keyClick(Qt.Key_Down)
        const at = testCase.Window.window.activeFocusItem
        host.times.calls = []
        for (const width of [1040, 500, 1040]) {
            resize(host, width)
            verify(page.visible && use.visible && testCase.Window.window.activeFocusItem === at, width)
            compare(part(host, "formBody").visible, width === 1040)
            compare(host.times.calls, [])
            compare(host.times.timeText, "11:00–12:00")
        }
        keyClick(Qt.Key_Escape)
        compare(host.times.calls, ["putBack"])
        verify(page.visible && !use.visible && at.activeFocus)
        // Sent as it is read there: what was only looked at isn't meant.
        resize(host, 500)
        resize(host, 1040)
        host.view.find()
        host.times.calls = []
        host.view.send()
        compare(host.times.calls, ["putBack"])
        verify(!use.visible)
    }

    function test_the_times_beside_the_form_become_a_page_data(): var {
        return [{ tag: "nothing chosen", chosen: false }, { tag: "another time", chosen: true }]
    }
    function test_the_times_beside_the_form_become_a_page(data: var) {
        const host = make(1040)
        const grid = part(host, "freeGrid"), use = part(host, "formUseTime")
        grid.forceActiveFocus(Qt.TabFocusReason)
        resize(host, 500)
        verify(part(host, "formFindPage").visible && !part(host, "formBody").visible && grid.activeFocus && use.visible)
        if (data.chosen)
            keyClick(Qt.Key_Down)
        resize(host, 1040)
        verify(grid.activeFocus && part(host, "formBody").visible)
        compare(use.visible, data.chosen)
        if (data.chosen) {
            mouseClick(use)
            compare(host.times.calls[host.times.calls.length - 1], "use 11:15–12:15")
        }
        // From the form there is no page.
        part(host, "formTitle").forceActiveFocus(Qt.TabFocusReason)
        resize(host, 500)
        verify(!part(host, "formFindPage").visible && part(host, "formTitle").activeFocus)
    }

    function test_what_is_open_over_the_form_stays_in_every_width_data(): var {
        return [{ tag: "menu", button: "formReminder" }, { tag: "days", button: "formDay", panel: "formDayPanel" },
                { tag: "zones", button: "formZone", panel: "formZonePanel" }]
    }
    function test_what_is_open_over_the_form_stays_in_every_width(data: var) {
        const host = make(1040)
        const button = part(host, data.button)
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        const popup = data.panel ? part(host.view, data.panel) : button.menu
        tryVerify(() => popup.opened)
        const at = testCase.Window.window.activeFocusItem
        for (const width of [500, 1040, 500]) {
            resize(host, width)
            verify(popup.engaged && testCase.Window.window.activeFocusItem === at, width)
            verify(part(host, "formBody").visible)
        }
        keyClick(Qt.Key_Escape)
        tryVerify(() => !popup.visible && button.activeFocus)
    }

    // The button that opens the page is not there beside the times.
    function test_the_keyboard_goes_on_from_what_a_width_hides() {
        const host = make(500)
        part(host, "formFind").forceActiveFocus(Qt.TabFocusReason)
        resize(host, 1040)
        verify(testCase.Window.window.activeFocusItem.visible)
        part(host, "formFindPage")
        host.width = 500
        host.view.find()
        part(host, "formFindBack").forceActiveFocus(Qt.TabFocusReason)
        resize(host, 1040)
        verify(testCase.Window.window.activeFocusItem.visible && part(host, "formFindPage").activeFocus)
    }

    function test_nothing_leaves_a_narrow_form_data(): var {
        return [{ tag: "500", width: 500, scale: 1 }, { tag: "500 at 150 %", width: 500, scale: 1.5 }, { tag: "1040 at 150 %", width: 1040, scale: 1.5 }]
    }
    function test_nothing_leaves_a_narrow_form(data: var) {
        Session.textScale = data.scale
        const host = make(data.width, host => { host.form.warn(); host.files.fill() })
        for (const name of ["formSend", "formAttach", "formPrivate", "formDiscard", "formCalendar", "formTitle", "formShowOptional", "formDay", "formFrom", "formUntil",
                            "formLength", "formAllDay", "formRepeat", "formZone", "formWarning0", "formPlace", "formPlaceFree", "formOnline", "formShowsAs",
                            "formReminder", "formCategory"]) {
            const item = part(host, name)
            const at = item.mapToItem(host.view, 0, 0)
            verify(at.x >= 0 && at.x + item.width <= data.width + 0.5, name + " " + at.x + " " + item.width)
        }
        // The buttons of the bar stand beside each other, and so do the choices of a row.
        const beside = (one, other) => {
            const first = part(host, one), second = part(host, other)
            const a = first.mapToItem(host.view, 0, 0), b = second.mapToItem(host.view, 0, 0)
            verify(a.y + first.height <= b.y + 0.5 || a.x + first.width <= b.x + 0.5, one + " over " + other)
        }
        beside("formPrivate", "formDiscard")
        beside("formReminder", "formCategory")
        beside("formPlace", "formPlaceFree")
        beside("formPlaceFree", "formOnline")
        const body = part(host, "formBody")
        verify(body.contentHeight > body.height)
        // What the keyboard comes to is scrolled to.
        part(host, "formCategory").forceActiveFocus(Qt.TabFocusReason)
        const category = part(host, "formCategory")
        tryVerify(() => {
            const y = category.mapToItem(body, 0, 0).y
            return y >= 0 && y + category.height <= body.height + 0.5
        })
    }

    function test_the_files_stand_under_the_text() {
        const host = make(1040, host => host.files.fill())
        const tray = part(host, "formFiles")
        verify(tray.visible)
        const card = part(tray, "file0")
        card.focusRemove(Qt.TabFocusReason)
        host.files.clear()
        tryCompare(tray, "visible", false)
        host.files.fill()
        part(tray, "file2").retryRequested()
        compare(host.files.calls, ["tryAgain 2"])
    }

    // The core says of every calendar and of every event whether files can be attached.
    function test_files_are_attached_only_where_they_are_taken() {
        const host = make(1040)
        const button = part(host, "formAttach")
        verify(button.visible)
        host.form.attaches = false
        verify(!button.visible)
        keyClick(Qt.Key_A, Qt.ControlModifier | Qt.ShiftModifier)
        compare(host.form.calls, [])
        // What is in it already is still shown, and can be taken out.
        host.files.fill()
        verify(part(host, "formFiles").visible)
        part(host, "file1").removeRequested()
        compare(host.files.calls, ["removeRow 1"])
    }

    function test_it_waits_for_its_files_and_goes_on() {
        const host = make(1040)
        const sign = part(host, "formWaits"), kept = part(host, "formKept")
        verify(!sign.visible)
        host.form.waits = true
        host.form.keptText = "Will send when photos.zip is attached"
        waitForRendering(host)
        verify(sign.visible && !kept.truncated)
        verify(sign.mapToItem(host.view, sign.width, 0).x <= kept.mapToItem(host.view, 0, 0).x)
        // It can be written on, and what is typed meanwhile goes along.
        const title = part(host, "formTitle")
        verify(title.activeFocus && !title.readOnly && part(host, "formSend").enabled)
        host.form.filesAttached(true)
        compare(host.form.calls, ["send"])
        host.form.filesAttached(false)
        compare(host.form.calls, ["send", "close"])
    }

    function test_a_file_that_failed_gets_the_keyboard() {
        const host = make(1040, host => host.files.fill())
        host.form.problemField = "files"
        host.form.problemRaised()
        // The first of them is the one that is too large.
        verify(part(host, "file2").inUse)
        verify(!part(host, "file3").inUse)
        host.files.clear()
        host.form.problemRaised()
    }
}
