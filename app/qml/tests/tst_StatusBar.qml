import QtQuick
import QtTest
import MyMail
import "mock" as Core

TestCase {
    id: testCase

    name: "StatusBar"
    width: 1280
    height: 100
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Item {
            property alias status: status
            property alias signIn: signIn
            property alias bar: bar

            width: 1280
            height: 28

            Core.MailStatus { id: status }
            Core.SignIn { id: signIn }
            StatusBar { id: bar; anchors.fill: parent; status: status; signIn: signIn }
        }
    }
    Component { id: spyComponent; SignalSpy {} }

    function cleanup() {
        Session.reset()
    }

    // What waits to go out is a link to the outbox, beside what else waits.
    function test_the_outbox() {
        const host = createTemporaryObject(hostComponent, testCase)
        const link = findChild(host, "statusOutbox")
        verify(!link.visible)
        host.status.outboxText = "2 messages waiting to send · 2 need you"
        host.status.waitingText = "3 changes waiting"
        waitForRendering(host)
        verify(link.visible)
        verify(host.bar.Accessible.name.includes(link.text))
        compare(link.Accessible.role, Accessible.Link)
        const spy = createTemporaryObject(spyComponent, testCase, { target: host.bar, signalName: "outboxRequested" })
        mouseClick(link)
        compare(spy.count, 1)
        const folder = findChild(host, "statusFolder")
        verify(folder.x >= link.x + link.width)
    }

    // Since when it waits is said under the pointer and with the keyboard; without that the words are no stop.
    function test_since_when_changes_wait() {
        const host = createTemporaryObject(hostComponent, testCase)
        host.status.waitingText = "3 changes waiting"
        waitForRendering(host)
        const words = findChild(host, "statusWaiting")
        const tip = findChild(words, "statusWaitingToolTip")
        verify(words.visible && !words.activeFocusOnTab)
        words.forceActiveFocus(Qt.TabFocusReason)
        verify(!tip.visible)
        host.status.waitingTip = "Rowing club: waiting since yesterday, 09:41. my-mail goes on trying."
        verify(words.activeFocusOnTab)
        tryCompare(tip, "opened", true)
        compare(tip.text, host.status.waitingTip)
        compare(words.Accessible.description, host.status.waitingTip)
        host.status.waitingTip = ""
        tryCompare(tip, "visible", false)
        host.status.waitingTip = "Rowing club: waiting since yesterday, 09:41. my-mail goes on trying."
        host.bar.forceActiveFocus()
        findChild(host, "statusText").forceActiveFocus()
        tryCompare(tip, "visible", false)
        mouseMove(words, 10, words.height / 2)
        tryCompare(tip, "opened", true)
    }

    function test_states_data() {
        const rows = []
        for (const dark of [false, true]) {
            const look = dark ? "dark" : "light"
            rows.push({ tag: "synced, " + look, dark: dark, state: "synced", colour: "positive", text: "Synced just now" },
                      { tag: "syncing, " + look, dark: dark, state: "syncing", colour: "accent", text: "Syncing…" },
                      { tag: "offline, " + look, dark: dark, state: "offline", colour: "warning",
                        text: "Offline · changes are kept and sync when you're back" },
                      { tag: "slow, " + look, dark: dark, state: "slow", colour: "warning",
                        text: "Microsoft is slow to answer · trying again in 1 min" },
                      { tag: "needs sign-in, " + look, dark: dark, state: "needs-sign-in", colour: "negative",
                        text: "Work needs you to sign in again" },
                      { tag: "problem, " + look, dark: dark, state: "problem", colour: "negative",
                        text: "my-mail couldn't save mail on this computer" },
                      { tag: "first load, " + look, dark: dark, state: "first-load", colour: "accent",
                        text: "Getting your mail…" })
        }
        return rows
    }

    function test_states(data) {
        Session.dark = data.dark
        const host = createTemporaryObject(hostComponent, testCase)
        host.status.show(data.state)
        waitForRendering(host)
        verify(Qt.colorEqual(findChild(host, "statusDot").color, Theme[data.colour]))
        compare(findChild(host, "statusText").text, data.text)
        verify(!findChild(host, "statusText").truncated)
        const folder = findChild(host, "statusFolder")
        compare(folder.text.length > 0, data.state !== "first-load")
        compare(findChild(host, "statusSignIn").visible, data.state === "needs-sign-in")
        verify(host.bar.Accessible.name.startsWith(data.text))
        compare(host.bar.Accessible.role, Accessible.StatusBar)
        compare(findChild(host, "statusHint").text, "")
    }

    function test_sign_in() {
        const host = createTemporaryObject(hostComponent, testCase)
        host.status.show("needs-sign-in")
        const asked = createTemporaryObject(spyComponent, testCase, { target: host.bar, signalName: "signInRequested" })
        mouseClick(findChild(host, "statusSignIn"))
        compare(host.signIn.calls, ["signInAgain a1"])
        compare(asked.count, 1)
    }

    function test_the_age_leads_to_about_once() {
        const h = createTemporaryObject(hostComponent, testCase)
        const spy = createTemporaryObject(spyComponent, testCase, { target: h.bar, signalName: "ageRequested" })
        const age = findChild(h.bar, "statusAge")
        verify(!age.visible)
        h.status.ageText = "my-mail is 3 months old"
        verify(age.visible)
        const folder = findChild(h.bar, "statusFolder")
        verify(folder.x >= age.x + age.width, "beside each other")
        verify(h.bar.Accessible.name.includes("my-mail is 3 months old"))
        mouseClick(age)
        compare(spy.count, 1)
        verify(!age.visible, "seen")
    }

    function test_what_is_brought_in_leads_to_its_page() {
        const h = createTemporaryObject(hostComponent, testCase)
        const spy = createTemporaryObject(spyComponent, testCase, { target: h.bar, signalName: "importRequested" })
        const link = findChild(h.bar, "statusImport")
        verify(!link.visible)
        h.status.importText = "Bringing in mail · 38%"
        h.status.ageText = "my-mail is 3 months old"
        verify(link.visible)
        verify(findChild(h.bar, "statusAge").x >= link.x + link.width, "beside each other")
        verify(h.bar.Accessible.name.includes("Bringing in mail · 38%"))
        mouseClick(link)
        compare(spy.count, 1)
        h.status.importText = ""
        verify(!link.visible)
    }

    function test_no_state_yet_shows_no_dot() {
        const host = createTemporaryObject(hostComponent, testCase)
        host.status.text = ""
        verify(!findChild(host, "statusDot").visible)
    }

    // The links stay in the smallest window: what else there is gives way, and can still be read whole.
    function test_the_links_stay_in_a_small_window() {
        const host = createTemporaryObject(hostComponent, testCase, { width: 500 })
        host.status.show("offline")
        host.status.outboxText = "2 messages waiting to send · 2 need you"
        host.status.importText = "Bringing in mail · 38%"
        host.status.ageText = "my-mail is 3 months old"
        waitForRendering(host)
        const links = ["statusOutbox", "statusImport", "statusAge"].map(name => findChild(host, name))
        let end = 0
        for (const link of links) {
            verify(link.visible && link.width > 0, link.objectName)
            verify(link.x >= end, link.objectName + " after the one before")
            end = link.x + link.width
        }
        verify(end <= 500)
        const words = findChild(host, "statusText")
        verify(words.truncated && words.width > 0)
        // Cut, it is a stop, and says all of it there.
        verify(words.activeFocusOnTab)
        words.forceActiveFocus(Qt.TabFocusReason)
        const tip = findChild(words, "statusToolTip")
        tryCompare(tip, "opened", true)
        compare(tip.text, words.text)
        const cut = links.find(link => link.width < link.implicitWidth)
        verify(cut)
        cut.forceActiveFocus(Qt.TabFocusReason)
        const whole = findChild(cut, "linkToolTip")
        tryCompare(whole, "opened", true)
        compare(whole.text, cut.text)
        host.width = 1280
        waitForRendering(host)
        verify(!words.truncated && !words.activeFocusOnTab)
        for (const link of links)
            compare(link.width, link.implicitWidth)
    }

    function test_a_link_that_goes_hands_the_keyboard_on() {
        const host = createTemporaryObject(hostComponent, testCase)
        host.status.importText = "Bringing in mail · 38%"
        host.status.ageText = "my-mail is 3 months old"
        const spy = createTemporaryObject(spyComponent, testCase, { target: host.bar, signalName: "focusLeft" })
        const age = findChild(host, "statusAge")
        findChild(host, "statusImport").forceActiveFocus(Qt.TabFocusReason)
        host.status.importText = ""
        tryCompare(age, "activeFocus", true)
        compare(spy.count, 0)
        host.status.ageText = ""
        tryCompare(spy, "count", 1)
    }

    // What the state says stays; the hint goes first, then the counts are cut.
    function test_narrow() {
        const host = createTemporaryObject(hostComponent, testCase)
        host.status.show("offline")
        host.status.hint = "Esc goes back to Inbox"
        waitForRendering(host)
        verify(findChild(host, "statusHint").visible)
        host.width = 520
        waitForRendering(host)
        verify(!findChild(host, "statusHint").visible)
        verify(!findChild(host, "statusText").truncated)
        host.width = 200
        verify(findChild(host, "statusText").truncated)
        const folder = findChild(host, "statusFolder")
        compare(folder.width, 0)
    }
}
