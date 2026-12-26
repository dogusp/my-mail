import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Settings → Encryption, the steps for a key and looking for somebody's (DESIGN §3.40, §3.41), driven through the stand-in
// core objects (ARCHITECTURE §9.18).
TestCase {
    id: testCase

    name: "Keys"
    width: 960
    height: 720
    visible: true
    when: windowShown

    Component {
        id: harness

        Rectangle {
            property alias keys: keys
            property alias search: search
            property alias page: page
            property alias dialog: dialog
            property alias finder: finder
            property alias start: start

            width: testCase.width
            height: testCase.height
            color: Theme.pane

            Core.KeyPage { id: keys }
            Core.KeySearch { id: search }

            SettingsEncryption {
                id: page

                width: parent.width
                height: parent.height - 60
                keys: keys
            }
            Button {
                id: start

                y: parent.height - 50
                text: "Start"
            }
            KeyDialog {
                id: dialog

                keys: keys
            }
            KeyFind {
                id: finder

                search: search
            }
        }
    }

    SignalSpy {
        id: said

        signalName: "announced"
    }

    function cleanup() {
        said.target = null
        said.clear()
        Session.reset()
    }

    function make(): var {
        const h = createTemporaryObject(harness, testCase)
        waitForPolish(h)
        return h
    }

    // Opens at a step, as the core does.
    function at(step: string, keyboard: bool): var {
        const h = make()
        h.start.forceActiveFocus(keyboard ? Qt.TabFocusReason : Qt.MouseFocusReason)
        h.keys.show(step)
        tryVerify(() => h.dialog.opened)
        waitForPolish(h)
        return h
    }

    function part(h: var, name: string): var {
        const item = findChild(h.dialog.contentItem, name)
        verify(item, name)
        return item
    }

    function visibleAll(root: var, name: string): var {
        return findAll(root, name).filter(item => item.visible)
    }

    function findAll(item: var, name: string): var {
        let found = item.objectName === name ? [item] : []
        for (const child of item.children)
            found = found.concat(findAll(child, name))
        return found
    }

    function type(field: var, text: string) {
        field.input.forceActiveFocus()
        field.text = text
    }

    // Once everything stands where it belongs.
    function click(item: var) {
        verify(waitForPolish(testCase.Window.window))
        mouseClick(item)
    }

    function last(h: var): string {
        return h.keys.calls[h.keys.calls.length - 1]
    }

    function test_the_page_has_a_row_for_each_account() {
        const h = make()
        compare(h.keys.calls, ["open"])
        const rows = findAll(h.page.contentItem, "encryptionAccount")
        compare(rows.map(row => row.name), ["Work", "Personal", "Club"])
        compare(rows.map(row => row.iconName), ["lock", "key", "minus"])
        const buttons = findAll(h.page.contentItem, "encryptionAct")
        compare(buttons.map(button => button.text), ["Manage", "Manage", "Set up…"])
        compare(buttons[2].Accessible.name, "Set up…, Club")
        buttons[2].forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(last(h), "act 2")
        tryVerify(() => h.dialog.opened)
        compare(h.dialog.title, "What it can't do")
        compare(findAll(h.dialog.contentItem, "keyLimit").length, 9)
        compare(findAll(h.dialog.contentItem, "keyLimit")[1].text, "Hide blind copies from your own mail server. The copy in your Sent "
                + "folder can name them too.")
        compare(findAll(h.dialog.contentItem, "keyLimit")[7].text, "What you wrote before you switched Encrypt on may stay on this "
                + "computer's disk for a while, though my-mail deletes it.")
        compare(findAll(h.dialog.contentItem, "keyLimit")[8].text, "Mails about meetings, such as invitations and answers, can't be encrypted.")
        verify(part(h, "keyContinue").visualFocus, "opened from the keyboard")
        // The key is here meanwhile: its row changes, and the button stays the one the keyboard was on.
        h.keys.rows = h.keys.rows.map(row => Object.assign({}, row, { action: "Manage" }))
        compare(buttons[2].text, "Manage")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
        compare(h.keys.step, "")
        verify(buttons[2].visualFocus, "the keyboard is back where it was")
        h.keys.rows = [Object.assign({}, h.keys.rows[0], { warning: "Ended on 1 December", text: "" })]
        const row = findAll(h.page.contentItem, "encryptionAccount")[0]
        verify(findChild(row, "settingWarning").visible)
        verify(!findChild(row, "settingNote").visible)
    }

    function test_when_the_passphrase_is_asked_for() {
        const h = make()
        const choice = findChild(h.page, "askPassphrase")
        compare(choice.text, "Never")
        choice.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => choice.open)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => !choice.open)
        verify(last(h).startsWith("setAskWhen "))
    }

    function test_what_counts_for_every_mail_that_is_written() {
        const h = make()
        const sign = findChild(h.page, "signAll")
        verify(h.page.show("sign-mail"))
        verify(sign.activeFocus && !sign.on, "off at first")
        verify(findChild(sign.parent.parent.parent, "settingNote").text.includes("signature.asc"))
        keyClick(Qt.Key_Space)
        compare(last(h), "setSignsAll true")
        verify(sign.on)
        const offer = findChild(h.page, "offerEncryption")
        verify(h.page.show("offer-encryption"))
        verify(offer.activeFocus && offer.on, "on at first")
        keyClick(Qt.Key_Space)
        compare(last(h), "setOffersEncryption false")
        verify(!offer.on)
        // They are only settings: whatever doesn't work here, they can be changed.
        h.keys.canWork = false
        verify(sign.enabled && offer.enabled)
    }

    function test_finding_encrypted_mail_by_its_text_shows_its_price() {
        const h = make()
        const choice = findChild(h.page, "findInside")
        verify(h.page.show("find-inside"))
        const row = choice.parent.parent.parent
        const note = findChild(row, "settingNote")
        const problem = findChild(row, "settingProblem")
        verify(!choice.on, "off at first")
        verify(note.text.startsWith("Off: "))
        verify(!problem.visible)
        verify(choice.activeFocus)
        keyClick(Qt.Key_Space)
        compare(last(h), "findInside true")
        verify(choice.on)
        verify(note.text.includes("Whoever can open your files on this computer could then read them."))
        keyClick(Qt.Key_Space)
        compare(last(h), "findInside false")
        compare(note.text, "Deleting the kept text…")
        verify(!choice.on && choice.enabled && choice.activeFocus, "the keyboard stays")
        const calls = h.keys.calls.length
        keyClick(Qt.Key_Space)
        compare(h.keys.calls.length, calls, "nothing more until it is done")
        h.keys.inside = h.keys.found("Not all of the kept text could be deleted, so this is still on. The disk may be full. Try again.")
        verify(choice.on)
        verify(problem.visible)
        h.keys.inside = h.keys.outside("")
        verify(!choice.on && !problem.visible)
        // Nothing about keys can be done here; what was kept can still be deleted.
        h.keys.canWork = false
        verify(choice.enabled)
    }

    function test_without_encryption_the_page_says_so() {
        const h = make()
        const trouble = findChild(h.page, "encryptionTrouble")
        verify(!trouble.visible)
        h.keys.canWork = false
        h.keys.failure = "The part of my-mail that opens, signs and encrypts messages couldn't start."
        h.keys.failureDetails = "seccomp: ENOSYS"
        verify(trouble.visible)
        const buttons = findAll(h.page.contentItem, "encryptionAct")
        verify(buttons[0].enabled, "what is here can be seen")
        verify(!buttons[2].enabled)
        const box = findChild(h.page, "encryptionDetailsBox")
        verify(!box.visible)
        waitForPolish(h)
        click(findChild(h.page, "encryptionDetails"))
        verify(box.visible)
        box.copyRequested()
        compare(last(h), "copyDetails")
        click(findChild(h.page, "encryptionRetry"))
        compare(last(h), "open")
    }

    function test_a_way_is_chosen_with_the_arrows() {
        const h = at("start", true)
        const ways = part(h, "keyWays")
        verify(ways.visualFocus)
        compare(ways.currentIndex, 0)
        keyClick(Qt.Key_Down)
        compare(ways.currentIndex, 1)
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Return)
        compare(last(h), "begin true")
        compare(part(h, "keyWait").visible, true)
        verify(!part(h, "keyContinue").enabled)
        h.keys.busy = false
        const cards = findAll(h.dialog.contentItem, "keyWay")
        compare(cards.length, 2)
        verify(Qt.colorEqual(cards[0].color, Theme.selection))
        compare(cards[1].Accessible.name, "I have a key or certificate")
        verify(cards[1].Accessible.description.length > 0)
        click(cards[1])
        click(part(h, "keyContinue"))
        compare(last(h), "begin false")
    }

    function test_a_backup_wants_the_same_passphrase_twice() {
        const h = at("backup", false)
        const first = part(h, "keyPassphrase")
        const again = part(h, "keyAgain")
        const save = part(h, "keyContinue")
        compare(save.text, "Save the backup…")
        verify(first.input.activeFocus)
        compare(first.input.echoMode, TextInput.Password)
        verify(first.input.Accessible.passwordEdit)
        verify(!save.enabled)
        type(first, "otter lamp quarry")
        type(again, "otter lamp")
        verify(!save.enabled, "they differ")
        type(again, "otter lamp quarry")
        verify(save.enabled)
        keyClick(Qt.Key_Return)
        compare(last(h), "takePassphrase true")
        compare(part(h, "keyAdvice").visible, true)
        click(part(h, "keyLater"))
        compare(h.keys.step, "ready")
    }

    function test_a_step_that_comes_while_the_last_fades_away() {
        const h = at("remove", true)
        h.keys.step = ""
        tryVerify(() => h.dialog.keeper.leaving)
        verify(h.start.visualFocus)
        h.keys.show("limits")
        tryVerify(() => h.dialog.opened && !h.dialog.keeper.leaving)
        // Longer than the fade.
        wait(2 * Theme.fadeNormal + 50)
        verify(h.dialog.opened)
        compare(h.keys.step, "limits")
        verify(part(h, "keyContinue").visualFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
        verify(h.start.visualFocus)
    }

    // Asked for at the very end of the fade, before the dialog follows: the end of the fade was the last step's.
    function test_a_step_that_comes_as_the_last_has_faded_away() {
        const h = at("remove", true)
        const next = () => {
            if (!h.dialog.visible)
                h.keys.show("limits")
        }
        h.dialog.visibleChanged.connect(next)
        h.keys.step = ""
        tryVerify(() => h.keys.step === "limits")
        h.dialog.visibleChanged.disconnect(next)
        tryVerify(() => h.dialog.opened)
        verify(!h.keys.calls.includes("close"))
    }

    // The same once more while it fades away.
    function test_the_same_step_again_while_it_fades_away() {
        const h = at("limits", true)
        keyClick(Qt.Key_Escape)
        verify(h.dialog.keeper.leaving)
        h.keys.show("limits")
        wait(2 * Theme.fadeNormal + 50)
        verify(h.dialog.opened)
        verify(!h.keys.calls.includes("close"))
    }

    function test_the_keyboard_stays_on_a_line_that_changes() {
        const h = at("manage", true)
        const action = visibleAll(h.dialog.contentItem, "keyRowAction")[1]
        action.forceActiveFocus(Qt.TabFocusReason)
        h.keys.lines = h.keys.lines.map(line => Object.assign({}, line, { text: "Saved on 4 December 2026" }))
        verify(action.visualFocus)
    }

    function test_the_focus_ring_of_a_field_is_whole() {
        const h = at("backup", true)
        verify(waitForPolish(testCase.Window.window))
        const page = part(h, "keyPage")
        const field = part(h, "keyPassphrase")
        const ring = Theme.focusRingWidth + Theme.focusRingOffset
        const left = field.mapToItem(page, 0, 0).x
        verify(left >= ring, "left " + left)
        verify(left + field.width + ring <= page.width)
    }

    function test_an_easy_passphrase_is_said_when_the_field_is_left() {
        const h = at("backup", false)
        const first = part(h, "keyPassphrase")
        const again = part(h, "keyAgain")
        type(first, "123456789012")
        verify(!first.invalid, "never while one types")
        again.input.forceActiveFocus()
        verify(first.invalid)
        verify(!part(h, "keyAdvice").visible, "it gives way")
        compare(first.input.Accessible.description, first.problem)
        type(again, "123456789012")
        click(part(h, "keyContinue"))
        verify(first.input.activeFocus, "the keyboard goes to the field")
        type(first, "1234567890123")
        verify(!first.invalid, "it goes as soon as it no longer holds")
    }

    function test_a_file_asks_for_its_password() {
        const h = at("file", false)
        const password = part(h, "keyFilePassword")
        verify(password.input.activeFocus)
        verify(!part(h, "keyOpenFile").enabled)
        verify(!part(h, "keyOtherFile").visible)
        type(password, "wrong")
        keyClick(Qt.Key_Return)
        compare(password.problem, "That isn't the password of this file.")
        type(password, "right")
        click(part(h, "keyOpenFile"))
        compare(h.keys.step, "ready")
    }

    function test_a_file_that_cannot_be_used() {
        const h = at("file", false)
        h.keys.needsPassword = false
        h.keys.message = ""
        h.keys.problem = "This file has no key in it."
        verify(part(h, "keyProblem").visible)
        verify(!part(h, "keyFilePassword").visible)
        const other = part(h, "keyOtherFile")
        tryVerify(() => other.activeFocus)
        click(other)
        compare(last(h), "chooseFile")
        click(part(h, "keyCancel"))
        tryVerify(() => !h.dialog.visible)
    }

    function test_the_public_list_only_when_it_is_ticked() {
        const h = at("ready", false)
        compare(part(h, "keySaved").text, "Backup saved as alex-club-key.asc")
        const along = part(h, "keyAlongBox")
        const list = part(h, "keyListBox")
        compare(along.value, CheckMark.On)
        compare(list.value, CheckMark.Off)
        click(along)
        compare(last(h), "setGoesAlong false")
        click(list)
        compare(list.value, CheckMark.On)
        verify(list.Accessible.description.startsWith("keys.openpgp.org"))
        click(part(h, "keyDone"))
        compare(last(h), "finish true")
        tryVerify(() => !h.dialog.visible)
        const other = at("ready", true)
        verify(part(other, "keyDone").visualFocus)
        keyClick(Qt.Key_Space)
        compare(last(other), "finish false")
    }

    function test_what_a_file_left_out() {
        const h = at("ready", false)
        h.keys.lines = [h.keys.line("", "1 key was left out", "It is damaged. Keep the old file.", "")]
        const notes = findAll(h.dialog.contentItem, "keyLeftOut")
        compare(notes.length, 1)
        compare(notes[0].Accessible.name, "1 key was left out. It is damaged. Keep the old file.")
    }

    function test_ones_own_key() {
        const h = at("manage", true)
        verify(part(h, "keyClose").visualFocus)
        const actions = findAll(h.dialog.contentItem, "keyRowAction")
        compare(actions.map(action => action.text), ["Show the key", "Save again…", "Change", "Show"])
        compare(actions[1].Accessible.name, "Save again…, Backup")
        click(actions[0])
        compare(last(h), "press made")
        waitForPolish(h)
        const lines = visibleAll(h.dialog.contentItem, "keyLine")
        compare(lines.length, 2)
        compare(lines[0].Accessible.name, "Line 1 of 2: 7, C, 4, 1.")
        const groups = findAll(lines[0], "keyGroup")
        compare(groups.length, 5)
        compare(groups[0].font.pixelSize, Theme.keyGroups)
        click(part(h, "keyRemove"))
        compare(h.keys.step, "remove")
    }

    function test_removing_asks_and_keeping_is_the_safe_answer() {
        const h = at("remove", true)
        compare(h.dialog.title, "Remove the key for Personal?")
        verify(part(h, "keyKeep").visualFocus)
        verify(Qt.colorEqual(part(h, "keyRemoveNow").toneColor, Theme.negative))
        keyClick(Qt.Key_Return)
        tryVerify(() => !h.dialog.visible)
        verify(!h.keys.calls.includes("remove"))
        const other = at("remove", true)
        keyClick(Qt.Key_Tab)
        verify(part(other, "keySaveFirst").visualFocus)
        keyClick(Qt.Key_Tab)
        verify(part(other, "keyRemoveNow").visualFocus)
        keyClick(Qt.Key_Space)
        tryVerify(() => other.keys.calls.includes("remove"))
        const saves = at("remove", false)
        click(part(saves, "keySaveFirst"))
        compare(saves.keys.step, "backup")
    }

    // The question doesn't wait for the number. When it comes, nothing moves under the hand, and it is heard.
    function test_how_many_messages_need_the_key_comes_after_the_question() {
        const h = at("remove", true)
        const keep = part(h, "keyKeep")
        verify(keep.visualFocus)
        const words = part(h, "keyMessage")
        compare(words.text, "Without its backup, encrypted mail stays closed, for my-mail too.")
        said.target = h.dialog.shown
        verify(said.valid)
        compare(said.count, 0)
        h.keys.counted(214)
        verify(words.text.startsWith("At least 214 encrypted messages can be read only with this key."))
        compare(said.count, 1)
        compare(said.signalArguments[0][0], words.text)
        verify(keep.visualFocus)
        compare(findAll(h.dialog.contentItem, "keyKeep").length, 1)
        verify(part(h, "keyNotice").text.startsWith("A backup was saved on"))
        waitForPolish(h)
        // All of it can be read, and the buttons are still there.
        verify(!words.truncated)
        verify(part(h, "keyRemoveNow").visible)
        // What the next step says is not a number.
        click(part(h, "keySaveFirst"))
        compare(h.keys.step, "backup")
        compare(said.count, 1)
    }

    function test_no_message_that_needs_the_key_is_said_as_it_is() {
        const h = at("remove", false)
        said.target = h.dialog.shown
        h.keys.counted(0)
        verify(part(h, "keyMessage").text.startsWith("my-mail found no message that needs this key"))
        compare(said.count, 1)
    }

    function test_a_key_that_drafts_need_is_asked_about_with_cancel_first() {
        const h = at("remove-anyway", true)
        compare(h.dialog.title, "Remove this key?")
        verify(part(h, "keyMessage").text.startsWith("2 drafts and messages waiting to be sent"))
        const cancel = part(h, "keyCancelRemoval")
        compare(cancel.text, "Cancel")
        verify(cancel.visualFocus)
        keyClick(Qt.Key_Return)
        tryVerify(() => !h.dialog.visible)
        verify(!h.keys.calls.includes("remove"))
        const other = at("remove-anyway", true)
        const remove = part(other, "keyRemoveAnyway")
        compare(remove.text, "Remove anyway")
        verify(Qt.colorEqual(remove.toneColor, Theme.negative))
        keyClick(Qt.Key_Tab)
        verify(remove.visualFocus)
        keyClick(Qt.Key_Space)
        tryVerify(() => other.keys.calls.includes("remove"))
    }

    // There are more of them by the time the answer comes: the keyboard is on Cancel again.
    function test_a_question_with_another_number_has_cancel_first_again() {
        const h = at("remove-anyway", true)
        const cancel = part(h, "keyCancelRemoval")
        const remove = part(h, "keyRemoveAnyway")
        keyClick(Qt.Key_Tab)
        verify(remove.visualFocus)
        h.keys.piece += 1
        h.keys.busy = true
        verify(cancel.visualFocus)
        verify(!remove.enabled)
        h.keys.show("remove-anyway")
        h.keys.message = "3 drafts and messages waiting to be sent are encrypted for this key alone. Without it nobody can open them "
            + "again, not even you."
        verify(remove.enabled)
        verify(cancel.visualFocus)
        compare(part(h, "keyMessage").text, h.keys.message)
        verify(h.dialog.opened)
    }

    function test_a_damaged_file_is_told_until_it_is_deleted() {
        const h = make()
        const notice = findChild(h.page.contentItem, "damagedKeys")
        verify(!notice.visible)
        h.keys.damagedFiles = 1
        verify(notice.visible)
        compare(notice.title, "A damaged file with keys is kept")
        compare(notice.text, "my-mail couldn't read all of it and went on with what it could. If a key is missing here, bring it in "
                + "from its backup before you delete the file.")
        compare(notice.glyph, "info")
        const bring = findChild(notice, "damagedBringIn")
        const folder = findChild(notice, "damagedShow")
        const remove = findChild(notice, "damagedDelete")
        compare([bring.text, folder.text, remove.text], ["Bring in a key…", "Show the folder", "Delete the file…"])
        bring.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(last(h), "chooseFile")
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Space)
        compare(last(h), "showDamaged")
        keyClick(Qt.Key_Tab)
        verify(remove.visualFocus)
        // Without the part that does the work nothing can be brought in; the rest needs none of it.
        h.keys.canWork = false
        verify(!bring.enabled && folder.enabled && remove.enabled)
        keyClick(Qt.Key_Space)
        tryVerify(() => h.dialog.opened)
        compare(last(h), "askToDeleteDamaged")
        compare(h.dialog.title, "Delete the damaged file?")
        h.keys.damagedFiles = 2
        compare(notice.title, "2 damaged files with keys are kept")
        compare(remove.text, "Delete the files…")
        compare(part(h, "damagedKeep").text, "Keep the files")
        compare(part(h, "damagedDeleteNow").text, "Delete them")
    }

    function test_a_damaged_file_is_kept_unless_the_user_says_otherwise() {
        const h = at("damaged", true)
        const keep = part(h, "damagedKeep")
        verify(keep.visualFocus)
        compare(keep.text, "Keep the file")
        keyClick(Qt.Key_Return)
        tryVerify(() => !h.dialog.visible)
        verify(!h.keys.calls.includes("deleteDamaged"))
        const other = at("damaged", true)
        const now = part(other, "damagedDeleteNow")
        compare(now.text, "Delete it")
        verify(Qt.colorEqual(now.toneColor, Theme.negative))
        keyClick(Qt.Key_Tab)
        verify(now.visualFocus)
        keyClick(Qt.Key_Space)
        tryVerify(() => other.keys.calls.includes("deleteDamaged"))
        verify(!now.enabled, "it is on its way")
        other.keys.busy = false
        other.keys.problem = "The damaged file couldn't be deleted. Another program may have it open. Try again."
        verify(part(other, "keyProblem").visible)
        verify(now.enabled)
        // It is asked anew, about another file: the keyboard is on the safe answer again.
        verify(part(other, "damagedKeep").visualFocus)
        now.forceActiveFocus(Qt.TabFocusReason)
        other.keys.piece += 1
        verify(part(other, "damagedKeep").visualFocus)
    }

    SignalSpy {
        id: damagedAsked

        signalName: "damagedRequested"
    }

    function test_a_key_that_cant_be_removed_yet_says_why() {
        const h = at("manage", true)
        damagedAsked.target = h.dialog
        damagedAsked.clear()
        h.keys.damagedFiles = 1
        click(part(h, "keyRemove"))
        compare(h.dialog.title, "The key can't be removed yet")
        const show = part(h, "keyShowDamaged")
        tryVerify(() => show.activeFocus)
        click(part(h, "keyCloseBlocked"))
        tryVerify(() => !h.dialog.visible)
        compare(damagedAsked.count, 0)
        h.keys.show("blocked")
        tryVerify(() => h.dialog.opened)
        click(part(h, "keyShowDamaged"))
        tryCompare(damagedAsked, "count", 1)
        verify(!h.dialog.visible)
        compare(h.keys.step, "")
        verify(h.page.show("damaged-keys"))
        verify(findChild(h.page.contentItem, "damagedBringIn").visualFocus)
        h.keys.canWork = false
        verify(h.page.show("damaged-keys"))
        verify(findChild(h.page.contentItem, "damagedShow").visualFocus)
        verify(h.page.show("people-keys"), "rows are found as before")
        h.keys.damagedFiles = 0
        verify(!h.page.show("damaged-keys"))
    }

    function test_a_key_is_unlocked() {
        const h = at("unlock", false)
        const field = part(h, "keyPassphrase")
        type(field, "wrong")
        click(part(h, "keyKept"))
        click(part(h, "keyUnlock"))
        compare(last(h), "unlock true")
        verify(field.invalid)
        verify(field.input.activeFocus)
        type(field, "right")
        keyClick(Qt.Key_Return)
        tryVerify(() => !h.dialog.visible)
    }

    function test_nothing_typed_is_left_for_the_next_step() {
        const h = at("passphrase", false)
        type(part(h, "keyPassphrase"), "otter lamp quarry")
        h.keys.show("backup")
        waitForPolish(h)
        compare(part(h, "keyPassphrase").text, "")
    }

    // Every field for a password in what is open now.
    function secrets(item: var): var {
        let found = item.secret === true && item.input !== undefined ? [item] : []
        for (const child of item.children)
            found = found.concat(secrets(child))
        return found
    }

    function test_nothing_typed_outlives_its_piece_of_work_data() {
        return ["limits", "start", "passphrase", "backup", "file", "ready", "manage", "remove", "remove-anyway", "blocked", "damaged", "unlock"]
            .map(step => ({ tag: step, count: ({ passphrase: 2, backup: 2, file: 1, unlock: 1 })[step] ?? 0 }))
    }

    // Another file or another key in the same step, and what was used: one rule for every step.
    function test_nothing_typed_outlives_its_piece_of_work(data: var) {
        const h = at(data.tag, false)
        const fields = secrets(h.dialog.contentItem)
        compare(fields.length, data.count)
        for (const field of fields) {
            type(field, "otter lamp quarry")
            findChild(field, "showPassword").checked = true
        }
        const before = h.keys.calls.length
        h.keys.piece += 1
        for (const field of secrets(h.dialog.contentItem)) {
            compare(field.text, "")
            verify(!field.revealed)
            field.input.undo()
            compare(field.text, "", "it can't be brought back")
        }
        compare(h.keys.calls.length, before, "nothing is asked of the core for it")
        const again = secrets(h.dialog.contentItem)
        for (const field of again)
            type(field, "otter lamp quarry")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
        compare(h.keys.step, "")
        for (const field of again)
            verify(!field || field.text === undefined || field.text.length === 0)
    }

    Component {
        id: core
        Core.KeyPage {}
    }
    Component {
        id: alone
        KeyDialog {}
    }

    function test_the_window_takes_what_is_open_with_it() {
        const keys = createTemporaryObject(core, testCase)
        const dialog = alone.createObject(testCase, { keys: keys })
        keys.show("unlock")
        tryVerify(() => dialog.opened)
        dialog.destroy()
        tryCompare(keys, "calls", ["close"])
        compare(keys.step, "")
    }

    function test_somebodys_key_is_looked_for_only_when_asked() {
        const h = make()
        h.finder.openFor("paul.novak@example.com", "Paul Novak", true)
        tryVerify(() => h.finder.opened)
        const content = h.finder.contentItem
        compare(h.search.calls, ["open paul.novak@example.com"])
        compare(findChild(content, "findTitle").text, "Find a key for Paul Novak")
        const look = findChild(content, "findLook")
        verify(look.visualFocus)
        verify(!findChild(content, "findResult").visible)
        // The Enter that opened it, pressed twice, asks nobody.
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(look.hold.gap + 20)
        compare(h.search.calls, ["open paul.novak@example.com"])
        keyClick(Qt.Key_Space)
        compare(h.search.calls[1], "look")
        verify(!look.enabled)
        h.search.busy = false
        h.search.lookText = "Look again"
        h.search.result = "No key found. Ask Paul for it."
        verify(findChild(content, "findResult").visible)
        verify(!findChild(content, "findUse").visible)
        compare(look.text, "Look again")
        h.search.result = "Found a key for Paul Novak at example.com"
        h.search.found = true
        waitForPolish(content)
        click(findChild(content, "findChoose"))
        compare(h.search.calls[2], "chooseFile")
        h.search.fileProblem = "This file has no key in it."
        verify(findChild(content, "findFileProblem").visible)
        waitForPolish(content)
        click(findChild(content, "findUse"))
        tryVerify(() => !h.finder.visible)
        compare(h.search.calls.slice(3), ["useFound", "close"])
    }

    // Every step in both themes, with large text and in a narrow window: nothing is cut off at the sides, and the buttons
    // stay in the dialog.
    function test_every_step_fits_data() {
        const rows = []
        for (const step of ["limits", "start", "passphrase", "file", "backup", "ready", "manage", "remove", "remove-anyway", "blocked", "damaged", "unlock"]) {
            for (const wide of [true, false]) {
                for (const dark of [true, false])
                    rows.push({ tag: step + (wide ? " wide" : " narrow") + (dark ? " dark" : " light"), step: step,
                                wide: wide, dark: dark })
            }
        }
        return rows
    }

    function test_every_step_fits(data: var) {
        Session.dark = data.dark
        Session.textScale = data.wide ? 1 : 1.5
        const h = at(data.step, false)
        if (!data.wide) {
            h.dialog.parent = narrow
            waitForPolish(h)
        }
        if (data.step === "manage") {
            h.keys.press("made")
            waitForPolish(h)
        }
        const content = h.dialog.contentItem
        const check = (item) => {
            if (!item.visible || item.width === 0)
                return
            const left = item.mapToItem(content, 0, 0).x
            if (item instanceof Label || item instanceof Button || item instanceof TextButton) {
                verify(left > -Theme.space10, item + " left " + left)
                verify(left + item.width < content.width + Theme.space10, item + " right " + (left + item.width))
            }
            if (item.objectName === "keyGroup")
                verify(item.implicitWidth <= item.width, "a group is cut: " + item.implicitWidth + " in " + item.width)
            if (item instanceof Button) {
                const bottom = item.mapToItem(content, 0, item.height).y
                verify(bottom <= content.height + 1, item.text + " ends at " + bottom)
            }
            for (const child of item.children)
                check(child)
        }
        check(content)
    }

    Item {
        id: narrow

        width: 500
        height: 560
    }
}
