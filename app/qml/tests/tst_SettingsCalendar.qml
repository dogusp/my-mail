import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Settings → Calendar (DESIGN §3.31) in the dialog, driven through the stand-in core objects.
TestCase {
    id: testCase

    name: "SettingsCalendar"
    width: 1000
    height: 700
    visible: true
    when: windowShown

    Component {
        id: harness

        Item {
            property alias dialog: dialog
            property alias calendar: calendar
            property alias zones: zones

            width: testCase.width
            height: testCase.height

            Core.Settings {
                id: settings

                sections: ["Accounts", "Mail", "Rules", "Calendar", "Writing"]
                section: 3
            }
            Core.Accounts { id: accounts }
            Core.SignIn { id: signIn }
            Core.CalendarSettings { id: calendar }
            Core.CalendarZones { id: zones }

            SettingsDialog {
                id: dialog

                settings: settings
                accounts: accounts
                signIn: signIn
                calendar: calendar
                calendarZones: zones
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
    function make(): var {
        const h = createTemporaryObject(harness, testCase)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        return h
    }
    function part(h: var, name: string): var {
        const found = findChild(h.dialog.contentItem, name)
        verify(found, name)
        return found
    }

    function test_what_it_shows() {
        const h = make()
        compare(part(h, "weekStart").text, "As on your desktop: Monday")
        const days = [0, 1, 2, 3, 4, 5, 6].map(at => part(h, "workingDay" + at))
        compare(days.map(day => day.text).join(""), "MTWTFSS")
        compare(days.map(day => day.current), [true, true, true, true, true, false, false])
        compare(days[5].Accessible.role, Accessible.CheckBox)
        compare(days[5].Accessible.name, "Saturday")
        compare(part(h, "hoursFrom").text, "08:00")
        compare(part(h, "hoursUntil").Accessible.name, "Working hours until")
        compare(part(h, "secondZone").Accessible.name, "Second time zone: None")
        compare(part(h, "newReminder").text, "15 minutes before")
        verify(part(h, "newOnline").on)
    }

    function test_every_change_applies_at_once() {
        const h = make()
        compare(h.calendar.calls, ["open"], "the page is shown")
        h.calendar.calls = []
        const day = part(h, "workingDay5")
        day.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(h.calendar.calls, ["toggleDay 5"])
        verify(day.current)
        verify(day.activeFocus, "a day that is pressed keeps the keyboard")
        h.calendar.calls = []
        part(h, "weekStart").chosen(3)
        part(h, "newEvents").chosen(1)
        part(h, "newReminder").chosen(0)
        mouseClick(part(h, "weekNumbers"))
        compare(h.calendar.calls, ["setWeekStart 3", "setCalendar 1", "setReminder 0", "setWeekNumbers false"])
        compare(part(h, "weekStart").text, "Sunday")
    }

    function test_hours_that_end_before_they_begin() {
        const h = make()
        const until = part(h, "hoursUntil")
        h.calendar.calls = []
        until.forceActiveFocus(Qt.TabFocusReason)
        until.selectAll()
        keyClick("7")
        compare(h.calendar.calls, ["setUntil 7"])
        verify(until.invalid)
        compare(until.Accessible.description, "The end is before the start.")
    }

    function test_the_second_time_zone() {
        const h = make()
        const zone = part(h, "secondZone")
        zone.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const panel = findChild(h.dialog, "settingsZonePanel") ?? findChild(h.dialog.contentItem, "settingsZonePanel")
        verify(panel)
        tryCompare(panel, "opened", true)
        compare(panel.title, "Second time zone")
        for (const letter of "tok")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        compare(h.zones.calls.slice(-1), ["choose Tokyo"])
        tryCompare(zone, "activeFocus", true)
        // "None" stands over one's own zones.
        keyClick(Qt.Key_Return)
        tryCompare(panel, "opened", true)
        compare(h.zones.markedText, "None")
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        compare(h.zones.calls.slice(-1), ["choose None"])
    }

    function test_hours_from_the_mailbox() {
        const h = make()
        const row = part(h, "hoursFrom")
        const note = (item) => {
            for (let at = item; at; at = at.parent)
                if (at.settingId === "working-hours")
                    return at.note
            return ""
        }
        compare(note(row), "The lighter part of the day; suggested times stay inside.")
        h.calendar.mailboxText = "From your mailbox, me@example.com"
        verify(note(row).endsWith("\nFrom your mailbox, me@example.com"))
    }

    function test_the_page_says_when_it_goes() {
        const h = make()
        h.calendar.calls = []
        h.dialog.showSection(0)
        tryCompare(h.calendar, "calls", ["close"])
    }
}
