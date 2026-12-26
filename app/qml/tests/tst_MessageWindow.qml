import QtQuick
import QtQuick.Templates as T
import QtTest
import MyMail
import "mock" as Core

// Messages in windows of their own (DESIGN §3.26, ARCHITECTURE §9.13).
TestCase {
    id: testCase

    name: "MessageWindow"
    width: 400
    height: 300
    visible: true
    when: windowShown

    Component {
        id: harness

        Item {
            id: root

            property alias rows: rows
            property alias windows: windows
            property alias commands: commands
            property alias actions: actions
            property alias compose: compose
            property alias personCard: personCard
            property var made: []

            function open(windowId: string, kind: string): var {
                const reading = readingComponent.createObject(root)
                reading.fill(kind)
                rows.append({ windowId: windowId, replyDraft: "", reading: reading })
                return windows.objectAt(rows.count - 1)
            }

            Component { id: readingComponent; Core.Reading {} }
            Component {
                id: partsComponent

                ComposeParts {
                    draft: Core.Draft { kind: "reply" }
                    to: Core.Recipients { field: "to" }
                    cc: Core.Recipients { field: "cc" }
                    bcc: Core.Recipients { field: "bcc" }
                    suggestions: Core.Suggestions {}
                    chipPeople: Core.ChipPeople {}
                    files: Core.DraftFiles {}
                }
            }
            Core.Commands { id: commands }
            Core.Actions { id: actions }
            Core.Compose { id: compose }
            Core.FolderPicker { id: folderPicker }
            Core.CategoryPicker { id: categoryPicker }
            Core.TimeChoices { id: timeChoices }
            Core.MeetingProposal { id: meetingProposal }
            Core.CommandPalette { id: commandPalette }
            Core.Shortcuts { id: shortcuts }
            Core.MessageSource { id: messageSource }
            Component { id: page; Item {} }

            Core.PersonCard { id: personCard }
            Core.OpenMessages { id: rows }
            MessageWindows {
                id: windows

                messageWindows: rows
                commands: commands
                compose: compose
                tools: ({ actions: actions, folderPicker: folderPicker, categoryPicker: categoryPicker,
                          timeChoices: timeChoices, meetingProposal: meetingProposal, commandPalette: commandPalette, shortcuts: shortcuts,
                          messageSource: messageSource })
                partsOf: (draftId, owner) => {
                    // Not a binding's: the card asks for its parts in one.
                    root.made.push(draftId)
                    const made = partsComponent.createObject(owner)
                    made.to.fill(["Tom Becker"])
                    return made
                }
                personCard: personCard
                htmlView: page
            }
        }
    }

    function make(): var {
        return createTemporaryObject(harness, testCase)
    }

    function shown(window: var): var {
        verify(window)
        tryVerify(() => window.visible && window.active)
        return window
    }

    function test_it_shows_its_message() {
        const h = make()
        const window = shown(h.open("a", "text"))
        compare(window.width, Theme.messageWindowWidth)
        compare(window.height, Theme.messageWindowHeight)
        compare(window.title, window.reading.subject)
        compare(findChild(window.contentItem, "windowTitle").text, window.reading.subject)
        verify(window.pane.hasMessage)
        verify(window.pane.activeFocus, "the arrows scroll at once")
    }

    // What is asked about an answer that was given in a window is asked there.
    function test_a_question_about_an_answer_stands_in_its_window() {
        const h = make()
        const other = shown(h.open("a", "text"))
        const window = shown(h.open("b", "invitation"))
        window.reading.answerAsked("You always encrypt to Mateo Silva, but mails about meetings can't be encrypted.")
        const question = findChild(window.pane, "answerQuestion")
        tryVerify(() => question.opened)
        compare(question.parent.Window.window, window)
        verify(!findChild(other.pane, "answerQuestion").visible)
        findChild(question.contentItem, "confirmCancel").clicked()
        tryVerify(() => !question.visible)
        compare(window.reading.calls.filter(call => call.startsWith("settleAnswer")), ["settleAnswer false"])
        compare(other.reading.calls.filter(call => call.startsWith("settleAnswer")), [])
    }

    // Each window has a card of its own, and the core's one speaks to all of them.
    function test_a_name_opens_the_small_card_in_its_own_window() {
        const h = make()
        const first = shown(h.open("a", "message"))
        const second = shown(h.open("b", "message"))

        const sender = findChild(second.contentItem, "senderRow")
        sender.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => findChild(second.T.Overlay.overlay, "cardName")?.visible ?? false)
        verify(!(findChild(first.T.Overlay.overlay, "cardName")?.visible ?? false))
        compare(h.personCard.calls[0].split(" ")[2], "7", "with the message's account")
        keyClick(Qt.Key_Escape)
        tryVerify(() => sender.activeFocus)
        compare(h.personCard.calls.slice(-1), ["close"])
    }

    // In the lowest window the panel scrolls: everything in it is reached with the keyboard.
    function test_another_time_is_proposed_in_its_window() {
        const h = make()
        const window = shown(h.open("a", "invitation"))
        window.width = Theme.messageWindowMinWidth
        window.height = Theme.messageWindowMinHeight
        tryCompare(window, "height", Theme.messageWindowMinHeight)
        const button = findChild(window.contentItem, "proposeButton")
        tryVerify(() => button.visible)
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(window.reading.calls.slice(-1), ["proposeTime 0"])
        h.commands.requested("propose-time")
        const overlay = window.T.Overlay.overlay
        const find = name => findChild(overlay, name)
        tryVerify(() => find("dayGrid")?.activeFocus ?? false)
        const stops = []
        for (let at = 0; at < 12 && !stops.includes("proposalConfirm"); ++at) {
            keyClick(Qt.Key_Right)
            keyClick(Qt.Key_Tab)
            const item = window.activeFocusItem
            stops.push(item.objectName)
            const top = item.mapToItem(null, 0, 0).y
            verify(top >= 0 && top + item.height <= window.height, item.objectName + " at " + top)
        }
        compare(stops, ["usualTimes", "timeField", "proposalAnswer", "fieldInput", "proposalConfirm"])
    }

    function test_closing_data() {
        return [
            { tag: "Ctrl+W", act: window => keySequence("Ctrl+W") },
            { tag: "Esc", act: window => keyClick(Qt.Key_Escape) },
            { tag: "the desktop", act: window => window.close() }
        ]
    }

    function test_closing(data) {
        const h = make()
        shown(h.open("a", "text"))
        const window = shown(h.open("b", "text"))
        data.act(window)
        tryCompare(h.rows, "count", 1)
        compare(h.rows.calls.filter(call => call.startsWith("close")), ["close b"], "asked once")
        compare(h.windows.objectAt(0).windowId, "a", "the other one stays")
    }

    function test_the_core_closes_it() {
        const h = make()
        shown(h.open("a", "text"))
        h.rows.remove(0)
        compare(h.windows.count, 0)
        compare(h.rows.calls.filter(call => call.startsWith("close")), [])
    }

    function test_open_already_it_comes_to_the_front() {
        if (Qt.platform.pluginName === "offscreen")
            ignoreWarning("This plugin does not support raise()")
        const h = make()
        const first = shown(h.open("a", "text"))
        shown(h.open("b", "text"))
        h.rows.raiseRequested("a")
        tryVerify(() => first.active)
        compare(h.rows.count, 2)
    }

    function test_its_size_is_for_the_next_one() {
        const h = make()
        const first = shown(h.open("a", "text"))
        first.width = 700
        first.height = 500
        tryVerify(() => h.rows.windowWidth === 700 && h.rows.windowHeight === 500)
        const second = shown(h.open("b", "text"))
        compare(second.width, 700)
        second.width = 800
        tryVerify(() => h.rows.windowWidth === 800)
        compare(first.width, 700, "one that is open keeps its own")
    }

    function test_a_key_is_heard_once() {
        const h = make()
        shown(h.open("a", "text"))
        shown(h.open("b", "text"))
        keySequence("Ctrl++")
        compare(h.commands.calls, ["zoom-in"], "by the window in front")
    }

    function test_moved_or_deleted_elsewhere_it_stays() {
        const h = make()
        const window = shown(h.open("a", "text"))
        window.reading.setProperty(0, "bodyState", "gone")
        verify(findChild(window.contentItem, "bodyGone").visible)
        compare(h.rows.count, 1)
    }

    function test_which_window_is_in_front() {
        const h = make()
        shown(h.open("a", "text"))
        compare(h.windows.front, "a")
        const second = shown(h.open("b", "text"))
        tryCompare(h.windows, "front", "b")
        const calls = h.rows.calls.filter(call => call.startsWith("setActive"))
        verify(calls.includes("setActive a true") && calls.includes("setActive a false"))
        second.closeRequested()
        tryVerify(() => h.windows.front !== "b")
    }

    // The menus of its commands open in it, and only in the one in front.
    function test_its_menus_are_its_own() {
        const h = make()
        const first = shown(h.open("a", "text"))
        const second = shown(h.open("b", "text"))
        const overlay = window => findChild(window.contentItem, "windowActions").item
        h.commands.requested("categories")
        verify(overlay(second).capturing)
        verify(!overlay(first).capturing)
    }

    // The palette and the list of keys open in it too, in the smallest window as well (DESIGN §3.26).
    function test_the_palette_and_the_keys_open_in_it_data() {
        return [{ tag: "palette", command: "command-palette" }, { tag: "keys", command: "shortcuts" }]
    }

    function test_the_palette_and_the_keys_open_in_it(data) {
        const h = make()
        const window = shown(h.open("a", "text"))
        window.width = window.minimumWidth
        window.height = window.minimumHeight
        h.commands.requested(data.command)
        const overlay = findChild(window.contentItem, "windowActions").item
        tryVerify(() => overlay.capturing)
        const field = window.activeFocusItem
        verify(field)
        const left = () => field.mapToItem(null, 0, 0).x
        tryVerify(() => left() >= 0 && left() + field.width <= window.width, 1000,
                  "the field is inside: " + left() + " + " + field.width + " in " + window.width)
        keyClick(Qt.Key_Escape)
        verify(!overlay.capturing && window.pane.activeFocus, "at once, not after the fade")
        verify(window.visible, "Esc closed the panel, not the window")
        h.commands.calls = []
        keySequence("Ctrl++")
        compare(h.commands.calls, ["zoom-in"], "the next key is heard")
    }

    // What was done with its message stays over it when another window is in front.
    function test_a_file_is_copied_into_a_folder() {
        const host = make()
        const window = shown(host.open("3", "plain"))
        window.reading.fileName = "offer.eml"
        host.commands.requested("copy-to-folder")
        const picker = findChild(window.contentItem, "folderPicker") ?? findChild(window, "folderPicker")
        tryVerify(() => picker.opened)
        compare(picker.parent.objectName, "copyToFolder")
        compare(picker.picker.calls[0], "open copy")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !picker.visible)
    }

    function test_what_was_done_stays_with_its_message() {
        const h = make()
        const nothing = { labels: false, junk: false, flag: "", snooze: "", categories: [] }
        h.actions.notes = Object.assign({}, nothing, { flag: "Flagged for Friday" })
        const first = shown(h.open("a", "text"))
        compare(first.pane.notes.flag, "Flagged for Friday")
        shown(h.open("b", "text"))
        h.actions.notes = nothing
        compare(first.pane.notes.flag, "Flagged for Friday")
        compare(h.windows.objectAt(1).pane.notes.flag, "")
    }

    // Reply opens in it (DESIGN §3.26).
    function test_an_answer_is_written_in_it() {
        if (Qt.platform.pluginName === "offscreen")
            ignoreWarning("This plugin does not support raise()")
        const h = make()
        const first = shown(h.open("a", "text"))
        const second = shown(h.open("b", "text"))
        h.rows.setProperty(0, "replyDraft", "7")
        h.compose.raiseRequested("7")
        tryVerify(() => first.active && first.reply)
        verify(first.reply.activeFocus)
        compare(h.made, ["7"])
        compare(second.reply, null)
        h.rows.setProperty(0, "replyDraft", "")
        tryVerify(() => !first.reply)
        tryVerify(() => first.pane.activeFocus, 1000, "the keyboard is on the message again")
    }

    // my-mail ends with its last window, so none stays, and what is written is handed over first.
    function test_quitting_closes_every_window() {
        if (Qt.platform.pluginName === "offscreen")
            ignoreWarning("This plugin does not support raise()")
        const h = make()
        const first = shown(h.open("a", "text"))
        const second = shown(h.open("b", "text"))
        h.rows.setProperty(0, "replyDraft", "7")
        h.compose.raiseRequested("7")
        tryVerify(() => first.reply)
        h.windows.closeForQuit()
        tryVerify(() => !first.visible && !second.visible)
    }

    // The desktop draws the title bar: no second one, and no frame (DESIGN §3.1).
    function test_with_the_desktop_s_title_bar() {
        Session.ownTitleBar = false
        const h = make()
        const window = shown(h.open("a", "text"))
        compare(window.flags & Qt.FramelessWindowHint, 0)
        verify(!findChild(window.contentItem, "windowTitle").visible)
        compare(window.frameWidth, 0)
        compare(window.pane.mapToItem(null, 0, 0).y, 0)
        Session.reset()
    }
}
