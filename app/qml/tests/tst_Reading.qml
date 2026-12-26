import QtQuick
import QtTest
import MyMail
import "mock" as Core
import "mock/singletons" as Singletons

// The reading pane (DESIGN §3.1) in every state of the approved boards, and what it asks the core for
// (ARCHITECTURE §9.5).
TestCase {
    id: testCase

    name: "Reading"
    width: 900
    height: 900
    visible: true
    when: windowShown

    // What the web view's stand-in begins with.
    property string engineState: "shown"
    property bool engineLaidOut: true
    // How high each page is, by its name, and those whose views were closed.
    property var pageHeights: ({})
    property var closed: []

    function init() {
        engineState = "shown"
        engineLaidOut = true
        pageHeights = {}
    }

    readonly property list<string> laterCommands: ["reply", "reply-all", "forward", "archive", "delete", "move",
        "snooze", "toggle-flag", "mark-read", "mark-unread"]

    // Stands for the web view: as high as it is told, with the members the pane uses.
    Component {
        id: htmlComponent

        Item {
            property string page
            property bool paper
            property bool darkened
            property var search
            property real zoom
            property color ground
            property real pageHeight: testCase.pageHeights[page] ?? 120
            property bool starved: page.startsWith("starved")
            property bool inUse: false
            property int asked: 0
            property point place: Qt.point(0, 0)
            property int fed: 0

            function feed(byReader: bool) {
                ++fed
                asked += byReader ? 1 : 0
            }
            function close() {
                testCase.closed.push(page)
            }

            property string bodyState: testCase.engineState
            // One higher than `most` scrolls in here.
            property real most: 1000
            property real position: 0
            readonly property bool scrolls: pageHeight > most
            readonly property real contentHeight: pageHeight

            function scrollPage(distance: real): bool {
                const before = position
                position = Math.max(0, Math.min(pageHeight - most, position + distance))
                place = Qt.point(0, position)
                return position !== before
            }

            function scrollTo(y: real) {
                scrollPage(y - position)
            }

            property bool laidOut: testCase.engineLaidOut

            signal linkActivated(string url)
            signal linkPointed(string url)

            objectName: "htmlStandIn"
            implicitHeight: Math.min(pageHeight, most)
        }
    }

    Component {
        id: hostComponent

        FocusScope {
            property alias reading: reading
            property alias commands: commands
            property alias pane: pane
            property alias before: before

            width: 640
            height: 600

            Core.Reading { id: reading }
            Core.Commands { id: commands }
            Item { id: before; activeFocusOnTab: true }
            ReadingPane {
                id: pane

                anchors.fill: parent
                reading: reading
                commands: commands
                htmlView: htmlComponent
            }
        }
    }
    Component { id: spyComponent; SignalSpy {} }
    Component {
        id: replyComponent

        FocusScope {
            objectName: "replyStandIn"
            implicitHeight: 150

            Item { objectName: "replyField"; focus: true; anchors.fill: parent }
        }
    }
    Component { id: menuComponent; Item { objectName: "menuStandIn" } }

    function cleanup() {
        Session.reset()
    }

    function make(kind, properties) {
        const host = createTemporaryObject(hostComponent, testCase, properties ?? {})
        host.reading.fill(kind)
        waitForRendering(host)
        return host
    }

    function find(host, name) {
        const found = findChild(host, name)
        verify(found, name)
        return found
    }

    function spy(target, name) {
        return createTemporaryObject(spyComponent, testCase, { target: target, signalName: name })
    }

    // The children of `item` called `name`, in order.
    function all(item, name) {
        let found = item.objectName === name ? [item] : []
        for (const child of item.children)
            found = found.concat(all(child, name))
        return found
    }

    function shown(host, name) {
        const item = findChild(host, name)
        return item !== null && item.visible
    }

    // Tab from `host.before` until the end of the pane: the names of what takes the focus.
    function walk(host, most) {
        const names = []
        host.before.forceActiveFocus(Qt.TabFocusReason)
        for (let step = 0; step < most; ++step) {
            keyClick(Qt.Key_Tab)
            const item = host.Window.activeFocusItem
            if (item === host.before)
                break
            names.push(item.objectName)
        }
        return names
    }

    // --- Without a message ---------------------------------------------------------------------------

    function test_nothing_selected() {
        const host = make("none")
        verify(shown(host, "nothingTitle"))
        compare(find(host, "nothingTitle").text, "Select a message to read it")
        compare(find(host, "nothingCounts").text, "214 messages, 7 unread")
        verify(!find(host, "severalActions").visible)
        verify(!find(host, "readingScroller").visible)
        host.commands.available = laterCommands
        for (const name of ["reply", "replyAll", "forward", "archive", "delete", "move", "snooze", "flag", "markRead", "moreActions"])
            verify(!find(host, name).enabled, name)
        verify(!host.pane.pageBy(1))
    }

    function test_several_selected() {
        const host = make("several")
        compare(find(host, "severalTitle").text, "3 messages selected")
        verify(!find(host, "nothingTitle").visible)
        const actions = find(host, "severalActions")
        const names = ["archive", "delete", "move", "mark-read", "toggle-flag", "snooze"]
        for (const name of names)
            verify(!find(actions, name).enabled, name)
        host.commands.available = laterCommands
        for (const name of names) {
            const button = find(actions, name)
            compare(button.height, 40)
            mouseClick(button)
        }
        compare(host.commands.calls, names)
        // No line of buttons is wider than 420, and in a narrow pane none sticks out.
        host.width = 420
        for (const name of names) {
            const button = find(actions, name)
            const x = button.mapToItem(host, 0, 0).x
            verify(x >= 0 && x + button.width <= host.width, name)
        }
        host.reading.unread = false
        verify(find(actions, "mark-unread"))
    }

    // --- The header ----------------------------------------------------------------------------------

    function test_header_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_header(data) {
        Session.dark = data.dark
        const host = make("plain")
        compare(find(host, "readingSubject").text, "Design review notes")
        verify(!find(host, "conversationCount").visible)
        const name = find(host, "senderName")
        const address = find(host, "senderAddress")
        compare(name.text, "Aiko Kimura")
        compare(address.text, "<aiko.kimura@example.com>")
        compare(address.y, name.y)
        verify(address.x > name.width)
        compare(find(host, "senderSummary").text, "to you · Today 08:05")
        compare(find(host, "senderAvatar").width, 38)
        verify(Qt.colorEqual(find(host, "senderAvatar").textColor, Theme.muted))
        verify(!find(host, "nameMismatch").visible)
        host.reading.setProperty(0, "unread", true)
        verify(Qt.colorEqual(find(host, "senderAvatar").textColor, Theme.accent))
        compare(find(host, "senderRow").Accessible.name, "Aiko Kimura, aiko.kimura@example.com, to you · Today 08:05")
    }

    function test_an_address_is_never_cut_data() {
        return [{ tag: "narrow", width: 420, scale: 1 }, { tag: "narrow, large text", width: 420, scale: 1.5 }]
    }

    function test_an_address_is_never_cut(data) {
        Session.textScale = data.scale
        const host = make("plain", { width: data.width })
        host.reading.setProperty(0, "sender", "Somebody with a name that takes up all of the line and more")
        host.reading.setProperty(0, "address", "a.very.long.address.that.goes.on.and.on@mail.department.example.com")
        const name = find(host, "senderName")
        const address = find(host, "senderAddress")
        tryVerify(() => address.lineCount > 1)
        verify(!address.truncated)
        verify(name.truncated)
        verify(address.y >= name.height)
        verify(find(host, "senderSummary").y >= address.y + address.height)
        verify(address.contentWidth <= address.width + 0.5)
    }

    function test_no_name_and_no_address() {
        const host = make("plain")
        host.reading.setProperty(0, "sender", "")
        compare(find(host, "senderAddress").x, 0)
        compare(find(host, "senderAddress").y, 0)
        host.reading.setProperty(0, "sender", "Mail Delivery")
        host.reading.setProperty(0, "address", "")
        compare(find(host, "senderAddress").text, "")
        compare(find(host, "senderSummary").y, find(host, "senderName").height)
    }

    function test_details() {
        const host = make("plain")
        const row = find(host, "senderRow")
        verify(!shown(host, "senderDetails"))
        mouseClick(row)
        verify(shown(host, "senderDetails"))
        waitForRendering(host)
        verify(row.Accessible.expandable && row.Accessible.expanded)
        const people = all(find(host, "senderDetails"), "detailsWho").map(label => label.text)
        compare(people, ["Aiko Kimura <aiko.kimura@example.com>", "You <you@example.com>",
                         "Sam Lee <sam.lee@example.org>", "Tuesday 15 December 2026, 08:05"])
        const copies = all(find(host, "senderDetails"), "detailsCopy")
        compare(copies.map(copy => copy.visible), [true, true, true, false])
        compare(copies[2].Accessible.name, "Copy sam.lee@example.org")
        mouseClick(copies[2])
        compare(host.reading.calls, ["copyAddress 0 2"])
        compare(copies[2].text, "Copied")
        compare(copies[1].text, "Copy")
        tryCompare(copies[2], "text", "Copy", 3000)
        mouseClick(row)
        verify(!shown(host, "senderDetails"))
        // Another message starts with its details closed.
        mouseClick(row)
        host.reading.fill("plain")
        verify(!shown(host, "senderDetails"))
    }

    function test_a_name_that_hides_another_address() {
        const host = make("mismatch")
        verify(find(host, "nameMismatch").visible)
        compare(find(host, "senderAddress").text, "<alerts@login-check.example>")
    }

    function test_markup_is_shown_as_it_is() {
        const host = make("plain")
        const hostile = "<img src=\"https://example.com/x.png\"><b>Aiko</b>"
        host.reading.subject = hostile
        host.reading.setProperty(0, "sender", hostile)
        host.reading.setProperty(0, "bodyText", hostile)
        for (const name of ["readingSubject", "senderName", "bodyText"]) {
            compare(find(host, name).text, hostile)
            compare(find(host, name).textFormat, Text.PlainText)
        }
    }

    // --- The toolbar ---------------------------------------------------------------------------------

    function test_toolbar_works_with_the_core() {
        const host = make("plain")
        for (const name of ["reply", "replyAll", "forward", "archive", "delete", "move", "snooze", "flag", "markRead"])
            verify(!find(host, name).enabled, name)
        host.commands.available = laterCommands
        for (const name of ["reply", "replyAll", "forward", "archive", "delete", "move", "snooze", "flag", "markRead"])
            mouseClick(find(host, name))
        compare(host.commands.calls, ["reply", "reply-all", "forward", "archive", "delete", "move", "snooze",
                                      "toggle-flag", "mark-unread"])
        compare(find(host, "flag").text, "Flag")
        host.reading.flagged = true
        compare(find(host, "flag").text, "Clear flag")
        verify(Qt.colorEqual(find(host, "flag").idleColor, Theme.warning))
        compare(find(host, "markRead").text, "Mark as unread")
        host.reading.unread = true
        compare(find(host, "markRead").text, "Mark as read")
        mouseClick(find(host, "markRead"))
        compare(host.commands.calls[9], "mark-read")
    }

    function test_toolbar_narrow() {
        const host = make("plain", { width: 559 })
        verify(!find(host, "reply").visible)
        verify(find(host, "replyIcon").visible)
        compare(find(host, "replyIcon").Accessible.name, "Reply")
        host.width = 560
        verify(find(host, "reply").visible)
        verify(!find(host, "replyIcon").visible)
        // With large text the buttons go on a second line, and none is out of sight.
        Session.textScale = 1.5
        host.width = 420
        const bar = find(host, "readingToolbar")
        tryVerify(() => bar.height > 48)
        for (const button of bar.buttons.filter(button => button.visible)) {
            const at = button.mapToItem(bar, 0, 0)
            verify(at.x >= 0 && at.x + button.width <= bar.width && at.y >= 0 && at.y + button.height <= bar.height,
                   button.objectName)
        }
    }

    // A search result that is still fetched: its page is there, and nothing can be done with it yet.
    function test_nothing_is_done_with_what_only_the_server_has() {
        const host = make("plain")
        host.commands.available = laterCommands
        const buttons = ["reply", "delete", "moreActions"].map(name => find(host, name))
        verify(buttons.every(button => button.enabled))
        host.reading.onlyOnServer = true
        verify(buttons.every(button => !button.enabled))
        verify(find(host, "senderRow").visible)
        host.reading.onlyOnServer = false
        verify(buttons.every(button => button.enabled))
    }

    // A message that is a file is in none of the accounts (DESIGN §3.43).
    function test_a_message_that_is_a_file() {
        const host = make("plain")
        host.commands.available = laterCommands
        const notice = find(host, "fileNotice")
        verify(!notice.visible && !find(host, "copyToFolder").visible)
        host.reading.fileText = "This message is a file: offer-2014.eml. It is in none of your accounts."
        host.reading.fileName = "offer-2014.eml"
        verify(notice.visible)
        compare(notice.message, host.reading.fileText)
        const bar = find(host, "readingToolbar")
        const names = () => bar.buttons.filter(button => button.visible).map(button => button.objectName)
        compare(names(), ["reply", "forward", "copyToFolder"])
        compare(find(host, "copyToFolder").text, "Copy to a folder…")
        host.width = 420
        compare(names(), ["replyIcon", "forwardIcon", "copyToFolder"])
        for (const button of bar.buttons.filter(button => button.visible)) {
            const at = button.mapToItem(bar, 0, 0)
            verify(at.x >= 0 && at.x + button.width <= bar.width, button.objectName)
        }
        host.commands.available = ["reply", "forward"]
        verify(!find(host, "copyToFolder").enabled)
        host.commands.available = ["reply", "forward", "move"]
        waitForRendering(host)
        mouseClick(find(host, "copyToFolder"))
        compare(host.commands.calls, ["move"])
    }

    function test_toolbar_keys() {
        const host = make("plain")
        host.commands.available = ["reply", "forward", "delete"]
        host.before.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(find(host, "reply").visualFocus)
        // The ones that do not work are passed over.
        keyClick(Qt.Key_Right)
        verify(find(host, "forward").activeFocus)
        keyClick(Qt.Key_End)
        verify(find(host, "moreActions").activeFocus)
        keyClick(Qt.Key_Right)
        verify(find(host, "moreActions").activeFocus)
        keyClick(Qt.Key_Left)
        verify(find(host, "delete").activeFocus)
        // One Tab stop, which remembers where it was.
        keyClick(Qt.Key_Tab)
        verify(find(host, "senderRow").activeFocus)
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        verify(find(host, "delete").activeFocus)
        keyClick(Qt.Key_Home)
        verify(find(host, "reply").activeFocus)
        keyClick(Qt.Key_Left)
        verify(find(host, "reply").activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(host.commands, "calls", ["reply"])
        // What it stands on stops working: Tab finds the next that does.
        host.commands.available = ["forward"]
        compare(find(host, "readingToolbar").stop, find(host, "forward"))
    }

    function test_more_menu() {
        const host = make("html")
        const more = find(host, "moreActions")
        // The window opens the core's menu under the button.
        const asked = createTemporaryObject(spyComponent, testCase, { target: host.pane, signalName: "moreRequested" })
        mouseClick(more)
        compare(asked.count, 1)
        compare(asked.signalArguments[0][1], false)
        more.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(asked.signalArguments[1][1], true)
        const dates = createTemporaryObject(spyComponent, testCase, { target: host.pane, signalName: "datesRequested" })
        host.commands.available = ["toggle-flag"]
        mouseClick(find(host, "flag"), 10, 10, Qt.RightButton)
        tryCompare(dates, "count", 1)
    }

    // --- Pictures ------------------------------------------------------------------------------------

    function test_pictures() {
        const host = make("html")
        const bar = find(host, "picturesBar")
        verify(bar.visible)
        compare(find(host, "picturesText").text, "Pictures blocked to protect your privacy.")
        compare(find(host, "picturesAlways").text, "Always for Shop")
        compare(bar.height, 40)
        verify(!bar.stacked)
        mouseClick(find(host, "picturesOnce"))
        compare(host.reading.calls, ["showPictures 0"])
        verify(!bar.visible)
    }

    // A message that has too many itself: nothing to press would help.
    function test_too_many_pictures_in_one_message() {
        const host = make("html")
        const bar = find(host, "picturesBar")
        host.reading.setProperty(0, "picturesBlocked", false)
        verify(!bar.visible)
        for (const [missing, more] of [["full", ""], ["files", " They are among the files."]]) {
            host.reading.setProperty(0, "picturesMissing", missing)
            verify(bar.visible)
            compare(find(host, "picturesText").text, "Some pictures are not shown because there are too many." + more)
            compare(bar.Accessible.name, find(host, "picturesText").text)
            verify(!find(host, "picturesOnce").visible)
            verify(!find(host, "picturesAlways").visible)
            compare(bar.height, 40)
        }
        // Narrow, the words take the lines they need and the bar goes around them.
        const narrow = make("html", { width: 330 })
        narrow.reading.setProperty(0, "picturesBlocked", false)
        narrow.reading.setProperty(0, "picturesMissing", "files")
        const words = find(narrow, "picturesText")
        waitForRendering(narrow)
        verify(words.lineCount > 1)
        const around = find(narrow, "picturesBar")
        verify(!around.stacked)
        compare(around.height, words.height + 2 * Theme.space4)
    }

    // A sender who may be somebody else is not offered "Always".
    function test_pictures_only_this_once() {
        const host = make("html")
        host.reading.setProperty(0, "picturesFrom", "")
        const bar = find(host, "picturesBar")
        verify(!find(host, "picturesAlways").visible)
        waitForRendering(host)
        const once = find(host, "picturesOnce")
        compare(once.mapToItem(bar, once.width, 0).x, bar.width - Theme.space4)
        mouseClick(once)
        compare(host.reading.calls, ["showPictures 0"])
    }

    function test_pictures_narrow_with_a_long_address() {
        const host = make("html", { width: 420 })
        host.reading.setProperty(0, "picturesFrom", "a.very.long.address.that.goes.on.and.on.and.on@mail.example.com")
        const bar = find(host, "picturesBar")
        tryCompare(bar, "stacked", true)
        waitForRendering(host)
        for (const name of ["picturesText", "picturesOnce", "picturesAlways"]) {
            const item = find(host, name)
            const at = item.mapToItem(bar, 0, 0)
            verify(at.x >= 0 && at.x + item.width <= bar.width, name)
            verify(at.y >= 0 && at.y + item.height <= bar.height, name)
        }
    }

    // DESIGN §2.1, "Which ground": what is read stands on `pane`, a card in it on `window`.
    function test_the_grounds_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_the_grounds(data) {
        Session.dark = data.dark
        const host = make("invitation")
        verify(Qt.colorEqual(find(host, "readingGround").color, Theme.pane))
        verify(Qt.colorEqual(find(host, "invitationCard").color, Theme.window))
        // A page without colours of its own takes the pane's.
        host.reading.setProperty(0, "bodyState", "html")
        host.reading.setProperty(0, "page", "one")
        tryVerify(() => find(host, "htmlLoader")?.item)
        verify(Qt.colorEqual(find(host, "htmlLoader").item.ground, Theme.pane))
    }

    function test_the_grounds_of_a_conversation(data) {
        const host = make("conversation")
        const messages = all(host, "readingMessage")
        for (const message of messages)
            verify(Qt.colorEqual(find(message, "messageCard").color, Theme.window))
        host.reading.setProperty(0, "bodyState", "html")
        host.reading.setProperty(0, "page", "one")
        tryVerify(() => find(messages[0], "htmlLoader")?.item)
        verify(Qt.colorEqual(find(messages[0], "htmlLoader").item.ground, Theme.window))
    }

    // --- The invitation ------------------------------------------------------------------------------

    function test_invitation() {
        const host = make("invitation")
        compare(find(host, "invitationTitle").text, "Q1 planning")
        compare(find(host, "invitationWhen").text, "Thursday 17 December, 14:00–15:00 · Room 4 and online")
        compare(find(host, "invitationAvailability").text, "You are free then")
        verify(Qt.colorEqual(find(host, "availabilityIcon").color, Theme.positive))
        verify(find(host, "invitationActions").visible)
        verify(!find(host, "invitationOutcome").visible)
        mouseClick(find(host, "maybeButton"))
        waitForRendering(host)
        compare(host.reading.calls, ["answerInvitation 0 tentative"])
        verify(!find(host, "invitationActions").visible)
        compare(find(host, "invitationOutcomeText").text, "You said maybe")
        // Change brings the answers back; the answer it had is still the core's until another is given.
        mouseClick(find(host, "changeAnswer"))
        waitForRendering(host)
        verify(find(host, "invitationActions").visible)
        mouseClick(find(host, "declineButton"))
        compare(host.reading.calls, ["answerInvitation 0 tentative", "answerInvitation 0 declined"])
        compare(find(host, "invitationOutcomeText").text, "You declined")
    }

    // The second press of a quick pair, with either key, does nothing on a button that was just given the keyboard; afterwards a press counts.
    function pressTooSoon(button: var) {
        verify(button.activeFocus)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        rest(button)
    }
    function rest(button: var) {
        wait(button.hold.gap + 20)
    }

    function test_invitation_with_the_keyboard() {
        const host = make("invitation")
        find(host, "acceptButton").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(host.reading, "calls", ["answerInvitation 0 accepted"])
        // A double Enter answers once, and doesn't open the answers again.
        pressTooSoon(find(host, "changeAnswer"))
        verify(!find(host, "invitationActions").visible)
        keyClick(Qt.Key_Return)
        tryVerify(() => find(host, "acceptButton").activeFocus)
        // Nor does one on Change answer.
        pressTooSoon(find(host, "acceptButton"))
        compare(host.reading.calls, ["answerInvitation 0 accepted"])
        keyClick(Qt.Key_Return)
        tryCompare(host.reading, "calls", ["answerInvitation 0 accepted", "answerInvitation 0 accepted"])
    }

    readonly property string readableWords: "You always encrypt to Mateo Silva, but mails about meetings can't be encrypted."

    // The answer would go readable to somebody the user always encrypts to: nothing goes without a yes of its own.
    function test_an_answer_that_would_go_readable_is_asked_about() {
        const host = make("invitation")
        const accept = find(host, "acceptButton")
        const question = findChild(host.pane, "answerQuestion")
        verify(!host.pane.engaged)
        for (const [key, call] of [[Qt.Key_Return, "settleAnswer false"], [Qt.Key_Escape, "settleAnswer false"]]) {
            host.reading.calls = []
            accept.forceActiveFocus(Qt.TabFocusReason)
            host.reading.answerAsked(readableWords)
            tryVerify(() => question.opened)
            verify(host.pane.engaged, "the pane's keys rest")
            compare(question.title, "Send this without encryption?")
            compare(findChild(question.contentItem, "confirmMessage").text, readableWords)
            const keep = findChild(question.contentItem, "confirmCancel")
            compare(keep.text, "Don't send")
            compare(findChild(question.contentItem, "confirmAct").text, "Send anyway")
            verify(keep.visualFocus, "the keyboard is on the safe answer")
            keyClick(key)
            tryVerify(() => !question.visible)
            compare(host.reading.calls, [call], "once")
            verify(accept.activeFocus, "the keyboard is back where it was")
        }
    }

    // As it goes in the app: the answer stands there at once, nothing can be pressed while it is made, and the question comes before the
    // card is as it was. What had the keyboard is hidden then.
    function askWhileItIsMade(host) {
        const invitation = host.reading.get(0).invitation
        find(host, "acceptButton").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => find(host, "changeAnswer").activeFocus)
        invitation.setProperty(0, "canAnswer", false)
        host.reading.answerAsked(readableWords)
        invitation.setProperty(0, "answer", "")
        invitation.setProperty(0, "answerText", "")
        invitation.setProperty(0, "canAnswer", true)
        const question = findChild(host.pane, "answerQuestion")
        tryVerify(() => question.opened && question.settled)
        verify(findChild(question.contentItem, "confirmCancel").activeFocus, "the card takes nothing from the question")
        return question
    }

    function test_dont_send_gives_the_keyboard_back_to_the_answers() {
        const host = make("invitation")
        const question = askWhileItIsMade(host)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !question.visible)
        tryVerify(() => find(host, "acceptButton").activeFocus)
        verify(find(host, "acceptButton").visualFocus)
        // "Don't send" was pressed twice: that is no yes to the invitation.
        const before = host.reading.calls.slice()
        pressTooSoon(find(host, "acceptButton"))
        compare(host.reading.calls, before)
        keyClick(Qt.Key_Return)
        tryCompare(host.reading, "calls", [...before, "answerInvitation 0 accepted"])
    }

    // Said at once and taken back again, as it can't go out by itself: all of that before the question comes.
    function test_an_answer_that_is_taken_back_leaves_the_keyboard_at_the_answers() {
        const host = make("invitation")
        const invitation = host.reading.get(0).invitation
        const accept = find(host, "acceptButton")
        accept.forceActiveFocus(Qt.TabFocusReason)
        rest(accept)
        keyClick(Qt.Key_Space)
        invitation.setProperty(0, "answer", "accepted")
        invitation.setProperty(0, "answerText", "You accepted")
        tryVerify(() => find(host, "changeAnswer").activeFocus)
        invitation.setProperty(0, "answer", "")
        invitation.setProperty(0, "answerText", "")
        tryVerify(() => accept.activeFocus)
        wait(0)
        verify(accept.activeFocus)
        const question = findChild(host.pane, "answerQuestion")
        host.reading.answerAsked(readableWords)
        tryVerify(() => question.opened && question.settled)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !question.visible)
        tryVerify(() => accept.activeFocus)
        // Moved on by the user: an answer that is taken back later moves nothing.
        rest(accept)
        keyClick(Qt.Key_Space)
        invitation.setProperty(0, "answer", "accepted")
        invitation.setProperty(0, "answerText", "You accepted")
        tryVerify(() => find(host, "changeAnswer").activeFocus)
        host.before.forceActiveFocus(Qt.TabFocusReason)
        invitation.setProperty(0, "answer", "")
        invitation.setProperty(0, "answerText", "")
        wait(0)
        verify(host.before.activeFocus)
    }

    // Change goes a moment before the answers come back, and the keyboard rests on the message until then: on its text while a screen reader
    // runs.
    function test_dont_send_gives_the_keyboard_back_from_the_message_data() {
        return [
            { tag: "without a screen reader", aloud: false },
            { tag: "with a screen reader", aloud: true }
        ]
    }

    function test_dont_send_gives_the_keyboard_back_from_the_message(data) {
        const host = make("invitation")
        host.reading.readAloud = data.aloud
        const invitation = host.reading.get(0).invitation
        find(host, "acceptButton").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        invitation.setProperty(0, "answer", "accepted")
        invitation.setProperty(0, "answerText", "You accepted")
        tryVerify(() => find(host, "changeAnswer").activeFocus)
        invitation.setProperty(0, "canAnswer", false)
        invitation.setProperty(0, "answer", "")
        invitation.setProperty(0, "answerText", "")
        tryVerify(() => find(host, data.aloud ? "readingAloud" : "readingScroller").activeFocus)
        host.reading.answerAsked(readableWords)
        const question = findChild(host.pane, "answerQuestion")
        tryVerify(() => question.opened && question.settled)
        invitation.setProperty(0, "canAnswer", true)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !question.visible)
        tryVerify(() => find(host, "acceptButton").activeFocus)
    }

    function test_send_anyway_gives_the_keyboard_to_change() {
        const host = make("invitation")
        const invitation = host.reading.get(0).invitation
        const question = askWhileItIsMade(host)
        keyClick(Qt.Key_Tab)
        verify(findChild(question.contentItem, "confirmAct").activeFocus)
        keyClick(Qt.Key_Return)
        // It is made once more, and there is nothing to press until it is.
        invitation.setProperty(0, "answer", "accepted")
        invitation.setProperty(0, "answerText", "You accepted")
        invitation.setProperty(0, "canAnswer", false)
        tryVerify(() => !question.visible)
        const change = find(host, "changeAnswer")
        verify(!change.visible && !find(host, "acceptButton").visible)
        invitation.setProperty(0, "canAnswer", true)
        tryVerify(() => change.activeFocus)
    }

    function test_the_keyboard_stays_where_it_went_after_a_question() {
        const host = make("invitation")
        const invitation = host.reading.get(0).invitation
        const question = askWhileItIsMade(host)
        invitation.setProperty(0, "canAnswer", false)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !question.visible)
        // The user goes on elsewhere before the card can be answered again.
        const before = find(host, "senderRow")
        before.forceActiveFocus(Qt.TabFocusReason)
        invitation.setProperty(0, "canAnswer", true)
        wait(0)
        verify(before.activeFocus)
    }

    function test_send_anyway_waits_out_a_double_click() {
        const host = make("invitation")
        const question = findChild(host.pane, "answerQuestion")
        host.reading.answerAsked(readableWords)
        const act = findChild(question.contentItem, "confirmAct")
        verify(!question.settled)
        act.clicked()
        verify(question.visible)
        compare(host.reading.calls, [], "meant for what was there before")
        tryVerify(() => question.opened && question.settled)
        act.clicked()
        tryVerify(() => !question.visible)
        compare(host.reading.calls, ["settleAnswer true"])
    }

    // The next one comes in the moment the one before is answered.
    function test_one_question_about_an_answer_follows_the_other() {
        const host = make("invitation")
        const question = findChild(host.pane, "answerQuestion")
        host.reading.answerAsked("one")
        tryVerify(() => question.opened && question.settled)
        findChild(question.contentItem, "confirmAct").clicked()
        host.reading.answerAsked("two")
        tryVerify(() => question.opened && !question.keeper.leaving)
        compare(findChild(question.contentItem, "confirmMessage").text, "two")
        verify(findChild(question.contentItem, "confirmCancel").activeFocus)
        findChild(question.contentItem, "confirmCancel").clicked()
        tryVerify(() => !question.visible)
        compare(host.reading.calls, ["settleAnswer true", "settleAnswer false"])
    }

    function test_invitation_conflict_and_unknown() {
        const host = make("invitation")
        const invitation = host.reading.get(0).invitation
        invitation.setProperty(0, "availability", "conflict")
        invitation.setProperty(0, "availabilityText", "Conflicts with Platform stand-up")
        verify(Qt.colorEqual(find(host, "availabilityIcon").color, Theme.warning))
        verify(Qt.colorEqual(find(host, "invitationAvailability").color, Theme.textSoft))
        invitation.setProperty(0, "availability", "")
        invitation.setProperty(0, "availabilityText", "")
        verify(!find(host, "invitationAvailability").visible)
    }

    function test_invitation_propose() {
        const host = make("invitation")
        const button = find(host, "proposeButton")
        verify(button.visible)
        const asked = spy(host.pane, "proposeRequested")
        mouseClick(button)
        compare(asked.count, 1)
        compare(Array.from(asked.signalArguments[0]), [0, button, false])
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(Array.from(asked.signalArguments[1]), [0, button, true])
        host.reading.get(0).invitation.setProperty(0, "canPropose", false)
        verify(!button.visible)
    }

    // The panel has given the focus back to its button when the core says the answer: the button goes, and
    // the keyboard with it to Change.
    function test_invitation_proposed_keeps_the_keyboard() {
        const host = make("invitation")
        const invitation = host.reading.get(0).invitation
        const say = (answer, words) => {
            invitation.setProperty(0, "answer", answer)
            invitation.setProperty(0, "answerText", words)
        }
        find(host, "proposeButton").forceActiveFocus(Qt.TabFocusReason)
        const words = "You said maybe and proposed Friday 18 December, 14:00–15:00"
        say("tentative", words)
        compare(find(host, "invitationOutcomeText").text, words)
        tryVerify(() => find(host, "changeAnswer").activeFocus)
        rest(find(host, "changeAnswer"))
        // Changed to another time: the answers go again, though the answer is the same.
        keyClick(Qt.Key_Return)
        tryVerify(() => find(host, "acceptButton").activeFocus)
        find(host, "proposeButton").forceActiveFocus(Qt.TabFocusReason)
        say("tentative", "You said maybe and proposed Monday 21 December, 14:00–15:00")
        verify(!find(host, "invitationActions").visible)
        tryVerify(() => find(host, "changeAnswer").activeFocus)
        // Somewhere else, the keyboard stays there.
        host.before.forceActiveFocus(Qt.TabFocusReason)
        say("", "")
        say("declined", "You declined and proposed Monday 21 December, 14:00–15:00")
        wait(0)
        verify(host.before.activeFocus)
    }

    // What came by mail from somebody else than the organiser: a warning, what the calendar has, and only the way there.
    function test_a_change_from_somebody_else() {
        const host = make("not-the-organiser")
        const warning = find(host, "invitationWarning")
        verify(warning.visible && warning.height > 0)
        compare(warning.text, "Priya Raman organises this meeting, but this mail came from sam.lee@example.net. "
                              + "Your calendar was not changed. If in doubt, ask Priya.")
        compare(warning.glyph, "warning")
        verify(Qt.colorEqual(warning.signColor, Theme.warning))
        verify(!find(host, "invitationUncertain").visible)
        const there = find(host, "invitationDifference")
        compare(there.text, "In your calendar: Thursday 17 December, 13:00–14:00")
        verify(warning.y < there.y, "the warning is first")
        for (const name of ["invitationActions", "invitationOutcome", "proposeButton", "removeFromCalendar"])
            verify(!find(host, name).visible, name)
        compare(find(host, "invitationCard").Accessible.name,
                "Meeting: Q1 planning. Thursday 17 December, 14:00–15:00 · Room 4 and online. "
                + "Priya Raman organises this meeting, but this mail came from sam.lee@example.net. "
                + "Your calendar was not changed. If in doubt, ask Priya. In your calendar: Thursday 17 December, 13:00–14:00")
        const way = find(host, "showInCalendar")
        compare(way.text, "Show in calendar")
        verify(!find(host, "calendarOffer").visible)
        mouseClick(way)
        compare(host.reading.calls, ["showInCalendar 0"])
        // A long line goes on in the next one, inside the card.
        host.width = 420
        waitForRendering(host)
        const card = find(host, "invitationCard")
        verify(warning.height > Theme.textMdLine)
        verify(warning.mapToItem(card, warning.width, 0).x <= card.width)
    }

    // The usual case at a mail server: said quietly, after what differs.
    function test_a_change_nobody_can_check() {
        const host = make("uncertain")
        const line = find(host, "invitationUncertain")
        verify(line.visible)
        compare(line.glyph, "info")
        verify(Qt.colorEqual(line.signColor, Theme.muted))
        compare(line.text, "my-mail can't tell whether this really came from Priya. Your calendar was not changed.")
        verify(!find(host, "invitationWarning").visible)
        const column = line.parent
        const differences = Array.from(column.children).filter(child => child.objectName === "invitationDifference")
        compare(differences.map(one => one.text), ["instead of Thursday 17 December, 13:00–14:00", "Room 4 instead of Room 2"])
        verify(differences.every(one => one.y < line.y))
        // An invitation in order has none of it.
        host.reading.fill("invitation")
        for (const name of ["invitationUncertain", "invitationWarning"])
            verify(!find(host, name).visible, name)
        verify(!findChild(host, "invitationDifference"))
    }

    // Another room: the answer stays, and one press brings the calendar up to date.
    function test_a_change_that_leaves_the_answer() {
        const host = make("another-room")
        const card = find(host, "invitationCard")
        const stays = find(host, "invitationStays")
        verify(stays.visible)
        compare(stays.text, "You accepted, and that stays")
        verify(find(host, "invitationDifference").y < stays.y && stays.y < find(host, "invitationUncertain").y)
        for (const name of ["invitationActions", "invitationOutcome", "showInCalendar", "invitationGuest", "invitationTimeChanged",
                            "invitationCalendarDone", "invitationCalendarFailed"])
            verify(!find(host, name).visible, name)
        compare(card.Accessible.name,
                "Meeting: Q1 planning. Thursday 17 December, 14:00–15:00 · Room 4 and online. Room 2 instead of Room 4. "
                + "You accepted, and that stays. my-mail can't tell whether this really came from Priya, so your calendar still "
                + "has Room 4")
        const offer = find(host, "calendarOffer")
        compare(offer.text, "Update my calendar")
        mouseClick(offer)
        offer.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(host.reading.calls, ["takeIntoCalendar 0", "takeIntoCalendar 0"])
        const invitation = host.reading.get(0).invitation
        invitation.setProperty(0, "calendarFailed", "Couldn't save “Q1 planning”.")
        const failed = find(host, "invitationCalendarFailed")
        verify(failed.visible)
        verify(Qt.colorEqual(failed.signColor, Theme.warning))
        for (const [name, value] of Object.entries({ calendarFailed: "", stays: "", differences: "", doubt: "", doubtText: "",
                                                     canAnswer: true, answerText: "You accepted",
                                                     calendarDone: "Your calendar is up to date", offer: "" }))
            invitation.setProperty(0, name, value)
        compare(find(host, "invitationCalendarDone").text, "Your calendar is up to date")
        compare(find(host, "invitationOutcomeText").text, "You accepted")
        verify(!failed.visible && !stays.visible && !offer.visible)
        // The keyboard stays at the card.
        tryVerify(() => find(host, "changeAnswer").activeFocus)
    }

    // What a guest answered: the sign says it too, and the user adds it.
    function test_a_guests_answer() {
        const host = make("guest")
        const line = find(host, "invitationGuest")
        verify(line.visible)
        compare(line.text, "Lena declined: “I'm travelling, please send me the notes.”")
        const invitation = host.reading.get(0).invitation
        for (const [guest, glyph, colour] of [["declined", "window-close", Theme.negative], ["tentative", "info", Theme.muted],
                                              ["accepted", "check", Theme.positive]]) {
            invitation.setProperty(0, "guest", guest)
            compare(line.glyph, glyph)
            verify(Qt.colorEqual(line.signColor, colour), guest)
        }
        const offer = find(host, "calendarOffer")
        compare(offer.text, "Add to the guest list")
        offer.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(host.reading.calls, ["takeIntoCalendar 0"])
        for (const [name, value] of Object.entries({ doubt: "", doubtText: "", calendarDone: "On your guest list",
                                                     show: "Show in calendar", offer: "" }))
            invitation.setProperty(0, name, value)
        verify(find(host, "invitationCalendarDone").visible)
        tryVerify(() => find(host, "showInCalendar").activeFocus)
        rest(find(host, "showInCalendar"))
        keyClick(Qt.Key_Space)
        compare(host.reading.calls, ["takeIntoCalendar 0", "showInCalendar 0"])
        host.width = 420
        waitForRendering(host)
        const card = find(host, "invitationCard")
        for (const name of ["invitationGuest", "invitationCalendarDone", "showInCalendar"]) {
            const one = find(host, name)
            verify(one.mapToItem(card, one.width, 0).x <= card.width, name)
            verify(one.mapToItem(card, 0, one.height).y <= card.height, name)
        }
    }

    function test_an_answer_the_calendar_did_not_take() {
        const host = make("not-in-calendar")
        compare(find(host, "invitationOutcomeText").text, "Priya gets your answer, but your calendar didn't take it.")
        verify(find(host, "invitationNotTold").visible)
        verify(!find(host, "sendAnswerAgain").visible)
        const again = find(host, "tryCalendarAgain")
        compare(again.text, "Try again")
        mouseClick(again)
        again.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(host.reading.calls, ["tryCalendarAgain 0", "tryCalendarAgain 0"])
        // It is the only way on, as long as it is needed; then the keyboard stays at the card.
        const change = find(host, "changeAnswer")
        verify(again.activeFocus && !change.visible)
        const invitation = host.reading.get(0).invitation
        invitation.setProperty(0, "canTryCalendar", false)
        invitation.setProperty(0, "calendarRefused", false)
        invitation.setProperty(0, "answerText", "You accepted")
        verify(!again.visible && change.visible)
        tryCompare(change, "activeFocus", true)
    }

    // Trying again would tell Priya a second time: the card warns, and only another answer can be given.
    function test_an_answer_the_calendar_never_takes() {
        const host = make("not-in-calendar")
        host.reading.get(0).invitation.setProperty(0, "canTryCalendar", false)
        compare(find(host, "invitationOutcomeText").text, "Priya gets your answer, but your calendar didn't take it.")
        verify(find(host, "invitationNotTold").visible)
        verify(!find(host, "tryCalendarAgain").visible && find(host, "changeAnswer").visible)
    }

    // They have no card: the bar says where they are, and in a narrow window all of it.
    function test_several_invitations_have_a_bar() {
        const host = make("attachments")
        const bar = find(host, "invitationsBar")
        verify(!bar.visible)
        const words = "3 invitations came in this mail. They are below, as files."
        host.reading.setProperty(0, "invitationsText", words)
        verify(bar.visible && Qt.colorEqual(bar.color, Theme.selectionInactive))
        verify(!findChild(host, "invitationCard"))
        const said = find(host, "invitationsText")
        compare(said.text, words)
        compare(bar.Accessible.name, words)
        const one = bar.height
        host.width = 260
        waitForRendering(host)
        verify(bar.height > one && !said.truncated)
        verify(said.x + said.width <= bar.width && said.y + said.height <= bar.height)
    }

    // Nobody got the answer: it is asked for again, and the card says why.
    function test_an_answer_to_a_time_that_changed() {
        const host = make("invitation")
        const words = "The time changed before your answer went out, so it wasn't sent. Please answer again."
        const line = find(host, "invitationTimeChanged")
        verify(!line.visible)
        const invitation = host.reading.get(0).invitation
        invitation.setProperty(0, "timeChanged", words)
        verify(line.visible)
        compare(line.text, words)
        compare(line.glyph, "warning")
        verify(line.y < find(host, "invitationActions").y)
        mouseClick(find(host, "acceptButton"))
        verify(!line.visible, "it was answered")
    }

    // The time somebody proposes for the user's own meeting: to be read, with nothing to press.
    function test_a_proposal_of_somebody_else() {
        const host = make("invitation")
        const invitation = host.reading.get(0).invitation
        const words = "Said maybe and proposes this time instead of Thursday 17 December, 14:00–15:00"
        for (const [name, value] of Object.entries({ canAnswer: false, canPropose: false, answer: "",
                                                     availability: "", availabilityText: "", answerText: words,
                                                     when: "Friday 18 December, 14:00–15:00 · Room 4" }))
            invitation.setProperty(0, name, value)
        compare(find(host, "invitationOutcomeText").text, words)
        for (const name of ["invitationActions", "changeAnswer", "removeFromCalendar"])
            verify(!find(host, name).visible, name)
    }

    // The mail with the answer was not sent: that is said, and one press sends it.
    function test_an_answer_that_was_not_sent() {
        const host = make("not-told")
        const words = find(host, "invitationOutcomeText")
        compare(words.text, "You accepted, but Priya wasn't told: the mail couldn't be sent.")
        const sign = find(host, "invitationNotTold")
        verify(sign.visible)
        compare(sign.glyph, "warning")
        verify(Qt.colorEqual(sign.color, Theme.warning))
        const again = find(host, "sendAnswerAgain")
        compare(again.text, "Send again")
        mouseClick(again)
        compare(host.reading.calls, ["sendAnswerAgain 0"])
        // It is the only way on, as long as it is needed.
        verify(!find(host, "changeAnswer").visible)
        // From the keyboard: the button goes once the mail is on its way, and the keyboard stays at the card.
        again.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(host.reading.calls, ["sendAnswerAgain 0", "sendAnswerAgain 0"])
        verify(again.activeFocus)
        const invitation = host.reading.get(0).invitation
        invitation.setProperty(0, "canSendAgain", false)
        invitation.setProperty(0, "answerText", "You accepted")
        verify(!sign.visible && !again.visible)
        compare(words.text, "You accepted")
        verify(find(host, "changeAnswer").visible)
        tryCompare(find(host, "changeAnswer"), "activeFocus", true)
    }

    function test_an_answer_that_was_not_sent_in_a_narrow_window() {
        const host = make("not-told")
        host.width = 420
        waitForRendering(host)
        const card = find(host, "invitationCard")
        for (const name of ["invitationOutcomeText", "sendAnswerAgain"]) {
            const one = find(host, name)
            verify(one.mapToItem(card, one.width, 0).x <= card.width, name)
            verify(one.mapToItem(card, 0, one.height).y <= card.height, name)
        }
        verify(find(host, "invitationOutcomeText").height > Theme.control)
    }

    function test_invitation_cancelled() {
        const host = make("cancelled")
        compare(find(host, "invitationOutcomeText").text, "This meeting was cancelled")
        verify(!find(host, "invitationActions").visible)
        verify(!find(host, "invitationAvailability").visible)
        verify(!find(host, "changeAnswer").visible)
        mouseClick(find(host, "removeFromCalendar"))
        compare(host.reading.calls, ["removeFromCalendar 0"])
        // It is not in the calendar any more.
        host.reading.get(0).invitation.setProperty(0, "canRemove", false)
        verify(!find(host, "removeFromCalendar").visible)
        verify(find(host, "invitationOutcomeText").visible)
    }

    // One's own meeting: nothing to answer and nothing answered.
    function test_invitation_without_answers() {
        const host = make("invitation")
        host.reading.get(0).invitation.setProperty(0, "canAnswer", false)
        verify(!find(host, "invitationActions").visible)
        verify(!find(host, "invitationOutcome").visible)
    }

    // --- Attachments ---------------------------------------------------------------------------------

    function test_attachments() {
        const host = make("attachments")
        const cards = all(host, "attachmentCard")
        compare(cards.length, 4)
        compare(cards[0].width, 280)
        // Two in a row are as high as the higher.
        compare(cards[2].height, cards[3].height)
        const button = index => find(cards[index], "attachmentAction")
        mouseClick(cards[0], 40, cards[0].height / 2)
        mouseClick(button(0))
        compare(host.reading.calls, ["openAttachment 0 0", "saveAttachment 0 0"])
        compare(button(0).Accessible.name, "Save notes-tuesday.pdf")
        host.reading.calls = []

        verify(find(cards[1], "attachmentProgress").visible)
        verify(!find(cards[0], "attachmentProgress").visible)
        const bar = find(cards[1], "attachmentProgress")
        compare(find(bar, "progressFill").width, Math.round(bar.width * 0.34))
        host.reading.get(0).attachments.setProperty(1, "progress", 7)
        compare(find(bar, "progressFill").width, bar.width)

        verify(Qt.colorEqual(find(cards[2], "attachmentNote").color, Theme.negative))
        compare(button(2).text, "Try again")
        mouseClick(button(2))
        mouseClick(cards[2], 40, cards[2].height / 2)
        compare(host.reading.calls, ["tryAttachmentAgain 0 2", "tryAttachmentAgain 0 2"])
        host.reading.calls = []

        // A program is never opened, whatever is pressed, and the keyboard goes to Save only.
        mouseClick(cards[3], 40, cards[3].height / 2)
        compare(host.reading.calls, [])
        compare(cards[3].focusPolicy, Qt.NoFocus)
        mouseClick(button(3))
        compare(host.reading.calls, ["saveAttachment 0 3"])
        mouseClick(find(host, "saveAll"))
        compare(host.reading.calls[1], "saveAllAttachments 0")
    }

    // A file in the cloud opens in the browser: there is nothing to save.
    function test_a_link_to_a_file() {
        const host = make("none")
        host.reading.show("Shared", [{ attachments: [host.reading.file("plan.docx", "Link to a file · opens outlook.example.com", "link", 0)] }])
        waitForRendering(host)
        const card = find(host, "attachmentCard")
        verify(!find(card, "attachmentAction").visible)
        // Where it leads is seen, and heard by who can't see it.
        compare(find(card, "attachmentNote").text, "Link to a file · opens outlook.example.com")
        verify(card.Accessible.name.includes("opens outlook.example.com"))
        card.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(host.reading, "calls", ["openAttachment 0 0"])
        keyClick(Qt.Key_Tab)
        verify(find(host, "bodyText").activeFocus || !card.activeFocus)
    }

    function test_save_all_needs_more_than_three() {
        const host = make("attachments")
        host.reading.get(0).attachments.remove(3)
        verify(!find(host, "saveAll").visible)
        host.reading.get(0).attachments.clear()
        verify(!find(host, "attachments").visible)
    }

    // --- The body ------------------------------------------------------------------------------------

    function test_loading() {
        const host = make("loading")
        verify(!shown(host, "bodyPlaceholder"))
        tryVerify(() => shown(host, "bodyPlaceholder"), 1000)
        const placeholder = find(host, "bodyPlaceholder")
        const bars = placeholder.children.filter(child => child.height === 12)
        compare(bars.map(bar => bar.width), [537, 496, 514, 350])
        host.reading.setProperty(0, "bodyText", "Here")
        host.reading.setProperty(0, "bodyState", "text")
        verify(!shown(host, "bodyPlaceholder"))
        compare(find(host, "bodyText").text, "Here")
        // Waiting again starts without the bars again.
        host.reading.setProperty(0, "bodyState", "loading")
        verify(!shown(host, "bodyPlaceholder"))
    }

    function test_offline() {
        const host = make("offline")
        verify(shown(host, "bodyOffline"))
        mouseClick(find(host, "bodyRetry"))
        compare(host.reading.calls, ["tryAgain 0"])
    }

    function test_error() {
        const host = make("error")
        compare(find(host, "bodyErrorReason").text, "Microsoft didn't answer as expected. Trying again usually helps.")
        verify(!find(host, "bodyDetails").visible)
        mouseClick(find(host, "bodyDetailsButton"))
        verify(find(host, "bodyDetails").visible)
        waitForRendering(host)
        verify(find(host, "bodyDetails").text.includes("HTTP 503"))
        mouseClick(find(host, "copyBoxButton"))
        mouseClick(find(host, "bodyRetry"))
        compare(host.reading.calls, ["copyErrorDetails 0", "tryAgain 0"])
        host.reading.setProperty(0, "errorDetails", "")
        verify(!find(host, "bodyDetailsButton").visible)
        verify(!find(host, "bodyDetails").visible)
    }

    function test_gone() {
        const host = make("gone")
        compare(find(host, "bodyGone").text, "This message was moved or deleted in another app.")
    }

    function test_html() {
        const host = make("html")
        const view = find(host, "htmlStandIn")
        const paper = find(host, "bodyPaper")
        compare(view.page, "page-1")
        compare(view.paper, true)
        verify(Qt.colorEqual(paper.color, "#ffffff"))
        compare(paper.height, 120 + 40)
        compare(view.width, paper.width - 48)
        host.width = 860
        compare(paper.width, 600)
        view.most = 5000
        view.pageHeight = 3000
        compare(paper.height, 3040)
        tryVerify(() => find(host, "readingScroller").contentHeight > 3040)
        host.reading.zoom = 1.5
        compare(view.zoom, 1.5)
        view.linkPointed("https://example.com/")
        view.linkActivated("https://example.com/")
        compare(host.reading.calls, ["pointAtLink https://example.com/", "openLink 0 https://example.com/"])
        // Without colours of its own it stands on the pane, as wide as it.
        host.reading.setProperty(0, "paper", false)
        compare(paper.width, 860 - 56)
        compare(view.width, paper.width)
        verify(Qt.colorEqual(paper.color, Theme.none))
    }

    // In the dark theme it is darkened with its paper, and one press shows the colours it was sent in.
    function test_a_message_with_its_own_colours_in_the_dark_theme() {
        const host = make("html")
        const view = find(host, "htmlStandIn")
        const paper = find(host, "bodyPaper")
        const button = find(host, "senderDarken")
        verify(!button.visible, "the light theme darkens nothing")
        compare(view.darkened, false)
        Session.dark = true
        verify(button.visible)
        compare(view.darkened, true)
        verify(Qt.colorEqual(paper.color, Theme.paperDark))
        compare(button.Accessible.name, "Show original colours")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(host.reading.calls, ["setDarkened 0 false"])
        compare(view.darkened, false)
        verify(Qt.colorEqual(paper.color, "#ffffff"))
        compare(button.Accessible.name, "Show in dark colours")
        mouseClick(button)
        compare(view.darkened, true)
        verify(!findChild(host, "senderDetails"), "the press was the button's alone")
        // One in the theme's colours has nothing to change.
        host.reading.setProperty(0, "paper", false)
        verify(!button.visible)
        compare(view.darkened, false)
        host.reading.setProperty(0, "paper", true)
        Session.contrastTheme = true
        verify(!button.visible)
        compare(view.darkened, false)
        Session.contrastTheme = false
        Session.dark = false
    }

    // The engine takes a moment to start: the bars show, and no empty paper.
    function test_a_page_that_is_not_drawn_yet() {
        const host = make("html")
        const reading = host.reading
        reading.setProperty(0, "bodyState", "loading")
        tryVerify(() => shown(host, "bodyPlaceholder"), 1000)
        engineState = "loading"
        reading.setProperty(0, "bodyState", "html")
        // It has waited already: the bars stay.
        verify(shown(host, "bodyPlaceholder"))
        verify(shown(host, "bodyCover"))
        const page = find(host, "htmlStandIn")
        page.bodyState = "shown"
        verify(!shown(host, "bodyPlaceholder"))
        verify(!shown(host, "bodyCover"))
        // The next page, with its pictures, takes the place of the one that is there.
        page.bodyState = "loading"
        verify(!shown(host, "bodyCover"))
        // One that comes at once shows no bars, and one that cannot be shown says so.
        reading.setProperty(0, "bodyState", "text")
        reading.setProperty(0, "bodyState", "html")
        verify(shown(host, "bodyCover"))
        verify(!shown(host, "bodyPlaceholder"))
        find(host, "htmlStandIn").bodyState = "failed"
        verify(!shown(host, "bodyCover"))
    }

    function test_a_page_that_cannot_be_shown_is_not_on_paper() {
        const host = make("html")
        const paper = find(host, "bodyPaper")
        verify(Qt.colorEqual(paper.color, "#ffffff"))
        find(host, "htmlStandIn").bodyState = "failed"
        verify(Qt.colorEqual(paper.color, Theme.none))
        compare(paper.width, host.width - 56)
    }

    // A page higher than the window scrolls in its view: the keys read all of it, in order, as one.
    function test_a_page_higher_than_the_window() {
        const host = make("html")
        const page = find(host, "htmlStandIn")
        const view = find(host, "readingScroller")
        page.pageHeight = 2500
        tryVerify(() => view.contentHeight > 1000)
        const top = page.mapToItem(view.contentItem, 0, 0).y
        host.pane.focusReading(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(view.contentY, top)
        compare(page.position, 0)
        for (let presses = 0; page.position < 1500 && presses < 20; ++presses) {
            keyClick(Qt.Key_Space)
            compare(view.contentY, top)
        }
        compare(page.position, 1500)
        keyClick(Qt.Key_Space)
        verify(view.contentY > top)
        // And back the same way.
        keyClick(Qt.Key_End)
        compare(view.contentY, view.contentHeight - view.height)
        for (let presses = 0; page.position > 0 && presses < 20; ++presses) {
            keyClick(Qt.Key_Space, Qt.ShiftModifier)
            verify(page.position === 1500 || view.contentY === top + 1000 - view.height)
        }
        compare(page.position, 0)
        keyClick(Qt.Key_End)
        compare(page.position, 1500)
        keyClick(Qt.Key_Home)
        compare(page.position, 0)
        compare(view.contentY, 0)
    }

    function test_plain_text() {
        const host = make("plain")
        const text = find(host, "bodyText")
        compare(text.text, host.reading.notes)
        verify(text.readOnly)
        compare(text.font.pixelSize, 15)
        host.width = 860
        compare(text.width, 600)
        host.reading.zoom = 2
        compare(text.font.pixelSize, 30)
        const last = BodyText.calls.length
        tryVerify(() => BodyText.calls.length > last || BodyText.calls[last - 1].lineHeight === 48)
        tryVerify(() => BodyText.calls[BodyText.calls.length - 1].lineHeight === 48)
        // It is selected with the mouse and copied with the keyboard.
        mouseDoubleClickSequence(text, 30, text.font.pixelSize / 2)
        verify(text.selectedText.length > 0)
        verify(text.activeFocus)
    }

    function test_quotes_and_links() {
        const host = make("links")
        const text = find(host, "bodyText")
        const url = "https://example.com/plan"
        const start = text.text.indexOf(url)
        tryVerify(() => BodyText.calls.length > 0 && BodyText.calls[BodyText.calls.length - 1].links.length === 4)
        const asked = BodyText.calls[BodyText.calls.length - 1]
        compare(asked.links.slice(0, 2), [start, url.length])
        compare(asked.quotes.length, 6)
        compare([asked.quotes[1], asked.quotes[2], asked.quotes[5]], [30, 1, 2])
        verify(Qt.colorEqual(asked.linkColour, Theme.link))
        compare(asked.quoteIndent, 12)
        // One bar for the first level, two for the second, each as high as its lines.
        const bars = all(host, "quoteBar")
        compare(bars.length, 3)
        verify(bars[0].height > bars[1].height)
        compare(bars[2].x, 12)

        const middle = text.positionToRectangle(start + 10)
        mouseMove(text, middle.x, middle.y + middle.height / 2)
        compare(host.reading.calls, ["pointAtLink " + url])
        mouseClick(text, middle.x, middle.y + middle.height / 2)
        compare(host.reading.calls[1], "openLink 0 " + url)
        mouseMove(text, 5, 5)
        compare(host.reading.calls[2], "pointAtLink ")
        // Beside the words is not on the link.
        const end = text.positionToRectangle(text.text.length)
        mouseClick(text, end.x + 100, end.y + end.height / 2)
        compare(host.reading.calls.length, 3)
    }

    function test_links_with_the_keyboard() {
        const host = make("links")
        find(host, "senderRow").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        const link = host.Window.activeFocusItem
        compare(link.objectName, "textLink")
        compare(link.Accessible.role, Accessible.Link)
        compare(link.Accessible.name, "https://example.com/plan")
        compare(host.reading.calls, ["pointAtLink https://example.com/plan"])
        keyClick(Qt.Key_Return)
        compare(host.reading.calls[1], "openLink 0 https://example.com/plan")
        keyClick(Qt.Key_Tab)
        compare(host.reading.calls.slice(-1), ["pointAtLink https://example.org/room"])
        // The message goes away while one is pointed at: the status bar is told.
        host.reading.fill("none")
        tryVerify(() => host.reading.calls.slice(-1)[0] === "pointAtLink ")
    }

    // --- Conversations -------------------------------------------------------------------------------

    function test_conversation() {
        const host = make("conversation")
        compare(find(host, "conversationCount").text, "3 messages")
        const messages = all(host, "readingMessage")
        compare(messages.length, 3)
        verify(find(messages[0], "senderRow").card)
        compare(find(messages[0], "senderAvatar").width, 28)
        verify(!findChild(messages[0], "foldedMessage"))
        const folded = find(messages[1], "foldedMessage")
        compare(folded.height, 50)
        compare(find(folded, "foldedSender").text, "Mara Lindqvist")
        compare(find(folded, "foldedTime").text, "08:47")
        compare(folded.Accessible.name, "Mara Lindqvist. One more thing: the changelog still says 2.3 in the header. 08:47.")
        mouseClick(folded)
        compare(host.reading.calls, ["setOpen 1 true"])
        verify(shown(messages[1], "senderRow"))
        verify(!shown(messages[2], "senderRow"))
        // Its own body, invitation and files belong to its own row.
        host.reading.setProperty(1, "bodyState", "offline")
        waitForRendering(host)
        mouseClick(find(messages[1], "bodyRetry"))
        compare(host.reading.calls[1], "tryAgain 1")
    }

    function test_conversation_with_the_keyboard() {
        const host = make("conversation")
        const messages = all(host, "readingMessage")
        find(messages[1], "foldedMessage").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Right)
        verify(find(messages[1], "senderRow").visualFocus)
        keyClick(Qt.Key_Left)
        compare(host.reading.calls, ["setOpen 1 true", "setOpen 1 false"])
        verify(find(messages[1], "foldedMessage").visualFocus)
        keyClick(Qt.Key_Return)
        tryVerify(() => shown(messages[1], "senderRow"))
        verify(find(messages[1], "senderRow").visualFocus)
    }

    function test_a_long_conversation_builds_only_what_is_open() {
        const host = make("none")
        const many = []
        for (let at = 0; at < 300; ++at)
            many.push({ open: at === 0, sender: "Sender " + at })
        const start = Date.now()
        host.reading.show("Re: Long", many)
        waitForRendering(host)
        const took = Date.now() - start
        console.info("300 messages in " + took + " ms")
        // How long that is depends on the machine; what keeps it short is that a folded message is
        // only its line, and only near the screen: here at most three screens of them, and the last.
        const built = all(host, "foldedMessage").length
        verify(built > 5 && built < 45, built + " lines")
        compare(all(host, "readingMessage").length, 300)
        compare(all(host, "senderRow").length, 1)
        compare(all(host, "bodyText").length, 1)
        // Each has its place already.
        const scroller = find(host, "readingScroller")
        verify(scroller.contentHeight > 299 * 50)

        // Wherever it is scrolled to, what is seen is there.
        function visibleLines() {
            for (const message of all(host, "readingMessage").slice(1)) {
                const top = message.mapToItem(scroller, 0, 0).y
                if (top + message.height > 0 && top < scroller.height)
                    verify(findChild(message, "foldedMessage"), "row " + message.index)
            }
        }
        for (const place of [0.31, 0.77, 0.5, 1]) {
            scroller.contentY = place * scroller.end
            visibleLines()
        }
        // Tab goes on from line to line, however many were never built.
        const messages = all(host, "readingMessage")
        scroller.contentY = 0
        find(messages[1], "foldedMessage").forceActiveFocus(Qt.TabFocusReason)
        for (let row = 2; row < 60; ++row) {
            keyClick(Qt.Key_Tab)
            verify(findChild(messages[row], "foldedMessage")?.activeFocus, "row " + row)
        }
        // A row the core asks for comes on screen.
        host.reading.revealRequested(200)
        verify(findChild(messages[200], "foldedMessage"))
        // Shift+Tab from behind the pane finds the last one.
        find(messages[299], "foldedMessage")
    }

    // From ten messages on a line stands for the ones in the middle.
    function test_folded_messages_come_in_the_place_of_their_line() {
        const host = make("none")
        const words = "Show 2 more messages, 24 November to 13 December"
        host.reading.answersMore = false
        host.reading.show("Re: Long", [{}, { moreText: words, open: false }, { open: false, sender: "First" }])
        host.reading.countText = "34 messages · 2 unread · Jonas, Mara, Priya and 5 more"
        waitForRendering(host)
        const messages = all(host, "readingMessage")
        const line = find(messages[1], "moreMessages")
        compare(line.text, words)
        verify(!findChild(messages[1], "foldedMessage"))
        verify(!find(messages[1], "messageCard").visible)
        compare(messages[1].height, line.height)
        verify(!find(host, "conversationMissing").visible)
        host.reading.missingText = "12 of them aren't on this computer yet. They load when you're back online."
        verify(find(host, "conversationMissing").visible)

        mouseClick(line)
        compare(host.reading.calls, ["showMore 1"])
        line.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        compare(host.reading.calls, ["showMore 1", "showMore 1"])
        // The core answers later, with other rows in the place of the line: the keyboard goes on there.
        host.reading.remove(1)
        host.reading.insert(1, host.reading.message({ open: false, sender: "Older" }))
        host.reading.insert(1, host.reading.message({ open: false, sender: "Newer" }))
        const newer = () => all(host, "readingMessage").find((message) => message.sender === "Newer")
        tryVerify(() => findChild(newer(), "foldedMessage")?.activeFocus ?? false)
    }

    // All shown: the lines stand under the date headings, and the arrows go through them.
    function test_a_long_conversation_that_is_all_shown() {
        const host = make("none")
        const line = (sender, heading) => ({ open: false, sender: sender, heading: heading })
        host.reading.show("Re: Long", [{}, line("Mon", ""), line("Older", "Earlier this month"), line("Old", ""),
                                       { sender: "Oldest", heading: "November" }])
        waitForRendering(host)
        const messages = all(host, "readingMessage")
        const heading = (at) => find(messages[at], "messageHeading")
        verify(!heading(1).visible)
        verify(heading(2).visible)
        compare(heading(2).text, "Earlier this month")
        compare(heading(2).Accessible.role, Accessible.Heading)
        compare(messages[2].height - messages[1].height, heading(2).height + messages[2].gap)
        const folded = (at) => findChild(messages[at], "foldedMessage")
        verify(heading(2).mapToItem(host, 0, heading(2).height).y < folded(2).mapToItem(host, 0, 0).y)
        compare(find(messages[4], "messageCard").y, heading(4).height + messages[4].gap)

        folded(1).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        verify(folded(2).activeFocus)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        verify(find(messages[4], "senderRow").activeFocus)
        // In an open message they scroll.
        keyClick(Qt.Key_Up)
        verify(find(messages[4], "senderRow").activeFocus)
        folded(3).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Up)
        verify(folded(2).activeFocus)
        keyClick(Qt.Key_Right)
        compare(host.reading.calls, ["setOpen 2 true"])
        verify(find(messages[2], "senderRow").activeFocus)
        keyClick(Qt.Key_Left)
        verify(folded(2).activeFocus)
    }

    function test_a_long_conversation_is_turned_round() {
        const host = make("none")
        host.reading.show("Re: Long", [{}, { open: false }])
        const order = find(host, "conversationOrder")
        verify(!order.visible)
        host.reading.orderText = "Oldest first"
        verify(order.visible)
        compare(order.text, "Oldest first")
        order.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(host.reading.calls, ["turnRound"])
        host.reading.orderText = "Newest first"
        compare(order.text, "Newest first")
        verify(order.activeFocus)
    }

    // --- The views of HTML messages: only near the screen (ARCHITECTURE §9.5) ---

    function pages(count, change) {
        const host = make("none")
        closed = []
        const many = []
        for (let at = 0; at < count; ++at)
            many.push(Object.assign({ sender: "Sender " + at, bodyState: "html", bodyText: "", page: "page-" + at },
                                    change?.(at)))
        host.reading.show("Re: Many", many)
        waitForRendering(host)
        return host
    }

    function live(host) {
        return all(host, "readingMessage").filter((message) => findChild(message, "htmlStandIn"))
            .map((message) => message.index)
    }

    // Every message on screen has its view.
    function verifySeen(host) {
        const scroller = find(host, "readingScroller")
        const views = live(host)
        for (const message of all(host, "readingMessage")) {
            const top = message.mapToItem(scroller, 0, 0).y
            if (top + message.height > 0 && top < scroller.height)
                verify(views.includes(message.index), "row " + message.index + " of " + views)
        }
    }

    function test_only_the_pages_near_the_screen_have_a_view() {
        const host = pages(100)
        const scroller = find(host, "readingScroller")
        tryVerify(() => live(host).length > 4)
        for (const place of [0, 0.02, 0.05, 0.4, 0.41, 0.9, 1, 0.5, 0]) {
            scroller.contentY = place * scroller.end
            waitForRendering(host)
            verifySeen(host)
            verify(live(host).length <= 9, live(host).length + " views at " + place)
        }
        // With the wheel too, both ways.
        for (const turn of [-120, 120]) {
            for (let at = 0; at < 60; ++at) {
                mouseWheel(scroller, 200, 200, 0, turn)
                wait(1)
                verifySeen(host)
            }
        }
        // What is gone was closed first, so its room is free for the next.
        verify(closed.includes("page-40"))
    }

    function test_a_page_without_its_view_keeps_its_place() {
        pageHeights = { "page-0": 700, "page-1": 500, "page-2": 90 }
        const host = pages(40)
        const scroller = find(host, "readingScroller")
        const messages = all(host, "readingMessage")
        waitForRendering(host)
        const before = messages.slice(0, 3).map((message) => message.height)
        const first = find(messages[0], "htmlStandIn")
        first.place = Qt.point(0, 33)
        scroller.contentY = 4000
        waitForRendering(host)
        verify(!live(host).includes(0) && !live(host).includes(1))
        compare(messages.slice(0, 3).map((message) => message.height), before)
        scroller.contentY = 0
        waitForRendering(host)
        compare(messages.slice(0, 3).map((message) => message.height), before)
        const again = find(messages[0], "htmlStandIn")
        compare(again.place, Qt.point(0, 33))
        compare(again.page, "page-0")
        compare(again.zoom, host.reading.zoom)

        // One that is not drawn yet is as high as it was, with bars where it will be.
        scroller.contentY = 4000
        waitForRendering(host)
        engineState = "loading"
        pageHeights = { "page-0": 0, "page-1": 0, "page-2": 0 }
        scroller.contentY = 0
        waitForRendering(host)
        compare(messages.slice(0, 3).map((message) => message.height), before)
        verify(find(messages[0], "bodyCover").visible)
    }

    // A page above what is read that turns out higher than its place moves nothing on screen.
    function test_a_page_drawn_above_what_is_read_does_not_move_it() {
        engineState = "loading"
        const none = {}
        for (let at = 0; at < 40; ++at)
            none["page-" + at] = 0
        pageHeights = none
        const host = pages(40)
        const scroller = find(host, "readingScroller")
        const messages = all(host, "readingMessage")
        scroller.contentY = messages[20].y + 60
        waitForRendering(host)
        // The one across the edge is not drawn: the next is what is held.
        const at = messages[21].mapToItem(scroller, 0, 0).y
        const higher = Object.assign({}, none)
        for (const row of [17, 18, 19, 20])
            higher["page-" + row] = 900
        const end = scroller.end
        // As the engine does it: how high it is comes first, then it is drawn.
        pageHeights = higher
        tryVerify(() => scroller.end > end + 3000)
        engineState = "shown"
        waitForRendering(host)
        fuzzyCompare(messages[21].mapToItem(scroller, 0, 0).y, at, 1)
    }

    // End stays at the end while the pages there are drawn, and lets go when it is scrolled away.
    function test_the_end_stays_the_end() {
        const host = pages(40)
        const scroller = find(host, "readingScroller")
        host.pane.focusReading(Qt.TabFocusReason)
        keyClick(Qt.Key_End)
        waitForRendering(host)
        const higher = {}
        for (let at = 30; at < 40; ++at)
            higher["page-" + at] = 600
        const end = scroller.end
        pageHeights = higher
        tryVerify(() => scroller.end > end + 1500)
        waitForRendering(host)
        fuzzyCompare(scroller.contentY, scroller.end, 1)
        keyClick(Qt.Key_PageUp)
        const at = scroller.contentY
        pageHeights = Object.assign({}, higher, { "page-39": 900 })
        waitForRendering(host)
        fuzzyCompare(scroller.contentY, at, 1)
        verify(scroller.contentY < scroller.end - 100)
    }

    function test_a_page_in_use_keeps_its_view() {
        const host = pages(60)
        const scroller = find(host, "readingScroller")
        const messages = all(host, "readingMessage")
        const page = find(messages[1], "htmlStandIn")
        page.inUse = true
        scroller.contentY = scroller.end
        waitForRendering(host)
        verify(live(host).includes(1))
        verify(!live(host).includes(0))
        page.inUse = false
        scroller.contentY = 0.9 * scroller.end
        waitForRendering(host)
        verify(!live(host).includes(1))
    }

    function test_what_is_on_screen_gets_the_room_for_pictures_first() {
        const host = pages(40, (at) => at === 12 ? { page: "starved" } : {})
        const scroller = find(host, "readingScroller")
        const messages = all(host, "readingMessage")
        scroller.contentY = messages[12].y
        waitForRendering(host)
        const view = find(messages[12], "htmlStandIn")
        // Those that are not on screen make way, and it is asked for once.
        tryCompare(view, "fed", 1)
        verifySeen(host)
        verify(live(host).length <= 5, live(host).length + " views")
        view.starved = false
        tryVerify(() => live(host).length > 5)
        compare(view.fed, 1)
    }

    function test_a_message_without_room_for_its_pictures_says_so() {
        const host = pages(3, (at) => at === 2 ? { page: "starved", picturesMissing: "askable" } : {})
        tryVerify(() => live(host).length === 3)
        const messages = all(host, "readingMessage")
        const bars = messages.map((message) => find(message, "picturesBar"))
        compare(bars.map((bar) => bar.visible).join(), "false,false,true")
        compare(find(bars[2], "picturesText").text, "Some pictures are not shown because there are too many.")
        compare(find(bars[2], "picturesOnce").text, "Show them")
        verify(!find(bars[2], "picturesAlways").visible)

        // Asked for, it gets the room of the others, which come back when it is drawn.
        const view = find(messages[2], "htmlStandIn")
        const fed = view.fed
        engineState = "loading"
        closed = []
        find(bars[2], "picturesOnce").clicked()
        compare(view.asked, 1)
        compare(view.fed, fed + 1)
        tryVerify(() => live(host).join() === "2")
        wait(50)
        compare(live(host).join(), "2")
        compare(closed.sort().join(), "page-0,page-1")
        view.starved = false
        host.reading.setProperty(2, "picturesMissing", "")
        engineState = "shown"
        tryVerify(() => live(host).length === 3)
        verify(!bars[2].visible)
        compare(view.asked, 1)
    }

    function test_a_folded_page_has_no_view() {
        const host = pages(3)
        tryVerify(() => live(host).length === 3)
        host.reading.setProperty(1, "open", false)
        tryVerify(() => live(host).join() === "0,2")
        host.reading.setProperty(1, "open", true)
        tryVerify(() => live(host).length === 3)
    }

    // A message that comes above what is being read does not move it.
    function test_new_mail_keeps_the_place() {
        const host = make("none")
        const many = []
        for (let at = 0; at < 40; ++at)
            many.push({ open: at === 0, sender: "Sender " + at })
        host.reading.show("Re: Long", many)
        waitForRendering(host)
        const scroller = find(host, "readingScroller")
        scroller.contentY = 900
        waitForRendering(host)
        const message = all(host, "readingMessage")[20]
        const at = message.mapToItem(scroller, 0, 0).y
        host.reading.insert(0, host.reading.message({ sender: "New", open: false }))
        tryVerify(() => scroller.contentY > 900)
        fuzzyCompare(message.mapToItem(scroller, 0, 0).y, at, 1)
        host.reading.remove(0, 1)
        tryVerify(() => scroller.contentY < 901)
        fuzzyCompare(message.mapToItem(scroller, 0, 0).y, at, 1)
        // At the top the new one shows.
        scroller.contentY = 0
        host.reading.insert(0, host.reading.message({ sender: "New", open: false }))
        waitForRendering(host)
        compare(scroller.contentY, 0)
    }

    // --- Focus, keys and scrolling -------------------------------------------------------------------

    function test_tab_order() {
        const host = make("invitation")
        host.commands.available = ["reply"]
        compare(walk(host, 20), ["reply", "senderRow", "acceptButton", "maybeButton", "declineButton", "proposeButton",
                                 "picturesOnce", "picturesAlways", "attachmentCard", "attachmentAction"])
    }

    function test_every_stop_says_what_it_is_data() {
        return ["error", "html", "attachments", "conversation", "invitation", "answered", "cancelled", "links"]
            .map(kind => ({ tag: kind }))
    }

    function test_every_stop_says_what_it_is(data) {
        const host = make(data.tag)
        host.commands.available = laterCommands
        host.before.forceActiveFocus(Qt.TabFocusReason)
        let stops = 0
        for (; stops < 40; ++stops) {
            keyClick(Qt.Key_Tab)
            const item = host.Window.activeFocusItem
            if (item === host.before)
                break
            verify(item.Accessible.name.length > 0, item.objectName + " has a name")
            verify(item.Accessible.role !== Accessible.NoRole, item.objectName + " has a role")
            verify(item.Accessible.focusable, item.objectName + " is focusable")
        }
        verify(stops > 1 && stops < 40)
    }

    function test_reduced_motion() {
        Session.reduceMotion = true
        const host = make("plain")
        host.reading.setProperty(0, "bodyText", "A line\n".repeat(200))
        const view = find(host, "readingScroller")
        tryVerify(() => view.contentHeight > 2000)
        host.pane.focusReading(Qt.TabFocusReason)
        keyClick(Qt.Key_PageDown)
        // At once, without a frame between.
        compare(view.contentY, view.height - 48)
    }

    // While a screen reader runs the keyboard is on the text it reads, and everything else is as before.
    function test_a_screen_reader_reads_on_from_the_pane() {
        const host = make("invitation")
        const scroller = find(host, "readingScroller")
        host.reading.aloudText = "Priya\nHello\nBye"
        host.pane.focusReading(Qt.TabFocusReason)
        verify(scroller.activeFocus)
        tryVerify(() => !findChild(host, "readingAloud"))
        compare(host.reading.calls.filter((call) => call === "beginAloud").length, 0)

        // It starts while the message is read.
        host.reading.readAloud = true
        const text = find(host, "readingAloud")
        verify(text.activeFocus)
        verify(find(host, "readingFocus").visible)
        compare(text.text, "Priya\nHello\nBye")
        compare(text.cursorPosition, 0)
        compare(text.Accessible.role, Accessible.StaticText)
        compare(text.height, 1)
        // Nobody sees it.
        for (const color of [text.color, text.selectionColor, text.selectedTextColor])
            compare(color.a, 0)

        // The keys of the pane.
        host.reading.setProperty(0, "bodyText", "A line\n".repeat(200))
        tryVerify(() => scroller.contentHeight > 2000)
        keyClick(Qt.Key_PageDown)
        tryCompare(scroller, "contentY", scroller.height - 48)
        compare(text.cursorPosition, 0)
        compare(text.y + text.parent.y, scroller.contentY)
        keyClick(Qt.Key_Home)
        tryCompare(scroller, "contentY", 0)
        keyClick(Qt.Key_Tab)
        verify(find(host, "senderRow").activeFocus)
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        verify(!text.activeFocus)
        host.pane.focusReading(Qt.TabFocusReason)
        verify(text.activeFocus)
        const leaving = spy(host.pane, "leaveRequested")
        keyClick(Qt.Key_Escape)
        compare(leaving.count, 1)

        // It goes: the keyboard stays on the message.
        host.reading.readAloud = false
        verify(scroller.activeFocus)
        tryVerify(() => !findChild(host, "readingAloud"))
    }

    function test_what_is_read_aloud_comes_on_screen() {
        const host = make("plain")
        host.reading.setProperty(0, "bodyText", "A line\n".repeat(200))
        host.reading.aloudText = "0123456789"
        host.reading.readAloud = true
        const scroller = find(host, "readingScroller")
        tryVerify(() => scroller.contentHeight > 2000)
        const text = find(host, "readingAloud")
        // Only what is being read.
        host.reading.aloudPlace = Qt.point(0, 0.5)
        text.cursorPosition = 5
        compare(host.reading.calls.slice(-1)[0], "readAt 5")
        compare(scroller.contentY, 0)
        host.pane.focusReading(Qt.OtherFocusReason)
        text.cursorPosition = 6
        const middle = scroller.contentHeight / 2
        tryVerify(() => Math.abs(scroller.contentY - middle) < 200)
        // On screen already.
        const there = scroller.contentY
        host.reading.aloudPlace = Qt.point(0, 0.51)
        text.cursorPosition = 7
        compare(scroller.contentY, there)
        // No such row, and none at all.
        for (const row of [7, -1]) {
            host.reading.aloudPlace = Qt.point(row, 0)
            text.cursorPosition = row === 7 ? 8 : 9
            compare(scroller.contentY, there)
        }
    }

    // A page that is higher than the window scrolls in its own view.
    function test_a_high_page_is_followed_in_its_view() {
        pageHeights = { "page-1": 5000 }
        const host = make("html")
        const scroller = find(host, "readingScroller")
        host.reading.aloudText = "0123456789"
        host.reading.readAloud = true
        host.pane.focusReading(Qt.OtherFocusReason)
        const page = find(host, "readingMessage").pageView
        tryVerify(() => page && page.scrolls)
        host.reading.aloudPlace = Qt.point(0, 0.5)
        find(host, "readingAloud").cursorPosition = 5
        verify(page.position > 1500 && page.position < 2600, page.position)
        const top = page.mapToItem(scroller.contentItem, 0, 0).y
        verify(top < scroller.contentY + scroller.height && top + 1000 > scroller.contentY)
        host.reading.aloudPlace = Qt.point(0, 1)
        find(host, "readingAloud").cursorPosition = 9
        compare(page.position, 4000)
    }

    // A jump that comes before the page has its height is made when it has.
    function test_a_page_is_followed_once_it_is_laid_out() {
        pageHeights = { "page-1": 5000 }
        engineState = "loading"
        engineLaidOut = false
        const host = make("html")
        host.reading.aloudText = "0123456789"
        host.reading.readAloud = true
        host.pane.focusReading(Qt.OtherFocusReason)
        const page = find(host, "readingMessage").pageView
        tryVerify(() => page && page.scrolls)
        host.reading.aloudPlace = Qt.point(0, 1)
        find(host, "readingAloud").cursorPosition = 9
        page.position = 0
        engineState = "shown"
        wait(0)
        compare(page.position, 0)
        engineLaidOut = true
        tryCompare(page, "position", 4000)
        // Once: what is laid out again later stays where the reader has it.
        page.position = 10
        engineLaidOut = false
        engineLaidOut = true
        wait(0)
        compare(page.position, 10)
    }

    function test_the_text_for_a_screen_reader_changes() {
        const host = make("plain")
        host.reading.aloudText = "Priya\nHello\nBye"
        host.reading.readAloud = true
        const text = find(host, "readingAloud")
        text.cursorPosition = 12
        host.reading.aloudChanged(6, 5, "Good morning")
        compare(text.text, "Priya\nGood morning\nBye")
        compare(text.cursorPosition, 19)
        host.reading.aloudChanged(0, 0, "New\n")
        compare(text.text, "New\nPriya\nGood morning\nBye")
        // Another one: the reader gets another object, with the keyboard only if it had that.
        host.reading.aloudText = "Mara"
        host.reading.aloudAnew()
        compare(find(host, "readingAloud").text, "Mara")
        verify(!find(host, "readingAloud").activeFocus)
        host.pane.focusReading(Qt.OtherFocusReason)
        const before = find(host, "readingAloud")
        host.reading.aloudAnew()
        verify(find(host, "readingAloud") !== before)
        verify(find(host, "readingAloud").activeFocus)
        // Nothing is shown any more.
        host.reading.fill("none")
        tryCompare(host.pane, "hasMessage", false)
        tryVerify(() => !findChild(host, "readingAloud"))
    }

    function test_enter_from_the_list_then_tab() {
        const host = make("invitation")
        host.commands.available = ["reply"]
        host.pane.focusReading(Qt.TabFocusReason)
        verify(find(host, "readingScroller").activeFocus)
        verify(find(host, "readingFocus").visible)
        keyClick(Qt.Key_Tab)
        verify(find(host, "senderRow").activeFocus)
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        verify(find(host, "reply").activeFocus)
        // The text that was clicked is no stop either: Tab goes on after it.
        const scroller = find(host, "readingScroller")
        scroller.contentY = scroller.contentHeight - scroller.height
        waitForRendering(host)
        mouseClick(find(host, "bodyText"), 10, 10)
        verify(find(host, "bodyText").activeFocus)
        keyClick(Qt.Key_Backtab, Qt.ShiftModifier)
        verify(find(host, "attachmentAction").activeFocus)
        mouseClick(find(host, "bodyText"), 10, 10)
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        verify(find(host, "attachmentAction").activeFocus)
        host.pane.focusReading(Qt.MouseFocusReason)
        verify(!find(host, "readingFocus").visible)
    }

    function test_scrolling() {
        const host = make("plain")
        host.reading.setProperty(0, "bodyText", "A line\n".repeat(200))
        const view = find(host, "readingScroller")
        tryVerify(() => view.contentHeight > 2000)
        host.pane.focusReading(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        compare(view.contentY, 48)
        keyClick(Qt.Key_Up)
        compare(view.contentY, 0)
        keyClick(Qt.Key_Space)
        compare(view.contentY, view.height - 48)
        keyClick(Qt.Key_Space, Qt.ShiftModifier)
        compare(view.contentY, 0)
        keyClick(Qt.Key_PageDown)
        verify(view.contentY > 0)
        keyClick(Qt.Key_End)
        compare(view.contentY, view.contentHeight - view.height)
        verify(!host.pane.pageBy(1))
        verify(host.pane.pageBy(-1))
        keyClick(Qt.Key_Home)
        compare(view.contentY, 0)
        // Keys with Ctrl or Alt are the window's.
        keyClick(Qt.Key_End, Qt.ControlModifier)
        compare(view.contentY, 0)
        // Another message starts at its top, and a shorter one leaves nothing scrolled away.
        keyClick(Qt.Key_End)
        host.reading.fill("plain")
        compare(view.contentY, 0)
    }

    function test_what_has_the_focus_is_on_screen() {
        const host = make("conversation", { height: 260 })
        const view = find(host, "readingScroller")
        const last = all(host, "foldedMessage")[1]
        last.forceActiveFocus(Qt.TabFocusReason)
        const y = last.mapToItem(view, 0, 0).y
        verify(y >= 0 && y + last.height <= view.height)
        host.reading.revealRequested(-1)
        compare(view.contentY, 0)
        host.reading.revealRequested(2)
        verify(view.contentY > 0)
        host.reading.revealRequested(99)
    }

    function test_escape_leaves() {
        const host = make("plain")
        const left = spy(host.pane, "leaveRequested")
        find(host, "senderRow").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Escape)
        compare(left.count, 1)
    }

    function test_the_slots_of_later_milestones() {
        const host = make("plain")
        const slot = find(host, "replySlot")
        verify(!slot.visible)
        const sender = find(host, "readingMessage").y
        host.pane.replySlot = replyComponent
        host.pane.menuSlot = menuComponent
        verify(find(host, "menuStandIn"))
        tryCompare(slot, "height", 150)
        compare(find(host, "replyStandIn").width, 640 - 56)
        tryCompare(find(host, "readingMessage"), "y", sender + 150 + 14)
        // While it has the keyboard, the pane's keys are its own.
        const left = spy(host.pane, "leaveRequested")
        find(host, "replyField").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Escape)
        compare(left.count, 0)
        host.pane.replySlot = null
        tryCompare(find(host, "readingMessage"), "y", sender)
        compare(host.pane.toolbar.buttonOf("move"), find(host, "move"))
        compare(host.pane.toolbar.buttonOf("nothing"), null)
        host.width = 420
        compare(host.pane.toolbar.buttonOf("reply"), find(host, "replyIcon"))
    }

    // Nothing in the pane moves or fades by itself, so reduced motion has nothing to change but the
    // controls' own fades.
    function test_large_text_and_long_words_stay_inside_data() {
        const rows = []
        for (const kind of ["error", "html", "attachments", "conversation", "invitation", "answered", "cancelled", "mismatch"])
            rows.push({ tag: kind, kind: kind })
        return rows
    }

    function test_large_text_and_long_words_stay_inside(data) {
        Session.textScale = 1.5
        const host = make(data.kind, { width: 420 })
        mouseClick(find(host, "senderRow"))
        const content = find(host, "readingSubject").parent
        function check(item) {
            if (!item.visible || item.objectName === "stateOverlay" || item.objectName === "focusRing" || item.clip)
                return
            const x = item.mapToItem(content, 0, 0).x
            // Text buttons and overlays reach out by their padding.
            verify(x >= -Theme.space12 && x + item.width <= content.width + Theme.space12,
                   (item.objectName || item) + " " + x + " " + item.width)
            for (const child of item.children)
                check(child)
        }
        check(content)
    }
}
