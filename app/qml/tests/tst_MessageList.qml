import QtQuick
import QtTest
import MyMail
import "mock" as Core

TestCase {
    id: testCase

    name: "MessageList"
    width: 800
    height: 800
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Item {
            property alias messages: messages
            property alias mainView: mainView
            property alias commands: commands
            property alias signIn: signIn
            property alias actions: actions
            property alias pane: pane

            width: 384
            height: 700

            Core.Messages { id: messages }
            Core.MainView { id: mainView }
            Core.Commands { id: commands }
            Core.SignIn { id: signIn }
            Core.Actions { id: actions }
            MessageList {
                id: pane

                anchors.fill: parent
                messages: messages
                mainView: mainView
                commands: commands
                signIn: signIn
                actions: actions
            }
        }
    }
    Component { id: spyComponent; SignalSpy {} }

    function cleanup() {
        Session.reset()
    }

    function make(properties) {
        const host = createTemporaryObject(hostComponent, testCase, properties ?? {})
        // The pointer stays where the test before left it, and a row under it hides its marks for
        // the quick actions: it goes beside the list, and the frame after knows.
        mouseMove(testCase, testCase.width - 1, testCase.height - 1)
        waitForRendering(host)
        const view = list(host).contentItem
        tryVerify(() => !view.contentItem.children.some(row => row.pointed === true), 5000, "no row is under the pointer")
        return host
    }

    // A list of `total` messages, of which only the rows near the ones shown are read.
    function makeBig(total) {
        const host = make()
        host.messages.grow(total)
        const view = list(host).contentItem
        tryVerify(() => view.firstRow === 0 && host.messages.get(0).loaded)
        waitForRendering(host)
        return host
    }

    function spy(target, name) {
        return createTemporaryObject(spyComponent, testCase, { target: target, signalName: name })
    }

    function list(host) {
        return findChild(host, "messageList")
    }

    function row(host, index) {
        const view = list(host).contentItem
        view.forceLayout()
        return view.itemAtIndex(index)
    }

    function part(item, name) {
        const found = findChild(item, name)
        verify(found, name)
        return found
    }

    function focusList(host) {
        list(host).forceActiveFocus(Qt.TabFocusReason)
        verify(list(host).visualFocus)
    }

    // Whether the message of `index` is on screen whole, below the heading that sticks.
    function whole(host, index) {
        const view = list(host).contentItem
        const item = row(host, index)
        if (!item)
            return false
        const top = item.y + item.headingHeight - view.contentY
        const covered = findChild(host, "stickyHeading").visible ? Theme.groupHeaderHeight : 0
        return top >= covered - 0.5 && item.y + item.height - view.contentY <= view.height + 0.5
    }

    // --- Rows ----------------------------------------------------------------------------------------------

    function looks() {
        return [{ tag: "comfortable, light", dark: false, compact: false }, { tag: "comfortable, dark", dark: true, compact: false },
                { tag: "compact, light", dark: false, compact: true }, { tag: "compact, dark", dark: true, compact: true }]
    }

    function test_row_anatomy_data() {
        return looks()
    }

    function test_row_anatomy(data) {
        Session.dark = data.dark
        Session.compactDensity = data.compact
        const host = make()
        const maya = row(host, 0)
        const body = part(maya, "rowBody")
        compare(body.height, data.compact ? 50 : 78)
        compare(maya.height, body.height + Theme.groupHeaderHeight)
        compare(body.x, Theme.space6)
        // Unread: the dot, 600 and the accent; read: none, 400 and muted.
        verify(part(maya, "unreadDot").visible)
        verify(Qt.colorEqual(part(maya, "unreadDot").color, Theme.accent))
        compare(part(maya, "rowSender").font.weight, Theme.weightSemiBold)
        compare(part(maya, "rowSubject").font.weight, Theme.weightSemiBold)
        verify(Qt.colorEqual(part(maya, "rowAvatar").textColor, Theme.accent))
        const priya = row(host, 2)
        verify(!part(priya, "unreadDot").visible)
        compare(part(priya, "rowSender").x, 0)
        compare(part(priya, "rowSender").font.weight, Theme.weightRegular)
        verify(Qt.colorEqual(part(priya, "rowAvatar").textColor, Theme.muted))
        verify(Qt.colorEqual(part(priya, "rowPreview").color, Theme.muted))
        // Compact has neither the avatar nor the preview.
        compare(part(maya, "rowAvatar").visible, !data.compact)
        compare(part(maya, "rowPreview").visible, !data.compact)
        // The marks, on the messages that have them.
        verify(part(maya, "conversationCount").visible)
        verify(!part(priya, "conversationCount").visible)
        verify(part(priya, "invitationMark").visible)
        const tom = row(host, 1)
        verify(part(tom, "attachmentMark").visible && part(tom, "flagMark").visible)
        verify(part(tom, "attachmentMark").x < part(tom, "flagMark").x)
        verify(Qt.colorEqual(part(tom, "flagMark").color, Theme.warning))
        verify(part(row(host, 3), "importanceMark").visible)
        verify(Qt.colorEqual(part(row(host, 3), "importanceMark").color, Theme.negative))
        const draft = row(host, 5)
        verify(part(draft, "rowDraft").visible)
        verify(part(draft, "rowSubject").x > part(draft, "rowDraft").width)
        // Selected: the fill, and everything on it readable.
        host.messages.selectRow(0)
        verify(part(maya, "rowSelection").visible)
        verify(Qt.colorEqual(part(maya, "rowPreview").color, Theme.accentOn))
        verify(Qt.colorEqual(part(maya, "rowTime").color, Theme.accentOn))
        verify(Qt.colorEqual(part(maya, "selectionShape").color, Theme.accentFill))
        maya.windowActive = false
        verify(Qt.colorEqual(part(maya, "rowPreview").color, Theme.textSoft))
        verify(Qt.colorEqual(part(maya, "selectionShape").color, Theme.selectionInactive))
    }

    function test_nothing_in_a_row_overlaps_data() {
        const rows = []
        const texts = [["long", "A sender whose name is far too long for any list", "A subject that goes on and on and on, past every edge"],
                       ["right-to-left", "مرسل باسم طويل جدا لا تتسع له القائمة مهما كانت", "موضوع طويل جدا لا ينتهي عند أي حافة من حواف القائمة"],
                       ["markup", "<b>Bold</b> <img src='x'> and more and more text", "<a href='x'>link</a> &amp; a subject that is long enough"],
                       ["short", "Al", "Hi"]]
        for (const [tag, sender, subject] of texts) {
            for (const width of [320, 384, 560]) {
                for (const scale of [1, 1.5])
                    rows.push({ tag: tag + " " + width + " ×" + scale, sender: sender, subject: subject, width: width, scale: scale })
            }
        }
        return rows
    }

    function test_nothing_in_a_row_overlaps(data) {
        Session.textScale = data.scale
        const host = make({ width: data.width })
        host.messages.clear()
        host.messages.append(host.messages.message({ section: "Today", sectionStart: true, sender: data.sender,
            subject: data.subject, preview: data.subject, time: "12 Dec 2025", unread: true, conversationCount: 128,
            importance: true, invitation: true, attachments: true, flagged: true, draft: true }))
        waitForRendering(host)
        const item = row(host, 0)
        const lines = part(item, "rowLines")
        const edges = name => { const p = part(item, name); return [p.x, p.x + p.width] }
        const order = [edges("unreadDot"), edges("rowSender"), edges("conversationCount"), edges("rowTime")]
        const second = [edges("rowDraft"), edges("rowSubject"), edges("rowMarks")]
        for (const line of [order, second]) {
            for (let at = 1; at < line.length; ++at)
                verify(line[at][0] >= line[at - 1][1] - 0.5, at + ": " + line)
            verify(line[line.length - 1][1] <= lines.width + 0.5)
        }
        compare(part(item, "rowSender").text, data.sender)
        compare(part(item, "rowSender").effectiveHorizontalAlignment, Text.AlignLeft)
        const body = part(item, "rowBody")
        const preview = part(item, "rowPreview")
        verify(lines.y + preview.y + preview.height <= body.height)
    }

    function test_previews_off() {
        const host = make()
        host.mainView.previews = false
        waitForRendering(host)
        compare(part(row(host, 1), "rowBody").height, Theme.messageRowShortHeight)
        verify(!part(row(host, 1), "rowPreview").visible)
    }

    function test_hover() {
        const host = make()
        const tom = row(host, 1)
        mouseMove(tom, 200, 40)
        tryVerify(() => part(tom, "rowOverlay").visible)
        verify(Qt.colorEqual(part(tom, "rowOverlay").color, Theme.hover))
        host.messages.selectRow(1)
        verify(!part(tom, "rowOverlay").visible, "a selected row keeps its fill")
    }

    // --- Selecting -------------------------------------------------------------------------------------------

    function test_click_selects() {
        const host = make()
        mouseClick(row(host, 1), 200, 40)
        compare(host.messages.calls, ["selectRow 1"])
        verify(list(host).activeFocus)
        verify(!row(host, 1).focusShown)
        keyClick(Qt.Key_Down)
        compare(host.messages.currentRow, 2)
    }

    function test_keys_move() {
        const host = make()
        focusList(host)
        compare(host.messages.currentRow, -1)
        verify(row(host, 0).focusShown, "the ring shows where the keys start")
        keyClick(Qt.Key_Down)
        compare(host.messages.currentRow, 0)
        keyClick(Qt.Key_Down)
        compare(host.messages.currentRow, 1)
        verify(row(host, 1).focusShown && !row(host, 0).focusShown)
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Up)
        compare(host.messages.currentRow, 0)
        keyClick(Qt.Key_End)
        compare(host.messages.currentRow, 6)
        verify(whole(host, 6))
        keyClick(Qt.Key_Down)
        compare(host.messages.currentRow, 6)
        keyClick(Qt.Key_Home)
        compare(host.messages.currentRow, 0)
        const calls = host.messages.calls.length
        keyClick(Qt.Key_Down, Qt.ControlModifier)
        keyClick(Qt.Key_Down, Qt.ShiftModifier)
        compare(host.messages.calls.length, calls, "selecting several comes with M4")
    }

    function test_every_first_key_starts_at_the_top_data() {
        return [{ tag: "Up", key: Qt.Key_Up }, { tag: "Page Up", key: Qt.Key_PageUp }, { tag: "Page Down", key: Qt.Key_PageDown }]
    }

    function test_every_first_key_starts_at_the_top(data) {
        const host = make()
        focusList(host)
        keyClick(data.key)
        compare(host.messages.currentRow, 0)
    }

    function test_keys_keep_the_row_whole_on_screen() {
        const host = makeBig(500)
        focusList(host)
        for (let step = 0; step < 45; ++step) {
            keyClick(Qt.Key_Down)
            verify(whole(host, host.messages.currentRow), "down to " + host.messages.currentRow)
        }
        for (let step = 0; step < 45; ++step) {
            keyClick(Qt.Key_Up)
            verify(whole(host, host.messages.currentRow), "up to " + host.messages.currentRow)
        }
        compare(host.messages.currentRow, 0)
        keyClick(Qt.Key_PageDown)
        const page = host.messages.currentRow
        verify(page >= 4 && whole(host, page))
        keyClick(Qt.Key_PageDown)
        compare(host.messages.currentRow, 2 * page)
        keyClick(Qt.Key_PageUp)
        keyClick(Qt.Key_PageUp)
        compare(host.messages.currentRow, 0)
        compare(list(host).contentItem.contentY, list(host).contentItem.originY)
    }

    // --- Conversations ------------------------------------------------------------------------------------------

    function test_conversation_with_the_pointer() {
        const host = make()
        const maya = row(host, 0)
        const badge = part(maya, "conversationCount")
        mouseClick(badge, badge.width / 2, badge.height / 2)
        compare(host.messages.calls, ["setExpanded 0 true"])
        compare(host.messages.currentRow, -1, "the count opens it and selects nothing")
        const child = row(host, 1)
        verify(child.child)
        const body = part(child, "rowBody")
        compare(body.x, Theme.space6 + Theme.space16)
        compare(body.height, Theme.messageRowShortHeight)
        verify(!part(child, "rowSubject").visible && !part(child, "rowAvatar").visible)
        verify(part(child, "rowPreview").visible)
        mouseClick(badge, badge.width + 2, -2)
        compare(host.messages.calls[1], "setExpanded 0 false", "24 px around it count too")
        compare(host.messages.count, 7)
    }

    function test_a_row_says_its_place_and_whether_it_is_open() {
        const host = make()
        const total = host.messages.count
        compare(row(host, 0).Accessible.description, "1 of " + total + ". " + host.messages.get(0).preview)
        compare(row(host, 1).place, "2 of " + total)
        verify(row(host, 0).Accessible.expandable && !row(host, 0).Accessible.expanded)
        verify(!row(host, 2).Accessible.expandable)
        focusList(host)
        host.messages.selectRow(1)
        host.messages.setExpanded(0, true)
        waitForRendering(host)
        verify(row(host, 0).Accessible.expanded)
        const here = host.messages.currentRow
        verify(here > 1, "it moved down")
        compare(row(host, here).place, "2 of " + total, "nothing is read out again under the keys")
        keyClick(Qt.Key_Down)
        compare(row(host, here).place, (here + 1) + " of " + host.messages.count)
        compare(row(host, here + 1).place, (here + 2) + " of " + host.messages.count)
    }

    function test_conversation_with_the_keys() {
        const host = make()
        focusList(host)
        keyClick(Qt.Key_Home)
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Right)
        verify(row(host, 0).expanded)
        compare(host.messages.currentRow, 0)
        keyClick(Qt.Key_Right)
        compare(host.messages.currentRow, 1, "then to its first message")
        keyClick(Qt.Key_Right)
        compare(host.messages.currentRow, 1)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Left)
        compare(host.messages.currentRow, 0, "from inside, back to the conversation")
        keyClick(Qt.Key_Left)
        verify(!row(host, 0).expanded)
        keyClick(Qt.Key_Down)
        compare(host.messages.currentRow, 1)
        keyClick(Qt.Key_Right)
        compare(host.messages.count, 7, "one message has nothing to open")
    }

    function test_children_keep_their_preview_in_compact() {
        Session.compactDensity = true
        const host = make()
        host.messages.setExpanded(0, true)
        waitForRendering(host)
        verify(part(row(host, 1), "rowPreview").visible)
        compare(part(row(host, 1), "rowBody").height, 50)
    }

    // --- The place in the list ------------------------------------------------------------------------------------

    function test_opening_a_conversation_moves_nothing_above_it() {
        const host = make()
        host.messages.selectRow(1)
        const before = part(row(host, 0), "rowBody").mapToItem(host, 0, 0).y
        host.messages.setExpanded(0, true)
        waitForRendering(host)
        compare(part(row(host, 0), "rowBody").mapToItem(host, 0, 0).y, before)
        compare(host.messages.currentRow, 4)
        verify(row(host, 4).selected)
    }

    function test_new_mail_at_the_top_is_seen() {
        const host = make()
        host.messages.selectRow(1)
        host.messages.arrive("Lena Fischer")
        waitForRendering(host)
        const view = list(host).contentItem
        tryCompare(view, "firstRow", 0)
        tryVerify(() => view.contentY <= view.originY + 0.5)
        verify(whole(host, 0))
        compare(host.messages.currentRow, 2)
        verify(row(host, 2).selected)
    }

    function test_new_mail_moves_nothing_further_down() {
        const host = makeBig(500)
        const view = list(host).contentItem
        host.messages.selectRow(102)
        view.reveal(102)
        view.contentY += 37
        waitForRendering(host)
        const before = part(row(host, 102), "rowBody").mapToItem(host, 0, 0).y
        for (let mail = 1; mail <= 3; ++mail) {
            host.messages.arrive("New " + mail)
            waitForRendering(host)
            fuzzyCompare(part(row(host, 102 + mail), "rowBody").mapToItem(host, 0, 0).y, before, 1)
        }
        compare(host.messages.currentRow, 105)
        verify(row(host, 105).selected)
    }

    function test_density_keeps_the_place_data() {
        return [{ tag: "the current row on screen", current: true }, { tag: "the current row elsewhere", current: false }]
    }

    function test_density_keeps_the_place(data) {
        const host = makeBig(1000)
        const view = list(host).contentItem
        host.messages.selectRow(data.current ? 402 : 10)
        view.positionViewAtIndex(400, ListView.Beginning)
        waitForRendering(host)
        compare(view.firstRow, 400)
        for (const change of [() => Session.compactDensity = true, () => Session.compactDensity = false,
                              () => host.mainView.previews = false, () => Session.textScale = 1.5]) {
            change()
            waitForRendering(host)
            tryVerify(() => view.heldRow === -1)
            if (data.current)
                verify(whole(host, 402))
            else
                compare(view.firstRow, 400)
        }
    }

    function test_the_core_moves_the_list() {
        const host = makeBig(500)
        host.messages.selectRow(300)
        host.messages.revealRequested(300)
        verify(whole(host, 300))
        host.messages.revealRequested(-1)
        const view = list(host).contentItem
        compare(view.contentY, view.originY)
        compare(view.firstRow, 0)
    }

    // --- The heading that sticks --------------------------------------------------------------------------------------

    function test_sticky_heading_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_sticky_heading(data) {
        Session.dark = data.dark
        const host = makeBig(200)
        const view = list(host).contentItem
        const sticky = findChild(host, "stickyHeading")
        verify(!sticky.visible, "at the top the section's own heading shows")
        view.contentY = 100
        verify(sticky.visible)
        compare(sticky.section, "Day 0")
        compare(sticky.y, 0)
        verify(Qt.colorEqual(sticky.color, Theme.pane))
        // The next heading pushes it out, and takes its place without a jump.
        view.positionViewAtIndex(20, ListView.Beginning)
        const next = row(host, 20).y
        view.contentY = next - 10
        compare(sticky.section, "Day 0")
        compare(sticky.y, -(Theme.groupHeaderHeight - 10 - Theme.groupHeaderGap))
        view.contentY = next + Theme.groupHeaderGap + 1
        compare(sticky.section, "Day 1")
        compare(sticky.y, 0)
        verify(sticky.Accessible.ignored)
    }

    function test_a_list_without_sections_has_no_sticky_heading() {
        const host = make()
        for (let at = 0; at < host.messages.count; ++at) {
            host.messages.setProperty(at, "section", "")
            host.messages.setProperty(at, "sectionStart", false)
        }
        host.height = 400
        waitForRendering(host)
        list(host).contentItem.contentY = 60
        verify(!findChild(host, "stickyHeading").visible)
        compare(part(row(host, 1), "rowBody").y, 0)
    }

    // --- 100 000 rows ------------------------------------------------------------------------------------------------------

    function delegates(host) {
        return list(host).contentItem.contentItem.children.filter(child => child.conversationCount !== undefined).length
    }

    function test_a_hundred_thousand_rows() {
        const host = makeBig(100000)
        const view = list(host).contentItem
        compare(view.count, 100000)
        const read = () => {
            let loaded = 0
            for (let at = 0; at < 100000; at += 1)
                loaded += host.messages.get(at).loaded ? 1 : 0
            return loaded
        }
        verify(delegates(host) < 60, "rows exist only near the screen: " + delegates(host))
        // Scrolling: every step within a frame at 60 Hz, on average, with rows arriving.
        const started = Date.now()
        for (let step = 0; step < 300; ++step)
            view.contentY += 180
        const each = (Date.now() - started) / 300
        console.info("scrolling: " + each.toFixed(2) + " ms a step, " + delegates(host) + " rows alive")
        verify(each < 16, each + " ms a step")
        verify(delegates(host) < 90)
        // Jumping: to the end, the middle and back.
        focusList(host)
        host.messages.selectRow(0)
        const jump = Date.now()
        keyClick(Qt.Key_End)
        compare(host.messages.currentRow, 99999)
        verify(whole(host, 99999))
        view.positionViewAtIndex(50000, ListView.Beginning)
        view.look()
        verify(row(host, 50000).loaded)
        keyClick(Qt.Key_Home)
        verify(whole(host, 0))
        const jumps = Date.now() - jump
        console.info("three jumps: " + jumps + " ms")
        verify(jumps < 1000, jumps + " ms")
        verify(read() < 2000, "only what was looked at is read: " + read())
    }

    function test_rows_not_read_yet_are_placeholders() {
        const host = makeBig(5000)
        const view = list(host).contentItem
        host.messages.held = true
        view.positionViewAtIndex(3000, ListView.Beginning)
        waitForRendering(host)
        const item = row(host, 3000)
        verify(!item.loaded)
        verify(findChild(item, "rowPlaceholder"))
        verify(!part(item, "rowLines").visible)
        compare(item.height, Theme.messageRowHeight)
        compare(item.Accessible.name, "Getting this message…")
        compare(host.messages.asked[0], 3000)
        // They arrive: nothing above the first row's text moves, and the bars are gone.
        host.messages.answer()
        waitForRendering(host)
        compare(view.firstRow, 3000)
        verify(row(host, 3001).loaded)
        verify(!findChild(row(host, 3001), "rowPlaceholder"))
        verify(part(row(host, 3001), "rowLines").visible)
    }

    // --- Title row, bar, tabs, chips -----------------------------------------------------------------------------------------

    function test_title() {
        const host = make()
        compare(findChild(host, "listTitle").text, "Inbox")
        compare(findChild(host, "listAccount").text, "Work")
        host.messages.title = "A folder whose name is much longer than the list is wide, by far"
        waitForRendering(host)
        const title = findChild(host, "listTitle")
        verify(title.truncated)
        const select = findChild(host, "selectMessages")
        verify(title.mapToItem(host, title.width, 0).x <= select.mapToItem(host, 0, 0).x)
        compare(findChild(host, "listAccount").width, 0)
        verify(!select.enabled, "selecting several comes with M4")
        host.commands.available = host.commands.available.concat(["select-messages"])
        mouseClick(select)
        compare(host.commands.calls, ["select-messages"])
    }

    function test_sign_in_bar() {
        const host = make()
        const bar = findChild(host, "signInBar")
        verify(!bar.visible)
        host.messages.signInText = "Sign in again to keep Work up to date."
        host.messages.signInAccount = "a1"
        waitForRendering(host)
        verify(bar.visible)
        verify(Qt.colorEqual(bar.color, Theme.selectionInactive))
        const asked = spy(host.pane, "signInRequested")
        mouseClick(findChild(host, "signInButton"))
        compare(host.signIn.calls, ["signInAgain a1"])
        compare(asked.count, 1)
        // A long name wraps instead of running under the button.
        // The server leads into this network: its settings, and no button for a provider my-mail knows.
        host.messages.signInAccount = ""
        host.messages.signInText = "Fastmail's server leads into the network you are in. my-mail tries again by itself. No password was sent."
        verify(bar.visible)
        verify(!findChild(host, "signInButton").visible)
        host.messages.serversAccount = "a1"
        const servers = spy(host.pane, "serversRequested")
        const button = findChild(host, "signInButton")
        compare(button.text, "Server settings")
        waitForRendering(host)
        mouseClick(button)
        compare(servers.count, 1)
        compare(servers.signalArguments[0][0], "a1")
        compare(host.signIn.calls, ["signInAgain a1"])
        host.messages.serversAccount = ""
        host.messages.signInAccount = "a1"
        host.messages.signInText = "Sign in again to keep the account of a very long company name up to date."
        host.width = 320
        waitForRendering(host)
        const text = findChild(host, "signInText")
        verify(!text.truncated && text.lineCount > 1)
        verify(bar.height >= text.height)
    }

    function test_focused_and_other() {
        const host = make()
        const tabs = findChild(host, "focusTabs")
        verify(!tabs.visible, "a folder without them has no tabs")
        host.messages.focus = "focused"
        waitForRendering(host)
        verify(tabs.visible)
        compare(tabs.labels, ["Focused", "Other · 3"])
        mouseClick(tabs, 120, 15)
        compare(host.messages.calls, ["setFocus other"])
        compare(tabs.currentIndex, 1)
        tabs.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Left)
        compare(host.messages.focus, "focused")
        compare(tabs.Accessible.name, "Focused and Other")
    }

    function test_filters() {
        const host = make()
        const chips = findChild(host, "filterChips")
        chips.forceActiveFocus(Qt.TabFocusReason)
        for (const name of ["unread", "flagged", "to-me", "has-files"]) {
            keyClick(Qt.Key_Right)
            compare(host.messages.filter, name)
        }
        compare(chips.currentIndex, 4)
        keyClick(Qt.Key_Home)
        compare(host.messages.filter, "all")
    }

    // --- Long conversations, and windows ---

    function test_the_rest_of_a_long_conversation_with_the_keys() {
        const host = make()
        host.messages.setProperty(1, "moreText", "Show 29 more")
        host.messages.selectRow(1)
        list(host).forceActiveFocus(Qt.TabFocusReason)
        host.messages.calls = []
        const more = () => findChild(row(host, 1), "rowMore").item
        verify(more() && !more().current)
        const below = row(host, 2).y
        verify(below >= row(host, 1).y + row(host, 1).body.height + more().height, "it has its place")
        keyClick(Qt.Key_Down)
        verify(more().current && more().focusShown)
        compare(host.messages.calls, [], "the message stays selected")
        keyClick(Qt.Key_Up)
        verify(!more().current)
        compare(host.messages.currentRow, 1)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        compare(host.messages.currentRow, 2, "past it")
        host.messages.selectRow(1)
        for (const key of [Qt.Key_Space, Qt.Key_Return, Qt.Key_Right]) {
            host.messages.setProperty(1, "moreText", "Show 2 more")
            host.messages.calls = []
            keyClick(Qt.Key_Down)
            keyClick(key)
            compare(host.messages.calls, ["showMore 1"])
            compare(host.messages.currentRow, 1)
        }
    }

    function test_the_rest_of_a_long_conversation_with_the_pointer() {
        const host = make()
        host.messages.setProperty(1, "moreText", "Show 29 more")
        const line = findChild(row(host, 1), "listMoreText")
        host.messages.calls = []
        mouseClick(line)
        compare(host.messages.calls, ["showMore 1"])
    }

    function test_a_double_click_opens_a_window() {
        const host = make()
        // Qt Test's clicks are never close enough in time for a double tap (tst_Main says why).
        row(host, 1).openRequested()
        compare(host.commands.calls, ["open-window"])
        // A draft is written on, and while several are selected a click only selects.
        host.commands.calls = []
        host.messages.title = "Drafts"
        host.messages.calls = []
        row(host, 2).openRequested()
        verify(host.messages.calls.includes("openDraft 2"))
        host.messages.title = "Inbox"
        host.actions.selecting = true
        row(host, 3).openRequested()
        compare(host.commands.calls, [])
    }

    // --- Sort and view ------------------------------------------------------------------------------------------------------------

    function openOptions(host) {
        const menu = findChild(host, "listOptions")
        mouseClick(findChild(host, "sortAndView"))
        tryVerify(() => menu.opened)
        return menu
    }

    function test_options_data() {
        return [{ tag: "from", item: "sortFrom", call: "sortBy from" }, { tag: "subject", item: "sortSubject", call: "sortBy subject" },
                { tag: "date", item: "sortDate", call: "sortBy date" },
                { tag: "oldest", item: "orderReversed", call: "setReversed true" },
                { tag: "newest", item: "orderNatural", call: "setReversed false" },
                { tag: "conversations", item: "showConversations", call: "setConversations false" },
                { tag: "previews", item: "showPreviews", view: "setPreviews false" },
                { tag: "compact", item: "densityCompact", view: "setCompact true" },
                { tag: "comfortable", item: "densityComfortable", view: "setCompact false" }]
    }

    function test_options(data) {
        const host = make()
        const menu = openOptions(host)
        mouseClick(findChild(menu.contentItem, data.item))
        tryVerify(() => !menu.visible)
        compare(host.messages.calls, data.call ? [data.call] : [])
        compare(host.mainView.calls, data.view ? [data.view] : [])
    }

    function test_options_say_what_is_on() {
        const host = make()
        const menu = openOptions(host)
        const item = name => findChild(menu.contentItem, name)
        verify(item("sortDate").marked && item("orderNatural").marked && item("showConversations").marked)
        verify(item("showPreviews").marked && item("densityComfortable").marked)
        verify(!item("sortFrom").marked && !item("orderReversed").marked && !item("densityCompact").marked)
        compare([item("orderNatural").text, item("orderReversed").text], ["Newest first", "Oldest first"])
        compare(item("sortFrom").text, "From")
        host.messages.peopleText = "To"
        compare(item("sortFrom").text, "To", "in Sent Items and Drafts")
        verify(!item("sortSize"), "not by size: the owner decided")
        host.messages.sortBy("from")
        verify(!item("showConversations").enabled, "only a list by date has conversations")
        compare([item("orderNatural").text, item("orderReversed").text], ["A to Z", "Z to A"])
        Session.compactDensity = true
        verify(item("densityCompact").marked)
        verify(!item("showPreviews").enabled, "compact rows have no line for one")
        verify(menu.itemAt(menu.count - 1).y + menu.itemAt(menu.count - 1).height <= menu.contentItem.contentHeight)
    }

    function test_options_from_the_keyboard() {
        const host = make()
        const button = findChild(host, "sortAndView")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const menu = findChild(host, "listOptions")
        tryVerify(() => menu.opened)
        verify(findChild(menu.contentItem, "sortDate").activeFocus)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(host.messages, "sort", "from")
        tryVerify(() => button.activeFocus)
    }

    // --- First load and empty -------------------------------------------------------------------------------------------------------

    function test_first_load_data() {
        return looks()
    }

    function test_first_load(data) {
        Session.dark = data.dark
        Session.compactDensity = data.compact
        const host = make()
        host.messages.clear()
        host.messages.state = "loading"
        waitForRendering(host)
        const first = findChild(host, "firstLoad")
        verify(first.visible)
        const ghosts = first.children.filter(child => child.space !== undefined)
        compare(ghosts.length, 6)
        compare(ghosts[1].y - ghosts[0].y, data.compact ? 50 : 67)
        compare(first.Accessible.name, "Getting your mail…")
        verify(!list(host).visible)
        verify(!findChild(host, "emptyState").visible)
    }

    function test_empty_data() {
        return [{ tag: "inbox", kind: "inbox", icon: "empty-inbox", title: "You're all caught up", note: "New mail shows up here." },
                { tag: "folder", kind: "folder", icon: "empty-folder", title: "Nothing in Archive" },
                { tag: "filter", kind: "filter", icon: "empty-filter", title: "No unread messages", action: "emptyButton", words: "Show all" },
                { tag: "focused", kind: "focused", icon: "empty-inbox", title: "Nothing in Focused", action: "emptyLink", words: "3 new in Other" }]
    }

    function test_empty(data) {
        const host = make()
        host.messages.showEmpty(data.kind)
        waitForRendering(host)
        const empty = findChild(host, "emptyState")
        verify(empty.visible && !list(host).visible)
        compare(findChild(empty, "emptyIcon").glyph, data.icon)
        verify(findChild(empty, "emptyIcon").known)
        compare(findChild(empty, "emptyTitle").text, data.title)
        compare(findChild(empty, "emptyNote").visible, data.note !== undefined)
        for (const name of ["emptyButton", "emptyLink"])
            compare(findChild(empty, name).visible, name === data.action, name)
        if (data.action) {
            const action = findChild(empty, data.action)
            compare(action.text, data.words)
            mouseClick(action)
            compare(host.messages.calls.slice(-1), ["runEmptyAction"])
        }
    }

    function test_empty_in_a_short_list_keeps_its_top() {
        const host = make({ height: 200 })
        host.messages.showEmpty("filter")
        waitForRendering(host)
        const icon = findChild(host, "emptyIcon")
        verify(icon.mapToItem(findChild(host, "emptyState"), 0, 0).y >= 0)
    }

    // --- Focus and accessibility ------------------------------------------------------------------------------------------------------------

    function test_tab_order() {
        const host = make()
        host.messages.focus = "focused"
        host.messages.signInText = "Sign in again to keep Work up to date."
        host.messages.signInAccount = "a1"
        findChild(host, "sortAndView").forceActiveFocus(Qt.TabFocusReason)
        for (const name of ["signInButton", "focusTabs", "filterChips", "messageList", "sortAndView"]) {
            keyClick(Qt.Key_Tab)
            verify(findChild(host, name).activeFocus, name)
        }
    }

    function test_focus_goes_to_what_is_there() {
        const host = make()
        host.pane.focusList(Qt.TabFocusReason)
        verify(list(host).activeFocus)
        host.messages.showEmpty("inbox")
        host.pane.focusList(Qt.TabFocusReason)
        verify(findChild(host, "filterChips").activeFocus)
    }

    function test_focus_follows_the_first_rows() {
        const host = make()
        const chips = findChild(host, "filterChips")
        host.messages.state = "loading"
        host.pane.focusList(Qt.TabFocusReason)
        verify(chips.activeFocus)
        host.messages.state = "rows"
        verify(list(host).activeFocus && list(host).visualFocus)
        // The list goes and comes back with the keyboard on it.
        host.messages.state = "loading"
        verify(chips.activeFocus)
        host.messages.state = "rows"
        verify(list(host).activeFocus)
        // An empty list hands the keyboard over, and new mail does not take it back.
        host.messages.showEmpty("inbox")
        verify(chips.activeFocus)
        host.messages.state = "rows"
        verify(chips.activeFocus)
        // Nor does the first load, once the user has gone elsewhere or chosen a filter.
        host.messages.state = "loading"
        host.pane.focusList(Qt.TabFocusReason)
        findChild(host, "sortAndView").forceActiveFocus(Qt.TabFocusReason)
        host.messages.state = "rows"
        verify(findChild(host, "sortAndView").activeFocus)
        host.messages.state = "loading"
        host.pane.focusList(Qt.TabFocusReason)
        keyClick(Qt.Key_Right)
        host.messages.state = "rows"
        verify(chips.activeFocus)
    }

    // A popup closes over a list that loads: it gives the keyboard to the pane, as the list is hidden.
    function test_focus_does_not_rest_on_the_pane() {
        const host = make()
        const chips = findChild(host, "filterChips")
        list(host).forceActiveFocus(Qt.TabFocusReason)
        host.messages.state = "loading"
        list(host).focus = false
        chips.focus = false
        host.pane.forceActiveFocus(Qt.PopupFocusReason)
        tryVerify(() => chips.activeFocus)
        host.messages.state = "rows"
        verify(list(host).activeFocus)
        // The rows were faster than the hand over.
        list(host).focus = false
        host.pane.forceActiveFocus(Qt.PopupFocusReason)
        tryVerify(() => list(host).activeFocus)
        // The user was faster: the keyboard stays where it went.
        list(host).focus = false
        host.pane.forceActiveFocus(Qt.PopupFocusReason)
        findChild(host, "sortAndView").forceActiveFocus(Qt.TabFocusReason)
        wait(50)
        verify(findChild(host, "sortAndView").activeFocus)
    }

    function test_accessibility() {
        const host = make()
        compare(host.pane.Accessible.name, "Messages")
        compare(list(host).Accessible.role, Accessible.List)
        const maya = row(host, 0)
        compare(maya.Accessible.role, Accessible.ListItem)
        compare(maya.Accessible.name, "Unread. Maya Lindqvist. Draft of the talk. 09:12.")
        compare(maya.Accessible.description, "1 of 7. Attached is the reworked opening. The second half")
        verify(!maya.Accessible.selected)
        maya.Accessible.pressAction()
        verify(maya.Accessible.selected)
        maya.Accessible.toggleAction()
        verify(maya.expanded)
        compare(part(maya, "sectionHeading").Accessible.role, Accessible.Heading)
        host.messages.announcement("7 messages")
    }

    // --- Several messages, menus, quick actions, dragging ----------------------------------------------------------

    function test_clicks_that_select_several() {
        const host = make()
        mouseClick(row(host, 1), 200, 20, Qt.LeftButton, Qt.ControlModifier)
        compare(host.actions.calls, ["toggleRow 1"])
        verify(findChild(host.pane, "selectionBar").visible)
        verify(!findChild(host.pane, "filterChips").visible)
        mouseClick(row(host, 4), 200, 20, Qt.LeftButton, Qt.ShiftModifier)
        compare(host.actions.calls[1], "extendTo 4")
        // While selecting, a plain click is one more, and selects no message to read.
        host.messages.calls = []
        mouseClick(row(host, 2), 200, 20)
        compare(host.actions.calls[2], "toggleRow 2")
        compare(host.messages.calls, [])
    }

    function test_keys_that_select_several() {
        const host = make()
        host.messages.selectRow(2)
        list(host).forceActiveFocus(Qt.TabFocusReason)
        for (const [key, modifier, call] of [[Qt.Key_Down, Qt.ShiftModifier, "extendTo 3"],
                                             [Qt.Key_Up, Qt.ShiftModifier, "extendTo 1"],
                                             [Qt.Key_Home, Qt.ShiftModifier, "extendTo 0"],
                                             [Qt.Key_Space, Qt.ControlModifier, "toggleRow 2"],
                                             [Qt.Key_A, Qt.ControlModifier, "selectAll"],
                                             [Qt.Key_Escape, Qt.NoModifier, "clearSelection"]]) {
            host.actions.calls = []
            keyClick(key, modifier)
            compare(host.actions.calls, [call])
        }
        host.actions.calls = []
        keyClick(Qt.Key_Escape)
        compare(host.actions.calls, [], "nothing is selected any more")
    }

    function test_boxes_show_what_is_selected() {
        const host = make()
        compare(findChild(row(host, 1), "rowBox"), null)
        host.actions.select(2)
        host.messages.setProperty(1, "checked", true)
        verify(findChild(row(host, 1), "rowBox"))
        verify(row(host, 1).filled && !row(host, 0).filled)
        verify(!findChild(row(host, 1), "rowAvatar").visible)
        mouseClick(findChild(row(host, 0), "rowBox"))
        compare(host.actions.calls, ["toggleRow 0"], "once")
    }

    function test_menu_is_about_the_row() {
        const host = make()
        const asked = spy(host.pane, "menuRequested")
        host.messages.selectRow(0)
        mouseClick(row(host, 3).body, 200, 20, Qt.RightButton)
        tryCompare(asked, "count", 1)
        compare(host.messages.currentRow, 3, "it is selected first")
        compare(asked.signalArguments[0][2], false)
        list(host).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Menu)
        compare(asked.count, 2)
        compare(asked.signalArguments[1][2], true)
        // On one of the selected ones it is about all of them.
        host.actions.select(2)
        host.messages.setProperty(1, "checked", true)
        host.actions.calls = []
        mouseClick(row(host, 1), 200, 20, Qt.RightButton)
        tryCompare(asked, "count", 3)
        compare(host.actions.calls, [])
    }

    function test_quick_actions() {
        const host = make()
        mouseMove(row(host, 1), 200, 30)
        tryVerify(() => findChild(row(host, 1), "quick-archive") !== null)
        verify(!findChild(row(host, 1), "rowTime").visible)
        mouseClick(findChild(row(host, 1), "quick-archive"))
        compare(host.actions.calls, ["runOnRow archive 1"])
        compare(host.messages.currentRow, -1, "the row is not opened")
    }

    function test_dragging() {
        const host = make()
        const started = spy(host.pane, "dragStarted")
        const ended = spy(host.pane, "dragEnded")
        const moved = row(host, 2)
        mousePress(moved, 100, 30)
        for (let step = 1; step < 6; ++step)
            mouseMove(moved, 100 - 8 * step, 30 + 4 * step, -1, Qt.LeftButton)
        tryCompare(started, "count", 1)
        compare(host.messages.currentRow, 2)
        host.pane.dragging = true
        verify(findChild(moved, "rowLines").opacity < 1)
        compare(findChild(row(host, 3), "rowLines").opacity, 1)
        mouseRelease(moved, 60, 50)
        tryCompare(ended, "count", 1)
    }

    function test_category_and_due_date() {
        const host = make()
        host.messages.setProperty(0, "category", "Travel")
        host.messages.setProperty(0, "categoryColour", "blue")
        host.messages.setProperty(0, "categoryOthers", 1)
        host.messages.setProperty(0, "dueText", "Overdue")
        host.messages.setProperty(0, "overdue", true)
        const shown = row(host, 0)
        verify(findChild(shown, "rowCategory").visible && findChild(shown, "rowCategoryOthers").visible)
        compare(findChild(shown, "rowDue").color, Theme.negative)
        verify(findChild(shown, "rowPreview").x > findChild(shown, "rowCategory").x)
        compare(findChild(row(host, 1), "rowPreview").x, 0)
    }

    function test_a_draft_of_this_computer_data() {
        const rows = []
        for (const compact of [false, true])
            for (const dark of [false, true])
                for (const width of [320, 384])
                    rows.push({ tag: (compact ? "compact" : "comfortable") + (dark ? ", dark, " : ", light, ") + width,
                                compact: compact, dark: dark, width: width })
        return rows
    }

    function test_a_draft_of_this_computer(data) {
        Session.dark = data.dark
        Session.compactDensity = data.compact
        const host = make()
        host.width = data.width
        const messages = host.messages
        messages.setProperty(0, "draft", true)
        messages.setProperty(0, "subject", "Agenda for the offsite in Lisbon, with everything we talked about")
        messages.setProperty(0, "hereText", "On this computer")
        messages.setProperty(0, "attachments", true)
        const shown = row(host, 0)
        const here = findChild(shown, "rowHere")
        const subject = findChild(shown, "rowSubject")
        const marks = findChild(shown, "rowMarks")
        verify(here.visible && !here.truncated)
        compare(here.font.pixelSize, Theme.textSm)
        // Between the subject and the marks, on the line of both.
        verify(subject.width > 0 && subject.x + subject.width <= here.x)
        verify(here.x + here.width <= marks.x)
        compare(here.y, subject.y)
        // Its contrast is checked with every colour of the theme (`theme_contrast` in app/tests/qml.rs).
        compare(here.color, Theme.muted)
        messages.selectRow(0)
        compare(here.color, Theme.accentOn)
        shown.windowActive = false
        compare(here.color, Theme.textSoft)
        // Once the server has it the words go, and the subject has their room.
        const before = subject.width
        messages.setProperty(0, "hereText", "")
        verify(!here.visible && subject.width > before)
    }

    // Signed or encrypted (DESIGN §3.39): a lock among the marks; one that hides its subject says so in our own words.
    function test_a_protected_message() {
        const host = make()
        const messages = host.messages
        const shown = row(host, 0)
        const lock = findChild(shown, "lockMark")
        verify(!lock.visible)
        messages.setProperty(0, "locked", true)
        verify(lock.visible)
        compare(lock.width, Theme.iconRow)
        const preview = findChild(shown, "rowPreview")
        const usual = preview.color
        messages.set(0, { subject: "Encrypted message", preview: "Open it to read it", sealed: true })
        compare(findChild(shown, "rowSubject").text, "Encrypted message")
        compare(preview.text, "Open it to read it")
        verify(Qt.colorEqual(preview.color, Theme.textSoft))
        messages.selectRow(0)
        verify(Qt.colorEqual(preview.color, shown.secondary))
        messages.set(0, { sealed: false })
        shown.windowActive = false
        verify(Qt.colorEqual(preview.color, shown.secondary) || Qt.colorEqual(preview.color, usual))
    }

    function test_a_draft_of_this_computer_opens_at_once() {
        const host = make()
        host.messages.setProperty(2, "hereText", "On this computer")
        mouseClick(findChild(row(host, 2), "rowSubject"))
        compare(host.messages.calls, ["selectRow 2", "openDraft 2"])
        // The keys pass over it; Enter opens it.
        host.messages.calls = []
        list(host).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Down)
        compare(host.messages.calls, ["selectRow 1", "selectRow 2"])
        keyClick(Qt.Key_Return)
        verify(host.messages.calls.includes("openDraft 2"))
        // While several are being selected a click is one more.
        host.messages.calls = []
        host.actions.selecting = true
        mouseClick(findChild(row(host, 2), "rowSubject"))
        verify(!host.messages.calls.includes("openDraft 2"))
    }

    function test_the_keyboard_comes_back_with_what_is_undone() {
        const host = make()
        const chips = findChild(host, "filterChips")
        list(host).forceActiveFocus(Qt.TabFocusReason)
        host.messages.showEmpty("inbox")
        verify(chips.activeFocus)
        host.actions.takenBack()
        host.messages.state = "rows"
        verify(list(host).activeFocus && list(host).visualFocus)
        // Not when the user went elsewhere meanwhile, or to the filters on purpose.
        host.messages.showEmpty("inbox")
        findChild(host, "sortAndView").forceActiveFocus(Qt.TabFocusReason)
        chips.forceActiveFocus(Qt.TabFocusReason)
        host.actions.takenBack()
        host.messages.state = "rows"
        verify(chips.activeFocus)
    }
}
