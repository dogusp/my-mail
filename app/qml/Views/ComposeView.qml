pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// A mail being written (DESIGN §3.2), in its own window or, `inline`, in the reading pane, where
// whom it is from and its subject go without saying. The core decides everything about the draft
// (`parts`, ARCHITECTURE §9.7); this shows it, passes on what is done, and moves the focus to what
// has to be put right.
//
// Tab goes To, Cc, Bcc, Subject, the text, its formatting bar, the files, Send and the rest of that
// bar, From: the order things are declared in here. Where they stand is up to their anchors.
FocusScope {
    id: view

    required property ComposeParts parts
    property bool inline: false
    // The keys that are not the text's own; in the reading pane only while the focus is in here.
    property bool listening: !inline || activeFocus
    readonly property var draft: parts.draft
    readonly property alias text: textPart
    readonly property alias toField: toRow
    readonly property int labelWidth: inline && !draft.ccShown && !draft.bccShown ? Theme.composeLabelInline
                                                                                  : Theme.composeLabelWidth
    // All of it without scrolling, for whoever gives it its height.
    readonly property real naturalHeight: actionBar.height + protectionBar.height + fields.contentHeight + formatBar.height
                                          + noteSpace + missing.space + notice.space + hidden.space + textPart.contentHeight + tray.naturalHeight

    // What is said over the text, with its distance.
    readonly property real noteSpace: (notes.item as Item)?.visible ? notes.height + Theme.space12 : 0

    readonly property var inputMethod: Qt.inputMethod

    signal signaturesRequested()

    // Where writing starts: whom it is for, or the text when that is known.
    function focusStart() {
        if (parts.to.count === 0)
            toRow.input.forceActiveFocus(Qt.OtherFocusReason)
        else
            textPart.focusText(Qt.OtherFocusReason)
    }

    function focusSubject() {
        subject.forceActiveFocus(Qt.OtherFocusReason)
    }

    // The keyboard is in one of the fields or in the text. A subject that is typed takes the question away with its first letter, and the
    // others have to go into it too.
    function isWriting(): bool {
        for (let item = Window.window?.activeFocusItem ?? null; item && item !== view; item = item.parent) {
            if (item === fields || item === textPart)
                return true
        }
        return false
    }

    // What is still in a field counts, and the core gets the text before it acts on it.
    function settle() {
        // A word that an input method still holds is written, too.
        if (listening && Window.active)
            inputMethod.commit()
        for (const field of [toRow, ccField, bccField]) {
            if (field.input.text.length > 0)
                field.commit()
        }
        textPart.flush()
    }

    function send() {
        settle()
        draft.send()
    }

    function saveNow() {
        settle()
        draft.save()
    }

    function popOut() {
        settle()
        draft.popOut()
    }

    function showField(name: string) {
        draft.showField(name)
        const field = name === "cc" ? ccField : bccField
        field.input.forceActiveFocus(Qt.TabFocusReason)
    }

    component Line: Rectangle {
        height: Theme.borderWidth
        color: Theme.border
    }

    component Problem: Item {
        id: problem

        required property string fieldName
        readonly property bool shown: view.draft.problemField === fieldName && view.draft.problemText.length > 0

        objectName: fieldName + "Problem"
        width: fields.width
        height: shown ? words.height + 2 * Theme.space8 : 0
        visible: shown
        onShownChanged: if (shown) Accessible.announce(view.draft.problemText, Accessible.Assertive)

        Label {
            id: words

            x: Theme.space16 + view.labelWidth + Theme.space8
            y: Theme.space8
            width: parent.width - x - Theme.space16
            textStyle: Label.Md
            tone: Label.Negative
            text: view.draft.problemText
            wrapMode: Text.Wrap
            Accessible.role: Accessible.AlertMessage
        }

        Line {
            width: parent.width
            anchors.bottom: parent.bottom
        }
    }

    RecipientGroupMenu {
        id: groupMenu

        people: view.parts.chipPeople
    }

    component Field: RecipientField {
        id: field

        width: fields.width
        labelWidth: view.labelWidth
        suggestions: view.parts.suggestions
        problem: view.draft.problemField === fieldName ? view.draft.problemText : ""
        readOnly: view.draft.held
        onMenuRequested: (row, chip, byKeyboard) => groupMenu.showFor(recipients, row, chip, byKeyboard)

        Line {
            width: parent.width
            anchors.bottom: parent.bottom
            visible: field.problem.length === 0
        }
    }

    Connections {
        target: view.draft

        // It is about to leave the screen, or to be thrown away.
        function onSettleWanted() {
            view.settle()
        }

        // The mail goes now: this is the last that is taken.
        function onHeldChanged() {
            if (view.draft.held)
                view.settle()
        }

        // Send stopped because of people in the Bcc of a file.
        function onHiddenWanted() {
            Qt.callLater(hidden.takeFocus)
        }
        function onHiddenPeopleWanted() {
            hidden.showPeople()
        }

        // What has to be put right gets the focus.
        function onProblemTextChanged() {
            if (view.draft.problemText.length === 0)
                return
            const field = view.draft.problemField === "cc" ? ccField
                        : view.draft.problemField === "bcc" ? bccField : toRow
            field.input.forceActiveFocus(Qt.OtherFocusReason)
        }

        function onAskKindChanged() {
            if (view.draft.askKind === "subject")
                view.focusSubject()
            else if (["files", "both", "file"].includes(view.draft.askKind))
                notice.takeKeys(Qt.TabFocusReason)
            else if (view.draft.askKind === "" && view.visible && notice.used && !view.isWriting())
                textPart.focusText(Qt.OtherFocusReason)
            // An address the server can't take is told while one writes, and takes no focus before Send stops there.
            if (view.draft.askKind !== "address")
                notice.used = view.draft.askKind !== "" && view.draft.askKind !== "people"
        }

        function onAskWanted() {
            Qt.callLater(notice.stopHere)
        }
    }

    Connections {
        target: view.parts.protection

        // Send stopped: what the bar says has to be answered first.
        function onBarWanted() {
            Qt.callLater(protectionBar.takeFocus)
        }
        function onHelpWanted(what: string) {
            if (what === "files")
                fileCards.keepFocus(0)
        }
    }

    // --- Whom it is for, and the subject ---------------------------------------------------------
    Flickable {
        id: fields

        anchors.top: fromRow.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        // However many people there are, half of the room stays the text's.
        height: Math.min(contentHeight, Math.max(Theme.controlXl, Math.round((view.height - actionBar.height - protectionBar.height) / 2)))
        contentWidth: width
        contentHeight: rows.height
        boundsBehavior: Flickable.StopAtBounds
        interactive: contentHeight > height
        clip: interactive

        T.ScrollBar.vertical: ScrollBar {}

        // The field in use stays in sight while its lines grow.
        function show(item: Item) {
            const end = item.mapToItem(rows, 0, item.height).y
            if (end > contentY + height)
                contentY = end - height
            else if (end - Theme.controlXl < contentY)
                contentY = Math.max(0, end - Theme.controlXl)
        }

        Column {
            id: rows

            width: fields.width
            onHeightChanged: {
                for (const field of [toRow, ccField, bccField]) {
                    if (field.input.activeFocus)
                        Qt.callLater(fields.show, field)
                }
            }

            Field {
                id: toRow

                objectName: "toField"
                label: "To"
                fieldName: "to"
                recipients: view.parts.to
                focus: true

                trailing: [
                    ToolbarButton {
                        objectName: "showCc"
                        visible: !view.draft.ccShown
                        text: "Cc"
                        shortcut: "Ctrl+Shift+C"
                        // Tab goes on to the subject; the keys show the field.
                        focusPolicy: Qt.NoFocus
                        onClicked: view.showField("cc")
                    },
                    ToolbarButton {
                        objectName: "showBcc"
                        visible: !view.draft.bccShown
                        text: "Bcc"
                        shortcut: "Ctrl+Shift+B"
                        focusPolicy: Qt.NoFocus
                        onClicked: view.showField("bcc")
                    }
                ]
            }
            Problem {
                fieldName: "to"
            }

            Field {
                id: ccField

                objectName: "ccField"
                visible: view.draft.ccShown
                label: "Cc"
                fieldName: "cc"
                recipients: view.parts.cc
            }
            Problem {
                fieldName: "cc"
            }

            Field {
                id: bccField

                objectName: "bccField"
                visible: view.draft.bccShown
                label: "Bcc"
                fieldName: "bcc"
                recipients: view.parts.bcc
            }
            Problem {
                fieldName: "bcc"
            }

            Item {
                width: parent.width
                height: Theme.controlXl
                visible: !view.inline

                Label {
                    id: subjectLabel

                    x: Theme.space16
                    width: Theme.composeLabelWidth
                    anchors.verticalCenter: parent.verticalCenter
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: "Subject"
                    Accessible.ignored: true
                }

                T.TextField {
                    id: subject

                    objectName: "subjectInput"
                    anchors.left: subjectLabel.right
                    anchors.leftMargin: Theme.space8
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.space16
                    anchors.top: parent.top
                    anchors.bottom: parent.bottom
                    padding: 0
                    verticalAlignment: TextInput.AlignVCenter
                    selectByMouse: true
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.textLg
                    font.weight: Theme.weightSemiBold
                    color: Theme.text
                    selectionColor: Theme.textMarked
                    selectedTextColor: Theme.textMarkedOn
                    background: null
                    text: view.draft.subject
                    readOnly: view.draft.held
                    onTextEdited: view.draft.setSubject(text)
                    Keys.onReturnPressed: view.text.focusText(Qt.TabFocusReason)
                    Keys.onEnterPressed: view.text.focusText(Qt.TabFocusReason)

                    FieldMenu {
                        target: subject
                        spelling: true
                    }

                    Accessible.role: Accessible.EditableText
                    Accessible.name: "Subject"
                }

                Line {
                    width: parent.width
                    anchors.bottom: parent.bottom
                }
            }
        }
    }

    // --- What is said once over the text (DESIGN §3.23, §3.24) --------------------------------------
    Loader {
        id: notes

        objectName: "draftNotes"
        active: view.parts.notes !== null
        anchors.top: formatBar.bottom
        anchors.topMargin: Theme.space12
        anchors.left: parent.left
        anchors.leftMargin: Theme.space16
        anchors.right: parent.right
        anchors.rightMargin: Theme.space16
        sourceComponent: ComposeRecovery {
            notes: view.parts.notes
            onFocusLeft: textPart.focusText(Qt.OtherFocusReason)
        }
    }

    // --- A part of the text is missing -----------------------------------------------------------
    NoticeBar {
        id: missing

        readonly property real space: visible ? height + Theme.space12 : 0

        objectName: "textMissing"
        visible: message.length > 0
        anchors.top: formatBar.bottom
        anchors.topMargin: view.noteSpace + Theme.space12
        anchors.left: parent.left
        anchors.leftMargin: Theme.space16
        anchors.right: parent.right
        anchors.rightMargin: Theme.space16
        message: view.draft.textMissing
    }

    // --- A question before sending ---------------------------------------------------------------
    NoticeBar {
        id: notice

        // The focus is or was in it because of a question.
        property bool used: false
        readonly property real space: visible ? height + Theme.space12 : 0

        // Send stopped at what stands here already.
        function stopHere() {
            if (!visible)
                return
            notice.used = true
            notice.takeKeys(Qt.TabFocusReason)
        }

        objectName: "askBar"
        visible: view.draft.askKind.length > 0
        anchors.top: formatBar.bottom
        anchors.topMargin: view.noteSpace + missing.space + Theme.space12
        anchors.left: parent.left
        anchors.leftMargin: Theme.space16
        anchors.right: parent.right
        anchors.rightMargin: Theme.space16
        iconName: view.draft.askKind === "files" ? "attachment" : view.draft.askKind === "people" ? "people" : "warning"
        iconColor: view.draft.askKind === "people" ? Theme.muted : Theme.warning
        message: view.draft.askText
        actionText: view.draft.askAction
        // What cannot be sent as it is has no way round it.
        otherText: ["files", "subject", "both"].includes(view.draft.askKind) ? "Send anyway" : ""
        onActed: {
            if (view.draft.askKind === "subject")
                view.focusSubject()
            else {
                notice.used = true
                view.draft.answerAsk(false)
            }
        }
        onOtherActed: {
            view.settle()
            view.draft.answerAsk(true)
        }
    }

    // --- People in the Bcc of an attached message --------------------------------------------------
    ComposeHidden {
        id: hidden

        readonly property real space: visible ? height + Theme.space12 : 0

        anchors.top: formatBar.bottom
        anchors.topMargin: view.noteSpace + missing.space + notice.space + Theme.space12
        anchors.left: parent.left
        anchors.leftMargin: Theme.space16
        anchors.right: parent.right
        anchors.rightMargin: Theme.space16
        asked: view.draft.hiddenBar ?? null
        people: view.draft.hiddenPeople ?? []
        onActed: (act) => {
            // An answer may send the mail: the core has all of it first.
            if (act !== "show")
                view.settle()
            view.draft.actOnHidden(act)
        }
        onFocusLeft: textPart.focusText(Qt.OtherFocusReason)
    }

    // --- The text --------------------------------------------------------------------------------
    ComposeText {
        id: textPart

        objectName: "composeText"
        linkButton: formatBar.linkButton
        anchors.top: formatBar.bottom
        anchors.topMargin: view.noteSpace + missing.space + notice.space + hidden.space
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: tray.top
        draft: view.draft
        quoteNotice: view.parts.protection?.quote ?? null
        onQuoteNoticeActed: (action) => view.parts.protection.act(action)
        paddingHorizontal: view.inline ? Theme.space16 : Theme.space24
        paddingVertical: view.inline ? Theme.space14 : Theme.space18
    }

    FormatBar {
        id: formatBar

        objectName: "formatBar"
        anchors.top: fields.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        area: textPart.current
        onLinkRequested: textPart.openLinkPanel()
        onPictureRequested: view.draft.choosePicture()
    }

    Line {
        anchors.left: formatBar.left
        anchors.right: formatBar.right
        anchors.bottom: formatBar.bottom
    }

    // --- The files -------------------------------------------------------------------------------
    Item {
        id: tray

        objectName: "attachmentTray"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        visible: view.parts.files.count > 0
        // Without scrolling. In the reading pane the view's own height comes of it, so it must not come of that.
        readonly property real naturalHeight: visible ? cards.height + 2 * Theme.space12 : 0
        // Many files scroll, so the text keeps its room.
        height: visible ? Math.min(naturalHeight, Math.max(Theme.controlXl, Math.round(view.height / 4)) + 2 * Theme.space12) : 0

        Line {
            width: parent.width
        }

        Flickable {
            anchors.fill: parent
            anchors.topMargin: Theme.space12
            anchors.bottomMargin: Theme.space12
            contentWidth: width
            contentHeight: cards.height
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentHeight > height
            clip: interactive

            T.ScrollBar.vertical: ScrollBar {}

            Flow {
                id: cards

                readonly property real room: tray.width - 2 * Theme.space16
                // As many beside each other as fit, 240 to 300 wide.
                readonly property int across: Math.max(1, Math.floor((room + spacing)
                                                       / (Theme.scaled(Theme.composeAttachmentMinWidth) + spacing)))

                x: Theme.space16
                width: room
                spacing: Theme.space10

                Repeater {
                    id: fileCards

                    // The keyboard goes from a file that left to the one in its place, or back to the text.
                    function keepFocus(place: int) {
                        const next = itemAt(Math.min(place, count - 1)) as AttachmentCard
                        if (next)
                            next.focusRemove(Qt.TabFocusReason)
                        else
                            textPart.focusText(Qt.OtherFocusReason)
                    }

                    model: view.parts.files
                    onItemRemoved: (index, item) => {
                        if ((item as AttachmentCard)?.inUse)
                            Qt.callLater(keepFocus, index)
                    }

                    delegate: AttachmentCard {
                        objectName: "file" + index
                        width: Math.min(Theme.scaled(Theme.composeAttachmentMaxWidth),
                                        Math.max(Theme.scaled(Theme.attachmentCardWidth),
                                                 Math.floor((cards.room - (cards.across - 1) * cards.spacing) / cards.across)),
                                        cards.room)
                        narrow: view.width < Theme.composeLabelsMinWidth
                        onRemoveRequested: view.parts.files.removeRow(index)
                        onRetryRequested: view.parts.files.tryAgain(index)
                    }
                }
            }
        }

        // What was wrong already when the draft was opened, once its window has the keyboard.
        property string untold: view.parts.files.problems

        function tell() {
            if (untold.length > 0 && Window.active) {
                Accessible.announce(untold)
                untold = ""
            }
        }

        Window.onActiveChanged: Qt.callLater(tell)
        Component.onCompleted: Qt.callLater(tell)

        Connections {
            target: view.parts.files

            function onAnnouncement(text: string) {
                tray.Accessible.announce(text)
            }
        }

        Accessible.role: Accessible.List
        Accessible.name: "Attached files"
    }

    // --- Send and the rest -------------------------------------------------------------------------
    ComposeActionBar {
        id: actionBar

        objectName: "actionBar"
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        draft: view.draft
        protection: view.parts.protection
        inline: view.inline
        onSendRequested: view.send()
        onPopOutRequested: view.popOut()

        Line {
            width: parent.width
            anchors.bottom: parent.bottom
        }
    }

    // --- Who can read it (DESIGN §3.40) ------------------------------------------------------------
    ComposeProtection {
        id: protectionBar

        objectName: "protectionBar"
        anchors.top: actionBar.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        protection: view.parts.protection
        // What it was about is settled: Send is next, and takes a press of its own.
        onFocusLeft: actionBar.sendButton.takeKeys(Qt.TabFocusReason)
    }

    ComposeFrom {
        id: fromRow

        objectName: "fromRow"
        anchors.top: protectionBar.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        visible: !view.inline
        height: visible ? implicitHeight : 0
        draft: view.draft
        onSignaturesRequested: view.signaturesRequested()

        Line {
            width: parent.width
            anchors.bottom: parent.bottom
        }
    }

    ComposeDropArea {
        id: drop

        objectName: "dropArea"
        anchors.fill: parent
        placesTop: formatBar.y + formatBar.height
        // Qt 6.12.0 hands a signal's `var` list on as an empty one where a list of strings is taken; one
        // that is made here arrives (6.11.3 and 6.12.1 take both).
        onFilesDropped: (urls, inText) => view.draft.attachUrls(Array.from(urls, String), inText)
    }

    Shortcut {
        sequences: ["Ctrl+Return", "Ctrl+Enter", "Alt+S"]
        enabled: view.listening
        onActivated: view.send()
    }
    Shortcut {
        sequence: "Ctrl+S"
        enabled: view.listening
        onActivated: view.saveNow()
    }
    Shortcut {
        sequence: "Ctrl+Shift+D"
        // A Mac's program for mail sends with it (DESIGN §4.7).
        enabled: view.listening && !OwnKeys.mac
        onActivated: view.draft.discard()
    }
    Shortcut {
        sequence: "Ctrl+Shift+Y"
        enabled: view.listening && (view.parts.protection?.can ?? false)
        onActivated: actionBar.encryptButton.toggle()
    }
    Shortcut {
        sequence: "Ctrl+Shift+A"
        enabled: view.listening
        onActivated: view.draft.attachFiles()
    }
    Shortcut {
        sequence: "Ctrl+Shift+C"
        enabled: view.listening
        onActivated: view.showField("cc")
    }
    Shortcut {
        sequence: "Ctrl+Shift+B"
        enabled: view.listening
        onActivated: view.showField("bcc")
    }

    Accessible.role: Accessible.Pane
    Accessible.name: draft.subject.length > 0 ? draft.subject : "New message"
}
