pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// A new contact, or one that is changed (DESIGN §3.37). The core (`form`) reads what is typed, says what is wrong and what each account
// can keep. The middle scrolls when it is long; Save and Cancel stay. `Ctrl+S` saves, Esc and Cancel leave: what was typed comes back
// with Undo.
Dialog {
    id: dialog

    // The core's `ContactForm`.
    required property var form

    // It was saved, or the contact has gone: closing it discards nothing.
    property bool settled: false
    readonly property bool oneColumn: width < Theme.scaled(Theme.contactFormWidth) - Theme.space8
    readonly property bool ready: form.state === "ready"
    readonly property var inputMethod: Qt.inputMethod

    function show(byKeyboard: bool) {
        settled = false
        if (byKeyboard)
            openFromKeyboard()
        else
            openFromPointer()
    }
    function save() {
        // What an input method still composes counts.
        if (contentItem.Window.active)
            inputMethod.commit()
        if (form.canSave && ready)
            form.save()
    }
    function fieldOf(name: string): Item {
        return ({ given: given, family: family, company: company, job: job, birthday: birthday, nickname: nickname, notes: notes })[name] ?? null
    }
    // Where something has to be put right, or where one came to write.
    function goTo(field: string, id: string) {
        const list = { email: emails, phone: phones, website: websites }[field]
        if (list)
            list.focusEntry(id)
        else if (field === "notes")
            notes.forceActiveFocus(Qt.OtherFocusReason)
        else
            (fieldOf(field === "name" ? "given" : field) as TextField)?.input.forceActiveFocus(Qt.OtherFocusReason)
    }

    objectName: "contactForm"
    title: form.windowTitle
    header: null
    preferredWidth: Theme.scaled(Theme.contactFormWidth)
    leftPadding: Theme.space22
    rightPadding: Theme.space22
    topPadding: Theme.space20
    bottomPadding: Theme.space20
    initialFocusItem: ready ? given.input : cancelButton

    onOpened: {
        // Not when the keyboard has moved on meanwhile: what is typed next would land in another field.
        if (ready && form.startsAt.length > 0 && given.input.activeFocus)
            goTo(form.startsAt, "")
    }
    onReadyChanged: {
        // While it is still opening too: the core often answers sooner than that.
        if (visible && ready)
            goTo(form.startsAt.length > 0 ? form.startsAt : "name", "")
    }
    onAboutToHide: {
        if (!settled) {
            settled = true
            form.close()
        }
    }

    Connections {
        target: dialog.form

        function onFinished() {
            dialog.settled = true
            dialog.close()
        }
        function onProblemRaised() {
            dialog.goTo(dialog.form.problemField, dialog.form.problemId)
        }
    }

    // One line that is typed, with its name over it.
    component Field: TextField {
        id: field

        required property string part

        objectName: "form-" + part
        text: dialog.form[part]

        Connections {
            target: field.input

            function onTextEdited() {
                dialog.form.setText(field.part, field.text)
            }
        }
    }

    contentItem: FocusScope {
        readonly property real noticeRoom: meanwhile.visible ? meanwhile.implicitHeight + Theme.space10 : 0

        implicitHeight: heading.height + Theme.space14 + middle.contentHeight + noticeRoom + buttons.height + Theme.space22

        Shortcut {
            sequence: "Ctrl+S"
            enabled: dialog.engaged
            onActivated: dialog.save()
        }

        Flow {
            id: heading

            width: parent.width
            spacing: Theme.space8

            AnyScriptLabel {
                objectName: "formHeading"
                width: Math.max(Math.min(Math.ceil(implicitWidth), parent.width), dialog.oneColumn || !keeper.visible ? 0
                                                                                  : parent.width - keeper.width - parent.spacing)
                height: Math.max(implicitHeight, keeper.visible ? keeper.height : 0)
                verticalAlignment: Text.AlignVCenter
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Heading
                text: dialog.form.windowTitle
                wrapMode: Text.Wrap
                Accessible.role: Accessible.Heading
            }
            Row {
                id: keeper

                visible: dialog.form.places.length > 0 || dialog.form.keepIn.length > 0 && dialog.form.isNew
                spacing: Theme.space8

                Label {
                    height: Theme.control
                    verticalAlignment: Text.AlignVCenter
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: "Keep in"
                    Accessible.ignored: true
                }
                EventChoice {
                    objectName: "formKeepIn"
                    width: Math.min(Math.max(implicitWidth, Theme.scaled(Theme.contactKindWidth)), heading.width - x)
                    // One place: nothing to choose.
                    enabled: dialog.form.places.length > 1
                    name: "Keep in"
                    text: dialog.form.keepIn
                    choices: dialog.form.places
                    invalid: dialog.form.placeProblem.length > 0
                    problem: dialog.form.placeProblem
                    onPicked: (index) => dialog.form.setPlace(index)
                }
            }
        }

        Flickable {
            id: middle

            objectName: "formMiddle"
            y: heading.height + Theme.space14
            // The focus ring reaches out of the fields.
            x: -Theme.space4
            width: parent.width + 2 * Theme.space4
            height: Math.max(0, parent.height - y - parent.noticeRoom - buttons.height - Theme.space22)
            contentWidth: width
            contentHeight: column.height + 2 * column.y
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentHeight > height
            clip: interactive

            T.ScrollBar.vertical: ScrollBar {}

            // What has the keyboard is on screen.
            readonly property Item used: Window.activeFocusItem
            onUsedChanged: Qt.callLater(middle.showUsed)
            onContentHeightChanged: Qt.callLater(middle.showUsed)
            function showUsed() {
                let item = used
                while (item && item !== column)
                    item = item.parent
                if (!item)
                    return
                const top = used.mapToItem(middle.contentItem, 0, 0).y
                if (top - Theme.space24 < contentY)
                    contentY = Math.max(0, top - Theme.space24)
                else if (top + used.height + Theme.space12 > contentY + height)
                    contentY = Math.min(contentHeight - height, top + used.height + Theme.space12 - height)
            }

            Column {
                id: column

                x: Theme.space4
                y: Theme.space2
                width: parent.width - 2 * x
                spacing: Theme.space10

                Label {
                    objectName: "formPlaceProblem"
                    visible: text.length > 0
                    width: parent.width
                    textStyle: Label.Sm
                    tone: Label.Negative
                    text: dialog.form.placeProblem
                    wrapMode: Text.Wrap
                }
                CalendarNotice {
                    objectName: "formShared"
                    width: parent.width
                    notice: ({ icon: "info", text: dialog.form.sharedText })
                    onPane: true
                }

                // A long contact is read whole first.
                Spinner {
                    objectName: "formLoading"
                    visible: dialog.form.state === "loading"
                    anchors.horizontalCenter: parent.horizontalCenter
                }

                Column {
                    id: fields

                    objectName: "formFields"
                    visible: dialog.form.state !== "loading"
                    enabled: dialog.ready
                    width: parent.width
                    spacing: Theme.space10

                    Flow {
                        id: names

                        readonly property real half: dialog.oneColumn ? width : Math.floor((width - spacing) / 2)

                        width: parent.width
                        spacing: Theme.space10

                        Field { id: given; part: "given"; label: "First name"; width: names.half }
                        Field { id: family; part: "family"; label: "Last name"; width: names.half }
                        Field { id: company; part: "company"; label: "Company"; width: names.half }
                        Field { id: job; part: "job"; label: "Job title"; width: names.half }
                    }
                    Label {
                        objectName: "formNameProblem"
                        visible: text.length > 0
                        width: parent.width
                        textStyle: Label.Sm
                        tone: Label.Negative
                        text: dialog.form.nameProblem
                        wrapMode: Text.Wrap
                    }
                    ContactEntries {
                        id: emails

                        objectName: "formEmails"
                        width: parent.width
                        topPadding: Theme.space6
                        title: "Email"
                        entryName: "Email"
                        placeholder: dialog.form.emails.length > 1 ? "Another address" : ""
                        entries: dialog.form.emails
                        addText: dialog.form.canAddEmail ? "Add an address" : ""
                        note: dialog.form.emailNote
                        onTyped: (id, text) => dialog.form.setEntry("email", id, text)
                        onKindChosen: (id, kind) => dialog.form.setKind("email", id, kind)
                        onRemoved: (id) => dialog.form.removeEntry("email", id)
                        onAdded: dialog.form.addEntry("email")
                        onEmptied: (reason) => dialog.goOn("email", reason)
                    }
                    ContactEntries {
                        id: phones

                        objectName: "formPhones"
                        width: parent.width
                        topPadding: Theme.space6
                        title: "Phone"
                        entryName: "Phone"
                        placeholder: "Number"
                        entries: dialog.form.phones
                        addText: dialog.form.canAddPhone ? "Add a number" : ""
                        note: dialog.form.phoneNote
                        onTyped: (id, text) => dialog.form.setEntry("phone", id, text)
                        onKindChosen: (id, kind) => dialog.form.setKind("phone", id, kind)
                        onRemoved: (id) => dialog.form.removeEntry("phone", id)
                        onAdded: dialog.form.addEntry("phone")
                        onEmptied: (reason) => dialog.goOn("phone", reason)
                    }
                    Repeater {
                        id: postals

                        model: dialog.form.postals.length
                        onItemAdded: (index, item) => dialog.added("postal", item)

                        ContactPostal {
                            required property int index

                            objectName: "formPostal" + index
                            width: fields.width
                            topPadding: Theme.space6
                            narrow: dialog.oneColumn
                            address: dialog.form.postals[index] ?? ({ id: "", parts: [], kinds: [] })
                            onTyped: (part, text) => dialog.form.setPostal(address.id, part, text)
                            onKindChosen: (kind) => dialog.form.setKind("postal", address.id, kind)
                            onRemoved: (byKeyboard) => dialog.removePostal(index, address.id, byKeyboard)
                        }
                    }
                    Field {
                        id: birthday

                        part: "birthday"
                        visible: dialog.form.shown.includes("birthday")
                        width: parent.width
                        label: "Birthday"
                        problem: dialog.form.birthdayProblem
                    }
                    Field {
                        id: nickname

                        part: "nickname"
                        visible: dialog.form.shown.includes("nickname")
                        width: parent.width
                        label: "Nickname"
                    }
                    ContactEntries {
                        id: websites

                        objectName: "formWebsites"
                        visible: dialog.form.websites.length > 0
                        width: parent.width
                        topPadding: Theme.space6
                        title: "Website"
                        entryName: "Website"
                        entries: dialog.form.websites
                        onTyped: (id, text) => dialog.form.setEntry("website", id, text)
                        onKindChosen: (id, kind) => dialog.form.setKind("website", id, kind)
                        onRemoved: (id) => dialog.form.removeEntry("website", id)
                        onEmptied: (reason) => dialog.goOn("website", reason)
                    }
                    Column {
                        visible: dialog.form.shown.includes("notes")
                        width: parent.width
                        spacing: Theme.space4

                        Label {
                            textStyle: Label.Sm
                            tone: Label.Muted
                            text: "Notes"
                            Accessible.ignored: true
                        }
                        MessageField {
                            id: notes

                            objectName: "form-notes"
                            width: parent.width
                            name: "Notes"
                            text: dialog.form.notes
                            onTextChanged: if (activeFocus && text !== dialog.form.notes) dialog.form.setText("notes", text)
                        }
                    }
                    Column {
                        visible: dialog.form.shown.includes("group")
                        width: parent.width
                        spacing: Theme.space4

                        Label {
                            textStyle: Label.Sm
                            tone: Label.Muted
                            text: "Group"
                            Accessible.ignored: true
                        }
                        EventChoice {
                            id: groups

                            objectName: "formGroups"
                            width: parent.width
                            height: Theme.controlLg
                            name: "Group"
                            text: dialog.form.groupsText
                            choices: dialog.form.groups
                            onPicked: (index) => dialog.form.setGroup(index, !dialog.form.groups[index].chosen)
                        }
                    }
                    Label {
                        objectName: "formLocked"
                        visible: text.length > 0
                        width: parent.width
                        textStyle: Label.Sm
                        tone: Label.Muted
                        text: dialog.form.lockedNote
                        wrapMode: Text.Wrap
                    }
                    ContactChips {
                        id: chips

                        objectName: "formChips"
                        width: parent.width
                        topPadding: Theme.space4
                        chips: dialog.form.chips
                        onChosen: (id) => {
                            dialog.adding = id
                            dialog.form.addField(id)
                            Qt.callLater(dialog.goToAdded)
                        }
                    }
                }
            }
        }

        // Under the fields as drawn, and in sight however long they are.
        CalendarNotice {
            id: meanwhile

            objectName: "formNotice"
            y: middle.y + middle.height + Theme.space10
            width: parent.width
            notice: dialog.form.notice
            onPane: true
            onChosen: (id) => dialog.form.noticeActed(id)
        }

        Item {
            id: buttons

            anchors.bottom: parent.bottom
            width: parent.width
            height: act.height

            Row {
                id: act

                spacing: Theme.space8

                Button {
                    objectName: "formSave"
                    variant: Button.Primary
                    enabled: dialog.form.canSave && dialog.ready
                    text: "Save"
                    shortcut: "Ctrl+S"
                    onClicked: dialog.save()
                }
                Button {
                    id: cancelButton

                    objectName: "formCancel"
                    text: "Cancel"
                    onClicked: dialog.close()
                }
            }
            Kbd {
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                keys: "Ctrl S"
            }
        }
    }

    // The last line of a field was taken away with the keyboard on it: it goes to the chip that brings the field back, or to the lines
    // before.
    function goOn(field: string, reason: int) {
        if (!chips.focusChip(field, reason) && !phones.focusLast(reason) && !emails.focusLast(reason))
            given.input.forceActiveFocus(reason)
    }
    // As the lines do: the items stay, and what they show moves up.
    function removePostal(at: int, id: string, byKeyboard: bool) {
        let held = -1
        for (let row = 0; row < postals.count; ++row) {
            if ((postals.itemAt(row) as ContactPostal)?.hasKeys())
                held = row
        }
        form.removeEntry("postal", id)
        if (held >= 0)
            Qt.callLater(dialog.keepPostal, held > at ? held - 1 : held, byKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }
    function keepPostal(row: int, reason: int) {
        const next = postals.itemAt(Math.min(row, postals.count - 1)) as ContactPostal
        if (next)
            next.focusFirst(reason)
        else
            goOn("postal", reason)
    }

    // The field a chip has just added gets the keyboard.
    property string adding
    function added(field: string, item: Item) {
        const postal = item as ContactPostal
        if (adding === field && postal)
            Qt.callLater(postal.focusStart)
    }
    function goToAdded() {
        const field = adding
        adding = ""
        if (field === "group")
            groups.forceActiveFocus(Qt.OtherFocusReason)
        else if (field !== "postal")
            goTo(field, "")
    }
}
