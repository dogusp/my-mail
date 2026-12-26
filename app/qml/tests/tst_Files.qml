import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Settings → Import and export and the steps in which mail from files is brought in (DESIGN §3.43, ARCHITECTURE §9.16).
TestCase {
    id: testCase

    name: "Files"
    width: 900
    height: 700
    visible: true
    when: windowShown

    Component {
        id: pageComponent

        Rectangle {
            property alias page: page
            property alias saving: pageSaving

            width: 480
            height: 560
            color: Theme.pane

            SettingsFiles {
                id: page

                anchors.fill: parent
                files: MailFiles
                saving: pageSaving
            }
            Core.MailSaving { id: pageSaving }
        }
    }
    Component {
        id: dialogComponent

        Window {
            id: host

            property alias dialog: dialog
            property alias signIn: signIn

            width: 900
            height: 700
            visible: true
            color: Theme.window

            Core.SignIn { id: signIn }
            FilesDialog {
                id: dialog

                files: MailFiles
                signIn: signIn
            }
        }
    }
    Component { id: spyComponent; SignalSpy {} }

    function cleanup() {
        MailFiles.show("")
        MailFiles.lists = ({})
        MailFiles.calls = []
        Session.reset()
    }

    function makePage(rows: var): var {
        MailFiles.put("rows", rows)
        const host = createTemporaryObject(pageComponent, testCase)
        waitForRendering(host)
        return host
    }

    function makeDialog(step: string, width = 900): var {
        const host = createTemporaryObject(dialogComponent, null, { width: width })
        tryVerify(() => host.visible)
        host.requestActivate()
        tryVerify(() => host.active)
        MailFiles.show(step)
        tryVerify(() => host.dialog.opened)
        MailFiles.calls = []
        return host
    }

    function part(host: var, name: string): var {
        const item = findChild(host.dialog.contentItem, name)
        verify(item, name + " exists")
        return item
    }

    function menuOf(button: var): var {
        return findChild(button, "dropDownMenu")
    }

    function spy(target: var, signalName: string): var {
        return createTemporaryObject(spyComponent, testCase, { target: target, signalName: signalName })
    }

    // Nothing is cut off at the right of the dialog.
    function fits(host: var) {
        const page = findChild(host.dialog.contentItem, "filesPage")
        const walk = (item) => {
            if (!item.visible || item.width === 0)
                return
            const right = item.mapToItem(page, item.width, 0).x
            verify(right <= page.width + 1, item + " " + item.objectName + " ends at " + right + " of " + page.width)
            if (!item.clip)
                Array.from(item.children).forEach(walk)
        }
        walk(page)
    }

    readonly property var running: ({ key: "1", name: "old-mail.pst to Work", note: "18,320 of 48,210 messages · about 2 hours left", sign: "retry", progress: 0.38,
                                      buttons: [MailFiles.button("pause", "Pause")] })

    // --- The page ------------------------------------------------------------------------------------

    function test_the_page_without_anything_before() {
        const host = makePage([])
        verify(!findChild(host, "filesHeading").visible)
        verify(MailFiles.calls.includes("refresh"))
        const choose = findChild(host, "chooseFiles")
        choose.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(MailFiles, "calls", ["refresh", "act files"])
        keyClick(Qt.Key_Tab)
        verify(findChild(host, "chooseFolder").activeFocus)
        keyClick(Qt.Key_Space)
        compare(MailFiles.calls, ["refresh", "act files", "act folder"])
    }

    function test_the_palette_leads_to_the_box() {
        const host = makePage([])
        verify(!host.page.reveal("elsewhere"))
        verify(host.page.reveal("bring-in"))
        verify(findChild(host, "chooseFiles").activeFocus)
    }

    function test_rows_say_how_they_stand() {
        const host = makePage([running, { key: "2", name: "letters.mbox to Personal", note: "24 December · 312 messages, 3 didn't come in",
                                          sign: "warning", buttons: [MailFiles.button("show", "Show")] }])
        verify(findChild(host, "filesHeading").visible)
        const bar = findChild(host, "filesProgress0")
        verify(bar.visible)
        fuzzyCompare(bar.value, 0.38, 0.001)
        verify(!findChild(host, "filesProgress1").visible)
        compare([findChild(host, "filesRowNote0").text, findChild(host, "filesRowSign0").glyph], [running.note, "retry"])
        compare(findChild(host, "filesRowSign1").glyph, "warning")
        const pause = findChild(host, "filesAct-pause")
        compare(pause.Accessible.name, "Pause, old-mail.pst to Work")
        mouseClick(pause)
        compare(MailFiles.calls.slice(-1), ["actOn 1 pause"])
    }

    function test_the_keyboard_stays_with_a_row_that_changes() {
        const host = makePage([running])
        findChild(host, "filesAct-pause").forceActiveFocus(Qt.TabFocusReason)
        MailFiles.put("rows", [Object.assign({}, running, { note: "Paused · 18,320 of 48,210 messages",
                                                            buttons: [MailFiles.button("go-on", "Go on"), MailFiles.button("stop", "Stop here")] })])
        const goOn = findChild(host, "filesAct-go-on")
        verify(goOn.activeFocus, "the button in its place")
        // Without a button left, it goes to the box and is not lost.
        MailFiles.put("rows", [Object.assign({}, running, { buttons: [] })])
        tryVerify(() => findChild(host, "chooseFiles").activeFocus)
    }

    // The button with the keyboard went, and the row's first one has it: a quick second press was not meant for that.
    function test_a_quick_second_press_does_nothing_to_a_row_that_changed() {
        const host = makePage([Object.assign({}, running, { buttons: [MailFiles.button("go-on", "Go on"), MailFiles.button("stop", "Stop here")] })])
        findChild(host, "filesAct-stop").forceActiveFocus(Qt.TabFocusReason)
        MailFiles.put("rows", [Object.assign({}, running, { buttons: [MailFiles.button("show", "Show")] })])
        const show = findChild(host, "filesAct-show")
        tryVerify(() => show.activeFocus)
        const before = MailFiles.calls.length
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(show.hold.gap + 20)
        compare(MailFiles.calls.length, before)
        keyClick(Qt.Key_Return)
        tryVerify(() => MailFiles.calls.length === before + 1)
        compare(MailFiles.calls.slice(-1), ["actOn 1 show"])
    }

    // --- The steps -----------------------------------------------------------------------------------

    function test_every_step_opens_and_closes_data() {
        const steps = ["looking", "password", "labels", "what", "where", "things", "events", "asking", "not-allowed", "company", "result", "refused"]
        const at = (width) => steps.map(step => ({ tag: step + " " + width, step: step, width: width }))
        return at(900).concat(at(500))
    }

    function test_every_step_opens_and_closes(data) {
        const host = makeDialog(data.step, data.width)
        const said = spy(host.dialog, "announced")
        verify(host.dialog.width <= host.width - 2 * Theme.dialogMarginNarrow)
        verify(host.dialog.height <= Theme.importDialogMost || data.step === "asking")
        if (data.step !== "asking") {
            compare(part(host, "filesTitle").text, MailFiles.title)
            fits(host)
        }
        verify(host.activeFocusItem && host.activeFocusItem !== host.contentItem, "the keyboard is in it")
        host.dialog.say()
        compare(said.count, data.step === "asking" ? 0 : 1)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !host.dialog.visible)
        compare(MailFiles.calls, ["close"])
    }

    // In a low window the words scroll from the buttons under them, which stay.
    function scrollsFrom(host: var, page: var, button: var) {
        host.height = 300
        tryVerify(() => page.height > 0 && page.contentHeight > page.height)
        button.forceActiveFocus(Qt.TabFocusReason)
        verify(button.activeFocus)
        keyClick(Qt.Key_End)
        compare(page.contentY, page.contentHeight - page.height)
        keyClick(Qt.Key_Home)
        compare(page.contentY, 0)
        keyClick(Qt.Key_Down)
        verify(page.contentY > 0)
        verify(button.activeFocus)
    }

    function test_a_low_window_scrolls_from_its_buttons() {
        const host = makeDialog("result")
        scrollsFrom(host, part(host, "filesPage"), part(host, "files-open-folder"))
    }

    function test_saving_scrolls_from_its_buttons() {
        const host = makeSaving("what")
        scrollsFrom(host, part(host, "savePage"), part(host, "save-continue"))
    }

    function test_it_closes_when_the_core_says_so() {
        const host = makeDialog("looking")
        MailFiles.show("")
        tryVerify(() => !host.dialog.visible)
        compare(MailFiles.calls, [], "nothing to give up")
    }

    function test_the_keyboard_follows_from_step_to_step() {
        const host = makeDialog("looking")
        compare(host.activeFocusItem.objectName, "files-close")
        MailFiles.show("what")
        tryVerify(() => host.activeFocusItem?.objectName === "filesFolder0")
        MailFiles.show("labels")
        tryVerify(() => host.activeFocusItem?.objectName === "filesLabel0")
        MailFiles.show("where")
        tryVerify(() => host.activeFocusItem === part(host, "filesAccount"))
        MailFiles.show("result")
        tryVerify(() => host.activeFocusItem === part(host, "files-open-folder"))
    }

    // It was closed with the keyboard on the account, and opens again with another step.
    function test_the_next_opening_forgets_where_the_keyboard_was() {
        const host = makeDialog("where")
        tryVerify(() => host.activeFocusItem === part(host, "filesAccount"))
        MailFiles.show("")
        tryVerify(() => !host.dialog.visible)
        MailFiles.show("result")
        tryVerify(() => host.activeFocusItem === part(host, "files-open-folder"))
        wait(400)
        verify(host.activeFocusItem === part(host, "files-open-folder"), "it stays there")
    }

    function test_the_next_saving_forgets_where_the_keyboard_was() {
        const host = makeSaving("what")
        tryVerify(() => host.activeFocusItem === part(host, "saveAccount"))
        host.saving.show("")
        tryVerify(() => !host.dialog.visible)
        host.saving.show("as")
        tryVerify(() => part(host, "saveKinds").activeFocus)
    }

    // A step that comes while the dialog fades away opens it again, and nobody is told that it was closed.
    function test_a_step_that_comes_while_the_dialog_fades_away() {
        const host = makeSaving("what")
        host.saving.show("")
        tryVerify(() => host.dialog.keeper.leaving)
        host.saving.show("as")
        wait(2 * Theme.fadeNormal + 50)
        verify(host.dialog.opened && !host.dialog.keeper.leaving)
        verify(part(host, "saveKinds").activeFocus)
        verify(!host.saving.calls.some(call => call.includes("close")))

        const files = makeDialog("what")
        MailFiles.show("")
        tryVerify(() => files.dialog.keeper.leaving)
        MailFiles.show("result")
        wait(2 * Theme.fadeNormal + 50)
        verify(files.dialog.opened && !files.dialog.keeper.leaving)
        verify(part(files, "files-open-folder").activeFocus)
        verify(!MailFiles.calls.includes("close"))
    }

    // Tab right after a step appears isn't taken back at the end of the fade.
    function test_the_keyboard_is_there_during_the_fade() {
        const host = createTemporaryObject(dialogComponent, null)
        tryVerify(() => host.visible)
        host.requestActivate()
        tryVerify(() => host.active)
        MailFiles.show("what")
        tryVerify(() => findChild(host.dialog.contentItem, "filesFolder0")?.activeFocus)
        verify(!host.dialog.opened, "it is still fading in")
        keyClick(Qt.Key_Tab)
        const next = findChild(host.dialog.contentItem, "files-continue")
        verify(next.activeFocus)
        tryVerify(() => host.dialog.opened)
        wait(50)
        verify(next.activeFocus)
    }

    function test_a_password_is_given_and_forgotten() {
        const host = makeDialog("password")
        const field = part(host, "filesPassword")
        verify(field.input.activeFocus)
        for (const letter of "abc")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        compare(MailFiles.calls, ["unlock abc"])
        compare(field.text, "")
        MailFiles.problem = "That isn't the password of this file."
        compare(field.problem, MailFiles.problem)
        verify(field.input.activeFocus)
        keyClick("d")
        mouseClick(part(host, "files-continue"))
        compare(MailFiles.calls, ["unlock abc", "unlock d"])
    }

    function test_the_folders_with_the_keys() {
        const host = makeDialog("what")
        const list = part(host, "filesFolders")
        compare(list.count, 8)
        const first = part(host, "filesFolder0")
        compare([first.Accessible.role, first.Accessible.checkStateMixed, first.Accessible.checked], [Accessible.CheckBox, true, false])
        compare(first.Accessible.name, "Inbox, 21,870 messages")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Space)
        verify(part(host, "filesFolder2").Accessible.checked)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Home)
        keyClick(Qt.Key_Up)
        compare(list.currentIndex, 0)
        compare(MailFiles.calls, ["want 2", "want 7"])
        keyClick("d")
        compare(list.currentIndex, 4)
        // One stop: Tab goes on to the buttons.
        keyClick(Qt.Key_Tab)
        compare(host.activeFocusItem.objectName, "files-continue")
        keyClick(Qt.Key_Backtab)
        compare(host.activeFocusItem.objectName, "filesFolder4")
        mouseClick(part(host, "filesFolder1"))
        compare(MailFiles.calls.slice(-1), ["want 1"])
        verify(part(host, "filesFolder1").activeFocus)
    }

    function test_a_label_means_something_else() {
        const host = makeDialog("labels")
        const row = part(host, "filesLabel0")
        compare(row.Accessible.name, "Bin, 326 messages. Deleted mail.")
        const meaning = part(host, "filesMeaning0")
        compare(meaning.text, "Deleted mail")
        keyClick(Qt.Key_Return)
        tryVerify(() => menuOf(meaning).opened)
        keyClick(Qt.Key_Home)
        keyClick(Qt.Key_Return)
        tryVerify(() => !menuOf(meaning).visible)
        compare(MailFiles.calls, ["mean 0 0"])
        compare(meaning.text, "Ordinary folder")
        keyClick("b")
        keyClick("r")
        compare(part(host, "filesLabels").currentIndex, 3)
        keyClick(Qt.Key_Down, Qt.AltModifier)
        tryVerify(() => menuOf(part(host, "filesMeaning3")).opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menuOf(part(host, "filesMeaning3")).visible)
        verify(host.dialog.visible, "Esc closes the menu only")
    }

    function test_large_text_puts_the_meaning_below() {
        Session.textScale = 1.5
        const host = makeDialog("labels", 500)
        const row = part(host, "filesLabel1")
        const meaning = part(host, "filesMeaning1")
        verify(row.stacked)
        verify(meaning.y > row.height / 3)
        fits(host)
    }

    function test_where_to() {
        const host = makeDialog("where")
        const account = part(host, "filesAccount")
        verify(account.activeFocus)
        keyClick(Qt.Key_Return)
        tryVerify(() => menuOf(account).opened)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Tab)
        const folder = part(host, "filesFolder")
        verify(folder.activeFocus)
        compare(folder.text, "Imported from old-mail")
        compare(MailFiles.calls, ["selectAccount 1"])
        const fewer = findChild(part(host, "filesNote0"), "filesNoteAct")
        mouseClick(fewer)
        compare(MailFiles.calls.slice(-1), ["act back"])
        MailFiles.problem = "Your organisation doesn't allow bringing in old mail"
        verify(part(host, "filesProblem").visible && account.invalid)
        MailFiles.isStarting = true
        verify(!account.enabled && !folder.enabled)
    }

    function test_events_and_contacts_have_their_places() {
        const host = makeDialog("things")
        compare([0, 1, 2].map(at => part(host, "filesGoes" + at).sign), ["folder", "calendar", "people"])
        compare(part(host, "filesGoes1").Accessible.name, "Events into a new calendar of that name")
        verify(part(host, "filesFolder").visible)
        // Without mail no folder is chosen.
        MailFiles.show("events")
        tryVerify(() => !part(host, "filesFolder").visible)
        const back = part(host, "filesBack")
        waitForRendering(back)
        mouseClick(back)
        compare(MailFiles.calls, ["act back"])
        MailFiles.isStarting = true
        verify(!back.enabled)
    }

    // A short list ends with its card; a long one scrolls in it.
    function test_a_list_is_as_high_as_it_needs() {
        const host = makeDialog("what")
        const list = part(host, "filesFolders")
        const card = part(host, "filesFolderCard")
        tryVerify(() => card.height > 0 && list.contentHeight <= list.height, 1000, list.contentHeight + " in " + list.height)
        verify(card.height <= list.contentHeight + 2 * Theme.space6 + 1)
        const under = part(host, "filesUnder0")
        verify(under.mapToItem(card, 0, 0).y >= card.height)
        verify(part(host, "filesUnder1").visible)
        MailFiles.put("folders", Array.from({ length: 30 }, (_, at) => ({ name: "Folder " + at, note: "1", sign: "folder", spoken: "Folder " + at })))
        tryVerify(() => list.contentHeight > list.height)
        fits(host)
        verify(under.mapToItem(host.contentItem, 0, 0).y < part(host, "filesFoot").mapToItem(host.contentItem, 0, 0).y, "the words stay in sight")
        list.positionViewAtEnd()
        waitForRendering(list)
    }

    function test_a_decision_stands_in_a_box() {
        const host = makePage([{ key: "1", name: "old-mail.pst has changed", note: "Another program wrote into it.", sign: "warning", boxed: true,
                                 buttons: [MailFiles.button("look-again", "Look through it again"), MailFiles.button("stop", "Stop here", false, true, true)] }])
        const words = findChild(host, "filesRowNote0")
        const stop = findChild(host, "filesAct-stop")
        verify(stop.mapToItem(words, 0, 0).y >= words.height, "the buttons are under the words")
        compare(stop.variant, Button.Link)
        compare(findChild(host, "filesAct-look-again").variant, Button.Secondary)
        mouseClick(stop)
        compare(MailFiles.calls.slice(-1), ["actOn 1 stop"])
    }

    // --- Saving --------------------------------------------------------------------------------------

    Component {
        id: saveComponent

        Window {
            id: saveHost

            property alias saving: saving
            property alias dialog: saveDialog

            width: 900
            height: 700
            visible: true
            color: Theme.window

            Core.MailSaving { id: saving }
            SaveFilesDialog {
                id: saveDialog

                saving: saving
            }
        }
    }

    function makeSaving(step: string, width = 900): var {
        const host = createTemporaryObject(saveComponent, null, { width: width })
        tryVerify(() => host.visible)
        host.requestActivate()
        tryVerify(() => host.active)
        host.saving.show(step)
        tryVerify(() => host.dialog.opened)
        return host
    }

    function test_saving_has_its_own_box() {
        const host = makePage([])
        compare(findChild(host, "saveAsFiles").title, "Save mail, calendars and contacts as files")
        compare(findChild(host, "saveFiles").text, "Save…")
        mouseClick(findChild(host, "saveFiles"))
        compare(host.saving.calls, ["act save"])
    }

    function test_the_palette_leads_to_the_boxes() {
        const host = makePage([])
        verify(host.page.reveal("save-mail"))
        verify(findChild(host, "saveFiles").activeFocus)
        verify(host.page.reveal("bring-in"))
        verify(findChild(host, "chooseFiles").activeFocus)
        verify(!host.page.reveal("something"))
    }

    function test_what_was_saved_stands_among_the_rows() {
        const button = MailFiles.button
        const host = makePage([{ key: "saved-1", name: "Personal, saved to a folder", note: "2 November · 9,871 messages, 3 couldn't be saved", sign: "warning",
                                 boxed: false, progress: -1, buttons: [button("show", "Show")] }])
        mouseClick(findChild(host, "filesAct-show"))
        compare(MailFiles.calls.slice(-1), ["actOn saved-1 show"])
    }

    function test_saving_with_the_keyboard_data() {
        return [{ tag: "wide", width: 900, scale: 1 }, { tag: "narrow", width: 500, scale: 1 }, { tag: "large", width: 500, scale: 1.5 }]
    }

    function test_saving_with_the_keyboard(data) {
        Session.textScale = data.scale
        const host = makeSaving("what", data.width)
        const said = spy(host.dialog, "announced")
        compare(part(host, "saveTitle").text, "Save as files")
        compare(host.activeFocusItem, part(host, "saveAccount"))
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Space)
        compare(host.saving.calls, ["want 0"])
        keyClick(Qt.Key_Tab)
        compare(host.activeFocusItem.Accessible.name, "From: The beginning")
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Tab)
        compare(host.activeFocusItem.objectName, "save-continue")
        keyClick(Qt.Key_Return)
        tryCompare(host.saving, "step", "as")
        const kinds = part(host, "saveKinds")
        tryVerify(() => kinds.activeFocus)
        compare(said.count, 1)
        keyClick(Qt.Key_Down)
        compare(host.saving.kind, 1)
        compare(part(host, "savePlace").Accessible.name, "Save in Documents / Mail 2026")
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Return)
        tryVerify(() => host.saving.calls.includes("act choose"))
        mouseClick(part(host, "saveBack"))
        tryVerify(() => host.activeFocusItem === part(host, "saveAccount"))
        keyClick(Qt.Key_Escape)
        tryVerify(() => !host.dialog.visible)
        compare(host.saving.calls.slice(-1), ["act close"])
    }

    function test_calendars_and_contacts_stand_below_the_folders() {
        const host = makeSaving("what")
        const list = part(host, "filesFolders")
        compare(list.count, 7)
        list.forceActiveFocus(Qt.TabFocusReason)
        // Typing goes to them as to a folder.
        keyClick(Qt.Key_R)
        compare(list.currentIndex, 5)
        const rowing = part(host, "filesFolder5")
        compare(rowing.Accessible.name, "Rowing, Calendar")
        verify(rowing.Accessible.checked)
        keyClick(Qt.Key_Space)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Return)
        compare(host.saving.calls, ["want 5", "want 6"])
        compare(part(host, "saveUnder1").text, "Each calendar becomes one .ics file, the contacts one .vcf file. How mail is saved comes next.")
        compare(part(host, "saveNote0").note.text, "Drafts that are only on this computer aren't saved.")
    }

    function test_without_mail_only_the_place_is_asked_for() {
        const host = makeSaving("what")
        host.saving.hasMail = false
        const said = spy(host.dialog, "announced")
        part(host, "save-continue").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(host.saving, "step", "as")
        verify(!part(host, "saveKinds").visible)
        compare(part(host, "saveTitle").text, "Save as files")
        tryVerify(() => part(host, "savePlaceChoose").activeFocus)
        compare(said.signalArguments[0][0], "Save as files")
        compare(part(host, "save-save").text, "Save")
        // Back, and with a folder it is asked again.
        mouseClick(part(host, "saveBack"))
        tryVerify(() => host.activeFocusItem === part(host, "saveAccount"))
        host.saving.hasMail = true
        host.saving.show("as")
        tryVerify(() => part(host, "saveKinds").activeFocus)
        compare(part(host, "saveTitle").text, "As what?")
    }

    function test_the_days_are_chosen_in_the_month() {
        const host = makeSaving("what")
        const first = part(host, "save-first")
        first.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => menuOf(first).opened)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Return)
        const days = host.dialog.dayPopup
        tryVerify(() => days.opened)
        compare(host.saving.day.end, "first")
        keyClick(Qt.Key_Return)
        tryVerify(() => !days.visible)
        verify(host.saving.firstIsDay)
        tryVerify(() => first.activeFocus, 1000, "the keyboard is where it was")
        keyClick(Qt.Key_Return)
        tryVerify(() => menuOf(first).opened)
        keyClick(Qt.Key_Home)
        keyClick(Qt.Key_Return)
        tryVerify(() => host.saving.calls.includes("clearDay first"))
    }

    function test_too_little_room_leads_to_another_folder() {
        const host = makeSaving("as")
        host.saving.noRoom()
        verify(!part(host, "save-save").enabled)
        const other = findChild(part(host, "saveNote0"), "filesNoteAct")
        compare(other.text, "Choose another folder…")
        mouseClick(other)
        compare(host.saving.calls, ["act choose"])
    }

    function test_the_browser_is_waited_for_in_the_dialog() {
        const host = makeDialog("where")
        host.signIn.state = "waiting"
        MailFiles.show("asking")
        tryVerify(() => host.dialog.browserCard.visible)
        verify(!part(host, "filesPage").visible)
        compare(host.dialog.preferredWidth, Theme.signInCardWidth)
    }

    function test_the_way_when_imap_is_off() {
        let host = makeDialog("not-allowed")
        compare(host.activeFocusItem, part(host, "filesStep0").button)
        keyClick(Qt.Key_Return)
        tryCompare(MailFiles, "calls", ["act open-page"])
        mouseClick(part(host, "files-start"))
        compare(MailFiles.calls, ["act open-page", "act start"])
        verify(!part(host, "filesMessage").visible)
        MailFiles.show("company")
        tryVerify(() => part(host, "filesMessage").visible)
        const copy = part(host, "files-copy")
        waitForRendering(copy)
        mouseClick(copy)
        compare(copy.text, "Copied")
        verify(MailFiles.calls.includes("act copy"))
    }

    function test_the_result_and_taking_it_out() {
        const host = makeDialog("result")
        compare(part(host, "filesLine1").Accessible.name, "my-mail isn't sure whether 5 messages arrived. Keep your file until you have looked.")
        compare(part(host, "filesLoss1").Accessible.role, Accessible.Heading)
        MailFiles.put("losses", MailFiles.lists.losses.concat([{ name: "Sent · is in twice" }]))
        tryVerify(() => MailFiles.calls.includes("moreLosses"), 1000, "its end is in sight")
        const list = part(host, "filesLosses")
        list.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_End)
        compare(list.currentIndex, 3)
        keyClick(Qt.Key_PageUp)
        compare(list.currentIndex, 0)
        const remove = findChild(part(host, "filesNote0"), "filesNoteAct")
        remove.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const question = host.dialog.confirm
        tryVerify(() => question.opened)
        compare(question.message, MailFiles.question)
        // Enter keeps them: nothing brings them back.
        keyClick(Qt.Key_Return)
        tryVerify(() => !question.visible)
        compare(MailFiles.calls.slice(-1), ["answer false"])
        verify(host.dialog.visible)
        MailFiles.act("remove")
        tryVerify(() => question.opened)
        question.confirmed()
        compare(MailFiles.calls.slice(-1), ["answer true"])
        tryVerify(() => !question.visible && !host.dialog.visible)
        verify(!MailFiles.calls.includes("answer false", MailFiles.calls.indexOf("answer true")))
    }
}
