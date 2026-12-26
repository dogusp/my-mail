import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Settings → Notifications (DESIGN §3.17): the switches and the three levels, applied at once (ARCHITECTURE §9.10).
TestCase {
    id: testCase

    name: "SettingsNotifications"
    width: 500
    height: 540
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Rectangle {
            property alias notifications: notifications
            property alias page: page

            width: 480
            height: 520
            color: Theme.pane

            Core.Notifications { id: notifications }
            SettingsNotifications {
                id: page

                anchors.fill: parent
                notifications: notifications
            }
        }
    }

    function make(): var {
        const host = createTemporaryObject(hostComponent, testCase)
        waitForRendering(host)
        return host
    }

    function options(host: var): var {
        const group = findChild(host, "notificationLevel")
        verify(group)
        return group
    }

    function cleanup() {
        Session.reset()
    }

    function test_the_number_on_the_icon() {
        const host = make()
        const row = findChild(host, "iconNumberRow")
        verify(!row.visible, "not on Linux")
        Session.system = "windows"
        verify(row.visible)
        host.notifications.unread = 10
        compare([row.name, row.note], ["Number on the taskbar icon", "Unread mail in the inboxes, 10 now."])
        findChild(host, "showIconNumber").toggleRequested(false)
        compare(host.notifications.calls, ["setShowIconNumber false"])
        Session.system = "macos"
        compare(row.name, "Number on the Dock icon")
    }

    function test_the_mac_refuses_them() {
        const host = make()
        const notice = findChild(host, "notificationsRefused")
        host.notifications.isRefused = true
        verify(!notice.visible, "only on the Mac")
        compare(host.notifications.calls, [], "nobody is asked elsewhere")
        tryVerify(() => host.Window.active)
        Session.system = "macos"
        verify(notice.visible)
        compare(host.notifications.calls, ["askRefused"])
        compare([notice.title, notice.text],
                ["macOS doesn't let my-mail show notifications", "Until they are allowed you see new mail only here, in my-mail."])
        const button = findChild(host, "openSystemSettings")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(host.notifications.calls, ["askRefused", "openSystemSettings"])
        // Whoever wants none isn't told that there are none.
        host.notifications.showNotifications = false
        verify(!notice.visible)
        host.notifications.showNotifications = true
        // The user comes back and has allowed them.
        host.visible = false
        host.visible = true
        compare(host.notifications.calls[2], "askRefused")
        host.notifications.isRefused = false
        verify(!notice.visible)
    }

    function test_the_choices() {
        const host = make()
        const group = options(host)
        compare(group.labels, ["Sender, subject and first line", "Sender only", "Only that there is new mail"])
        compare(group.currentIndex, 0)
        host.notifications.level = "hidden"
        compare(group.currentIndex, 2)
        const marks = findAll(group, "radioMark")
        compare(marks.length, 3)
        verify(Qt.colorEqual(marks[2].color, Theme.controlOn))
        verify(Qt.colorEqual(marks[0].color, Theme.none))
    }

    function test_a_click_and_the_keys() {
        const host = make()
        const group = options(host)
        mouseClick(findAll(group, "radioMark")[1])
        compare(host.notifications.calls, ["setLevel sender"])
        // Pressing the one that holds changes nothing.
        mouseClick(findAll(group, "radioMark")[1])
        compare(host.notifications.calls.length, 1)
        group.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        compare(host.notifications.level, "hidden")
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Up)
        compare(host.notifications.level, "full")
    }

    function test_the_switches() {
        const host = make()
        const shown = findChild(host, "showNotifications")
        const next = findChild(host, "showNextMeeting")
        const reminders = findChild(host, "showReminders")
        verify(shown.on && next.on && reminders.on)
        mouseClick(next)
        mouseClick(reminders)
        compare(host.notifications.calls, ["setShowNextMeeting false", "setShowReminders false"])
        verify(!next.on && !reminders.on && options(host).enabled)
        shown.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(!shown.on)
        // The choice keeps its value, and can't be changed or reached.
        const group = options(host)
        verify(!group.enabled)
        compare(group.currentIndex, 0)
        mouseClick(findAll(group, "radioMark")[1])
        compare(host.notifications.level, "full")
        keyClick(Qt.Key_Tab)
        verify(reminders.activeFocus)
        keyClick(Qt.Key_Space)
        verify(reminders.on)
        keyClick(Qt.Key_Tab)
        verify(next.activeFocus)
        keyClick(Qt.Key_Backtab)
        keyClick(Qt.Key_Backtab)
        keyClick(Qt.Key_Return)
        verify(shown.on && group.enabled)
        keyClick(Qt.Key_Tab)
        verify(group.activeFocus)
        compare(shown.Accessible.name, "Show notifications")
        verify(next.Accessible.description.length > 0)
        compare(reminders.Accessible.name, "Show reminders")
        compare(reminders.Accessible.description, "At the time each event asks for.")
    }

    function test_the_keyboard_scrolls_a_low_window() {
        const host = make()
        host.height = 120
        const next = findChild(host, "showNextMeeting")
        next.forceActiveFocus(Qt.TabFocusReason)
        const top = next.mapToItem(host, 0, 0).y
        verify(top >= 0 && top + next.height <= host.height)
        findChild(host, "showNotifications").forceActiveFocus(Qt.TabFocusReason)
        verify(findChild(host, "showNotifications").mapToItem(host, 0, 0).y >= 0)
    }

    function test_screen_readers() {
        const host = make()
        const group = options(host)
        compare(group.Accessible.name, "What notifications show")
        const option = findAll(group, "radioMark")[1].parent
        compare(option.Accessible.role, Accessible.RadioButton)
        compare(option.Accessible.name, "Sender only")
        compare(option.Accessible.description, "For a shared screen")
        verify(!option.Accessible.checked)
    }

    function test_a_low_window_scrolls() {
        const host = make()
        host.height = 90
        verify(host.page.interactive)
        verify(host.page.contentHeight > host.page.height)
    }

    function findAll(item: var, name: string): var {
        const found = []
        for (const child of item.children) {
            if (child.objectName === name)
                found.push(child)
            found.push(...findAll(child, name))
        }
        return found
    }
}
