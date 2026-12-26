import QtQuick
import QtTest
import MyMail
import "mock" as Core

// What opens over the contacts: the form, "Groups…", "Add people…" and "Are these the same person?" (DESIGN §3.37, §3.38, §4.5).
TestCase {
    id: testCase

    name: "ContactForms"
    width: 900
    height: 760
    visible: true
    when: windowShown

    Component {
        id: formComponent

        ContactFormDialog {
            property Core.ContactForm core: Core.ContactForm {}

            parent: testCase
            form: core
        }
    }
    Component {
        id: groupsComponent

        ContactGroupsPanel {
            property Core.ContactGroups core: Core.ContactGroups {}

            picker: core
        }
    }
    Component {
        id: peopleComponent

        ContactPeoplePanel {
            property Core.GroupPeople core: Core.GroupPeople {}

            picker: core
        }
    }
    Component {
        id: twinsComponent

        ContactTwinsDialog {
            property Core.ContactTwins core: Core.ContactTwins {}

            parent: testCase
            twins: core
        }
    }

    Button {
        id: opener

        x: 340
        y: 10
        text: "Groups…"
    }

    function init() {
        Session.reset()
        failOnWarning(/TypeError|ReferenceError|Binding loop|Unable to assign/)
        opener.forceActiveFocus(Qt.TabFocusReason)
    }
    function cleanup() {
        Session.reset()
        testCase.parent.width = 900
    }
    function part(owner: var, name: string): var {
        const found = findChild(owner, name) ?? (owner.contentItem ? findChild(owner.contentItem, name) : null)
        verify(found, name)
        return found
    }
    function said(object: var, call: string) {
        verify(object.calls.includes(call), call + " in " + object.calls.join("; "))
    }
    function type(text: string) {
        for (const letter of text)
            keyClick(letter)
    }
    function focused(): var { return testCase.Window.window.activeFocusItem }

    // --- The form ---

    function openForm(fill: string): var {
        const dialog = createTemporaryObject(formComponent, testCase)
        dialog.core[fill]()
        dialog.show(true)
        tryCompare(dialog, "opened", true)
        waitForRendering(dialog.contentItem)
        return dialog
    }
    function line(dialog: var, list: string, index: int): var {
        return part(part(dialog, list), "entry" + index)
    }

    // The core answers while the form is still opening: what is typed at once goes into the name, not to Cancel.
    function test_the_keyboard_is_in_the_name_however_soon_the_core_answers() {
        for (const isOpen of [false, true]) {
            const dialog = createTemporaryObject(formComponent, testCase)
            dialog.core.state = "loading"
            dialog.show(true)
            tryVerify(() => part(dialog, "formCancel").activeFocus)
            if (isOpen)
                tryCompare(dialog, "opened", true)
            else
                verify(!dialog.opened)
            dialog.core.fillNew()
            tryVerify(() => part(dialog, "form-given").input.activeFocus)
            tryCompare(dialog, "opened", true)
            verify(part(dialog, "form-given").input.activeFocus)
            dialog.close()
        }
    }

    // `Tab` while the form still fades in: the keyboard stays where it went.
    function test_a_key_counts_while_the_form_opens_data() {
        return [{ tag: "the name", startsAt: "", isLate: false }, { tag: "the name, late", startsAt: "", isLate: true },
                { tag: "another field", startsAt: "email", isLate: false }]
    }
    function test_a_key_counts_while_the_form_opens(data) {
        const dialog = createTemporaryObject(formComponent, testCase)
        if (data.isLate)
            dialog.core.state = "loading"
        else
            dialog.core.fillNew()
        dialog.core.startsAt = data.startsAt
        dialog.show(true)
        if (data.isLate) {
            tryVerify(() => part(dialog, "formCancel").activeFocus)
            dialog.core.fillNew()
        }
        tryVerify(() => part(dialog, "form-given").input.activeFocus)
        verify(!dialog.opened)
        keyClick(Qt.Key_Tab)
        verify(part(dialog, "form-family").input.activeFocus)
        tryCompare(dialog, "opened", true)
        waitForRendering(dialog.contentItem)
        verify(part(dialog, "form-family").input.activeFocus)
    }

    function test_a_new_contact() {
        const dialog = openForm("fillNew")
        compare(dialog.width, Theme.contactFormWidth)
        compare(part(dialog, "formHeading").text, "New contact")
        tryVerify(() => part(dialog, "form-given").input.activeFocus)
        compare(part(dialog, "formKeepIn").text, "Personal · Contacts")
        const second = part(dialog, "form-family")
        compare(second.mapToItem(dialog.contentItem, 0, 0).y, part(dialog, "form-given").mapToItem(dialog.contentItem, 0, 0).y)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_End)
        type("a")
        said(dialog.core, "setText family Ortiza")
        compare(dialog.core.family, "Ortiza")
        keyClick(Qt.Key_S, Qt.ControlModifier)
        said(dialog.core, "save")
        tryCompare(dialog, "visible", false)
        verify(!dialog.core.calls.includes("close"))
        tryCompare(opener, "activeFocus", true)
    }

    function test_leaving_tells_the_core_once() {
        const dialog = openForm("fillNew")
        keyClick(Qt.Key_Escape)
        tryCompare(dialog, "visible", false)
        compare(dialog.core.calls.filter(call => call === "close").length, 1)
        dialog.show(false)
        tryCompare(dialog, "opened", true)
        mouseClick(part(dialog, "formCancel"))
        tryCompare(dialog, "visible", false)
        compare(dialog.core.calls.filter(call => call === "close").length, 2)
    }

    function test_the_lines_of_a_list() {
        const dialog = openForm("fillNew")
        const first = line(dialog, "formEmails", 0)
        compare(part(first, "entryKind").text, "Work")
        const field = part(first, "entryValue")
        field.input.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_End)
        type("x")
        said(dialog.core, "setEntry email mateo.ortiz@example.netx")
        // Typing keeps the line and the keyboard.
        verify(field.input.activeFocus)
        type("y")
        compare(dialog.core.emails[0].value, "mateo.ortiz@example.netxy")
        mouseClick(part(part(dialog, "formEmails"), "entryAdd"))
        said(dialog.core, "addEntry email")
        tryVerify(() => part(line(dialog, "formEmails", 2), "entryValue").input.activeFocus)
        const remove = part(line(dialog, "formEmails", 1), "entryRemove")
        remove.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        said(dialog.core, "removeEntry email")
        compare(dialog.core.emails.length, 2)
        tryVerify(() => part(line(dialog, "formEmails", 1), "entryValue").input.activeFocus)
    }

    function test_a_number_is_added() {
        const dialog = openForm("fillNew")
        const phones = part(dialog, "formPhones")
        const add = part(phones, "entryAdd")
        compare(add.text, "Add a number")
        add.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        said(dialog.core, "addEntry phone")
        compare(dialog.core.phones.length, 2)
        tryVerify(() => part(line(dialog, "formPhones", 1), "entryValue").input.activeFocus)
        // An account with no room for one more says so in its place.
        dialog.core.canAddPhone = false
        dialog.core.phoneNote = "Microsoft has no room for another number."
        verify(!add.visible)
        verify(part(phones, "entriesNote").visible)
    }

    function test_a_number_is_not_offered_where_there_is_no_room() {
        const dialog = openForm("fillNew")
        dialog.core.canAddPhone = false
        const phones = part(dialog, "formPhones")
        verify(!part(phones, "entryAdd").visible)
        // The one line there is stays usable, and the keyboard goes on when it is taken out.
        part(line(dialog, "formPhones", 0), "entryRemove").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => part(line(dialog, "formEmails", 1), "entryValue").input.activeFocus)
    }

    function test_the_keyboard_after_the_last_line_is_removed_data() {
        return [
            { tag: "email", list: "formEmails", field: "email", to: "entryAdd" },
            { tag: "phone", list: "formPhones", field: "phone", to: "entryAdd" },
            { tag: "website", list: "formWebsites", field: "website", to: "add-website" },
        ]
    }
    function test_the_keyboard_after_the_last_line_is_removed(data) {
        const dialog = openForm("fillNew")
        if (data.field === "website")
            dialog.core.addField("website")
        const entries = part(dialog, data.list)
        while (dialog.core[data.field + "s"].length > 0) {
            const left = dialog.core[data.field + "s"].length
            part(line(dialog, data.list, 0), "entryRemove").forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Space)
            compare(dialog.core[data.field + "s"].length, left - 1)
            if (left > 1)
                tryVerify(() => part(line(dialog, data.list, 0), "entryValue").input.activeFocus)
        }
        tryVerify(() => part(data.field === "website" ? dialog : entries, data.to).activeFocus)
        verify(focused().visible)
        verify(focused().visualFocus)
    }

    function test_the_keyboard_goes_on_where_there_is_no_way_back() {
        const dialog = openForm("fillNew")
        // Neither its button nor its chip: the lines before have it.
        dialog.core.canAddPhone = false
        part(line(dialog, "formPhones", 0), "entryRemove").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => part(line(dialog, "formEmails", 1), "entryValue").input.activeFocus)
        dialog.core.canAddEmail = false
        for (const left of [1, 0]) {
            part(line(dialog, "formEmails", 0), "entryRemove").forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Space)
            tryCompare(dialog.core.emails, "length", left)
        }
        tryVerify(() => part(dialog, "form-given").input.activeFocus)
    }

    function test_the_keyboard_stays_with_its_line_when_another_goes() {
        const dialog = openForm("fillNew")
        const at = row => part(line(dialog, "formEmails", row), "entryValue").input
        at(1).forceActiveFocus(Qt.TabFocusReason)
        type("b")
        mouseClick(part(line(dialog, "formEmails", 0), "entryRemove"))
        compare(dialog.core.emails.length, 1)
        tryVerify(() => at(0).activeFocus)
        compare(at(0).text, "b")
    }

    function test_a_kind_is_chosen() {
        const dialog = openForm("fillNew")
        const kind = part(line(dialog, "formPhones", 0), "entryKind")
        compare(kind.text, "Mobile")
        kind.forceActiveFocus(Qt.TabFocusReason)
        kind.picked(1)
        said(dialog.core, "setKind phone work")
        compare(kind.text, "Work")
    }

    function test_microsoft_has_no_kinds_and_three_addresses() {
        const dialog = openForm("fillNew")
        dialog.core.addEntry("email")
        part(dialog, "formKeepIn").picked(0)
        said(dialog.core, "setPlace 0")
        verify(!part(line(dialog, "formEmails", 0), "entryKind").visible)
        compare(part(line(dialog, "formEmails", 0), "entryValue").text, "mateo.ortiz@example.net")
        compare(part(part(dialog, "formEmails"), "entriesNote").text, "Microsoft keeps three addresses for a person.")
        verify(!part(part(dialog, "formEmails"), "entryAdd").visible)
        verify(part(line(dialog, "formPhones", 0), "entryKind").visible)
    }

    function test_chips_add_a_field_and_go_there_data() {
        return [
            { tag: "birthday", field: "form-birthday" }, { tag: "nickname", field: "form-nickname" }, { tag: "notes", field: "form-notes" },
            { tag: "website", field: "formWebsites" }, { tag: "postal", field: "formPostal0" }, { tag: "group", field: "formGroups" }
        ]
    }
    function test_chips_add_a_field_and_go_there(data) {
        const dialog = openForm("fillNew")
        const chip = part(dialog, "add-" + data.tag)
        chip.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => dialog.core.calls.includes("addField " + data.tag))
        const field = part(dialog, data.field)
        tryCompare(field, "visible", true)
        tryVerify(() => {
            for (let item = focused(); item; item = item.parent) {
                if (item === field)
                    return true
            }
            return false
        })
        // Wherever it is, it is on screen.
        const middle = part(dialog, "formMiddle")
        tryVerify(() => {
            const top = focused().mapToItem(middle, 0, 0).y
            return top >= 0 && top + focused().height <= middle.height
        })
        verify(!findChild(dialog.contentItem, "add-" + data.tag))
    }

    // A window that is low: Save stays, and the arrows read on from it.
    function test_the_form_scrolls_from_its_buttons() {
        const dialog = openForm("fillNew")
        const middle = part(dialog, "formMiddle")
        dialog.preferredHeight = Math.round(dialog.height - middle.height + 60)
        tryVerify(() => middle.contentHeight > middle.height && middle.height > 0)
        part(dialog, "formCancel").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Home)
        compare(middle.contentY, 0)
        keyClick(Qt.Key_Down)
        verify(middle.contentY > 0)
    }

    function test_a_postal_address() {
        const dialog = openForm("fillNew")
        dialog.core.addField("postal")
        const street = part(dialog, "postal-street")
        verify(street.width > part(dialog, "postal-city").width)
        part(dialog, "postal-city").input.forceActiveFocus(Qt.TabFocusReason)
        type("Bonn")
        said(dialog.core, "setPostal city Bonn")
        mouseClick(part(dialog, "postalRemove"))
        said(dialog.core, "removeEntry postal")
        // The keyboard was in it: it goes to the chip that brings it back.
        tryVerify(() => part(dialog, "add-postal").activeFocus)
    }

    function test_the_keyboard_after_a_postal_address_is_removed() {
        const dialog = openForm("fillNew")
        dialog.core.addField("postal")
        const first = dialog.core.postals[0]
        dialog.core.postals = [first, Object.assign({}, first, { id: "second" })]
        part(part(dialog, "formPostal1"), "postalRemove").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(dialog.core.postals.length, 1)
        tryVerify(() => part(part(dialog, "formPostal0"), "postal-street").input.activeFocus)
        part(part(dialog, "formPostal0"), "postalRemove").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => part(dialog, "add-postal").activeFocus)
        verify(part(dialog, "add-postal").visualFocus)
        // With the keyboard elsewhere it stays there.
        dialog.core.addField("postal")
        part(dialog, "form-given").input.forceActiveFocus(Qt.TabFocusReason)
        mouseClick(part(dialog, "postalRemove"))
        wait(0)
        verify(part(dialog, "form-given").input.activeFocus)
    }

    function test_notes_and_groups() {
        const dialog = openForm("fillNew")
        dialog.core.addField("notes")
        dialog.core.addField("group")
        part(dialog, "form-notes").forceActiveFocus(Qt.TabFocusReason)
        type("Hi")
        said(dialog.core, "setText notes Hi")
        part(dialog, "formGroups").picked(1)
        said(dialog.core, "setGroup 1 true")
        compare(part(dialog, "formGroups").text, "Rowing club")
    }

    function test_a_mistake_brings_the_keyboard_to_it() {
        const dialog = openForm("fillEdit")
        compare(part(dialog, "formHeading").text, "Edit Lena Fischer")
        verify(!part(dialog, "formKeepIn").visible)
        verify(part(dialog, "formShared").visible)
        const field = part(line(dialog, "formEmails", 0), "entryValue")
        compare(field.problem, "The end is missing: it looks like name@example.com.")
        mouseClick(part(dialog, "formSave"))
        tryVerify(() => field.input.activeFocus)
        verify(dialog.opened)
        dialog.core.emails = []
        dialog.core.nameProblem = "Give the contact a name or an address."
        verify(part(dialog, "formNameProblem").visible)
        mouseClick(part(dialog, "formSave"))
        tryVerify(() => part(dialog, "form-given").input.activeFocus)
    }

    function test_changed_elsewhere_meanwhile() {
        const dialog = openForm("fillEdit")
        const notice = part(dialog, "formNotice")
        verify(notice.visible)
        waitForRendering(notice)
        mouseClick(part(notice, "action-take"))
        said(dialog.core, "noticeActed take")
        tryCompare(notice, "visible", false)
    }

    function test_the_form_starts_at_the_field_that_is_asked_for() {
        const dialog = createTemporaryObject(formComponent, testCase)
        dialog.core.fillNew()
        dialog.core.startsAt = "email"
        dialog.show(false)
        tryVerify(() => part(line(dialog, "formEmails", 1), "entryValue").input.activeFocus)
    }

    function test_a_long_contact_is_read_first() {
        const dialog = createTemporaryObject(formComponent, testCase)
        dialog.core.state = "loading"
        dialog.show(true)
        tryCompare(dialog, "opened", true)
        verify(!part(dialog, "formFields").visible)
        verify(!part(dialog, "formSave").enabled)
        keyClick(Qt.Key_S, Qt.ControlModifier)
        verify(!dialog.core.calls.includes("save"))
        dialog.core.fillEdit()
        tryVerify(() => part(dialog, "form-given").input.activeFocus)
    }

    function test_a_field_that_cannot_be_changed() {
        const dialog = openForm("fillEdit")
        dialog.core.emails = [dialog.core.entry("a@example.org", [], { locked: true })]
        dialog.core.lockedNote = "Google sent only a part of this, so it can't be changed here."
        verify(part(line(dialog, "formEmails", 0), "entryValue").input.readOnly)
        verify(!part(line(dialog, "formEmails", 0), "entryRemove").enabled)
        verify(part(dialog, "formLocked").visible)
    }

    function test_the_form_fits_a_small_window_with_large_text() {
        Session.textScale = 1.5
        const dialog = createTemporaryObject(formComponent, narrowPlace)
        dialog.parent = narrowPlace
        dialog.core.fillNew()
        dialog.show(true)
        tryCompare(dialog, "opened", true)
        waitForRendering(dialog.contentItem)
        verify(dialog.oneColumn)
        verify(dialog.width <= narrowPlace.width)
        verify(dialog.height <= narrowPlace.height)
        verify(part(dialog, "form-family").mapToItem(dialog.contentItem, 0, 0).y > part(dialog, "form-given").mapToItem(dialog.contentItem, 0, 0).y)
        const save = part(dialog, "formSave")
        verify(save.mapToItem(narrowPlace, 0, save.height).y <= narrowPlace.height)
        for (const name of ["formKeepIn", "entryRemove", "formChips"]) {
            const item = part(dialog, name)
            verify(item.mapToItem(dialog.contentItem, item.width, 0).x <= dialog.contentItem.width + Theme.space4, name)
        }
    }
    Item {
        id: narrowPlace

        width: 500
        height: 560
    }

    // --- "Groups…" ---

    function openGroups(): var {
        const panel = createTemporaryObject(groupsComponent, testCase)
        panel.core.fill()
        panel.show(opener, true)
        tryCompare(panel, "opened", true)
        return panel
    }

    function test_groups_are_ticked_with_the_keys() {
        const panel = openGroups()
        tryCompare(part(panel, "groupField"), "activeFocus", true)
        compare(part(part(panel, "group-4"), "groupBox").value, CheckMark.Some)
        keyClick(Qt.Key_Space)
        said(panel.core, "toggle 1")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        said(panel.core, "toggle 2")
        verify(panel.opened)
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        said(panel.core, "close")
        tryCompare(opener, "activeFocus", true)
    }

    function test_an_account_heads_its_groups_and_the_last_person_is_said() {
        const panel = openGroups()
        verify(!part(part(panel, "group-0"), "groupRow").visible)
        const note = part(part(panel, "group-5"), "groupNote")
        verify(note.visible)
        compare(note.text, "The group goes with the last person in it.")
    }

    function test_a_group_is_found_and_made() {
        const panel = openGroups()
        tryCompare(part(panel, "groupField"), "activeFocus", true)
        type("fam")
        said(panel.core, "search fam")
        compare(panel.core.count, 1)
        // Space is a letter now.
        keyClick(Qt.Key_Space)
        verify(!panel.core.calls.some(call => call.startsWith("toggle")))
        mouseClick(part(panel, "groupCreate"))
        tryCompare(panel.core, "page", "create")
        const name = part(panel, "newGroupName")
        tryVerify(() => name.input.activeFocus)
        keyClick(Qt.Key_Return)
        tryVerify(() => name.problem.length > 0)
        verify(panel.opened)
        keyClick(Qt.Key_Escape)
        said(panel.core, "back")
        verify(panel.opened)
        tryCompare(part(panel, "groupField"), "activeFocus", true)
        mouseClick(part(panel, "groupCreate"))
        type("Crew")
        compare(part(panel, "pickerAct").text, "Create and add")
        mouseClick(part(panel, "pickerAct"))
        said(panel.core, "create Crew")
        tryCompare(panel, "visible", false)
    }

    // --- "Add people…" ---

    function openPeople(change: var): var {
        const panel = createTemporaryObject(peopleComponent, testCase)
        panel.core.fill()
        Object.assign(panel.core, change ?? {})
        panel.show(opener, true)
        tryCompare(panel, "opened", true)
        return panel
    }

    function test_people_are_added() {
        const panel = openPeople()
        tryCompare(part(panel, "peopleField"), "activeFocus", true)
        verify(!part(panel, "pickerAct").visible)
        keyClick(Qt.Key_Space)
        said(panel.core, "toggle 0")
        compare(part(panel, "pickerAct").text, "Add 1 person")
        mouseClick(part(panel, "person-2"))
        compare(part(panel, "pickerAct").text, "Add 2 people")
        compare(part(part(panel, "person-2"), "personBox").value, CheckMark.On)
        verify(part(panel, "person-0").Accessible.checked && part(panel, "person-2").Accessible.checked)
        verify(!part(panel, "person-1").Accessible.checked)
        waitForRendering(panel.contentItem)
        mouseClick(part(panel, "pickerAct"))
        said(panel.core, "act")
        tryCompare(panel, "visible", false)
    }

    // The core has not found yet who was typed: Enter waits for it, and ticks nobody of those that are still shown.
    function test_enter_waits_for_who_was_typed() {
        const panel = openPeople({ markedRow: -1 })
        tryCompare(part(panel, "peopleField"), "activeFocus", true)
        keyClick(Qt.Key_Return)
        said(panel.core, "toggle -1")
        verify(panel.opened)
        compare(part(part(panel, "person-0"), "personBox").value, CheckMark.Off)
        panel.core.markedRow = 1
        keyClick(Qt.Key_Return)
        said(panel.core, "toggle 1")
    }

    function test_a_contrast_theme_frames_the_marked_person() {
        const panel = openPeople()
        const frame = row => part(part(panel, "person-" + row), "personMark").border
        panel.core.markedRow = 1
        compare(frame(1).width, 0)
        Session.contrastTheme = true
        compare(frame(1).width, Theme.contrastFrame)
        verify(Qt.colorEqual(frame(1).color, Theme.accent))
        compare(frame(0).width, 0)
    }

    function test_nobody_is_found() {
        const panel = openPeople()
        tryCompare(part(panel, "peopleField"), "activeFocus", true)
        type("zz")
        verify(part(panel, "peopleNone").visible)
        tryCompare(part(panel, "peopleList"), "visible", false)
    }

    function test_the_people_of_a_group_are_only_read() {
        const panel = openPeople({ title: "Platform team", canSearch: false, boxes: false })
        compare(part(panel, "peopleTitle").text, "Platform team")
        verify(!part(panel, "peopleField").visible)
        verify(!part(part(panel, "person-0"), "personBox").visible)
        mouseClick(part(panel, "person-1"))
        verify(!panel.core.calls.some(call => call.startsWith("toggle")))
        tryCompare(part(panel, "peopleList"), "activeFocus", true)
        keyClick(Qt.Key_Down)
        said(panel.core, "moveMark 1")
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
    }

    // --- Duplicates ---

    function openTwins(): var {
        const dialog = createTemporaryObject(twinsComponent, testCase)
        dialog.show(true)
        tryCompare(dialog, "opened", true)
        waitForRendering(dialog.contentItem)
        return dialog
    }

    function test_twins_are_made_one_and_the_next_come() {
        const dialog = openTwins()
        compare(part(dialog, "twinsTitle").text, "Are these the same person?")
        compare(part(dialog, "twinLeft").height, part(dialog, "twinRight").height)
        const join = part(dialog, "twinsJoin")
        tryCompare(join, "activeFocus", true)
        wait(join.hold.gap + 20)
        keyClick(Qt.Key_Return)
        tryVerify(() => dialog.core.calls.includes("join"))
        verify(dialog.opened)
        // The keyboard is on the same button for the next pair: a quick second press joins nobody.
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(join.hold.gap + 20)
        compare(dialog.core.calls, ["join"])
        verify(part(dialog, "twinsCount").text.startsWith("2 of 3"))
        mouseClick(part(dialog, "twinsApart"))
        tryCompare(dialog, "visible", false)
        compare(dialog.core.calls, ["join", "keepApart"])
    }

    // The Enter that opened it, pressed twice.
    function test_a_quick_second_press_joins_nobody() {
        const dialog = createTemporaryObject(twinsComponent, testCase)
        dialog.show(true)
        const join = part(dialog, "twinsJoin")
        tryVerify(() => join.activeFocus)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(join.hold.gap + 20)
        compare(dialog.core.calls, [])
        keyClick(Qt.Key_Space)
        compare(dialog.core.calls, ["join"])
    }

    function test_twins_later_data() {
        return [{ tag: "button" }, { tag: "escape" }]
    }
    function test_twins_later(data) {
        const dialog = openTwins()
        if (data.tag === "button")
            mouseClick(part(dialog, "twinsLater"))
        else
            keyClick(Qt.Key_Escape)
        tryCompare(dialog, "visible", false)
        compare(dialog.core.calls, ["later"])
    }

    function test_what_would_be_lost_is_said() {
        const dialog = openTwins()
        verify(!part(dialog, "twinsLoss").visible)
        dialog.core.lossText = "Some details that my-mail can't show are only on the card that goes. They are deleted with it."
        verify(part(dialog, "twinsLoss").visible)
    }
}
