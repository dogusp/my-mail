pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import MyMail

// Bringing in mail, calendars and contacts from files, step by step (DESIGN §3.43): looking through the file, its password, what Gmail's labels mean, what is in it,
// where to, Microsoft's permission, the card about IMAP, and how it ended. It is there as long as the core has a step (`MailFiles.step`), from
// wherever that began; the core writes the words. `Esc` closes it, and what was only looked through is given up.
Dialog {
    id: dialog

    required property var files
    required property var signIn

    readonly property string step: files.step
    readonly property bool asking: step === "asking"
    // The two that are cards of the sign-in's size.
    readonly property bool wide: asking || step === "not-allowed"
    readonly property alias confirm: question
    readonly property alias browserCard: card

    readonly property var firstOfStep: ({
        "password": password.input, "labels": labels, "what": folders, "where": account, "asking": card
    })

    // The list of the step, with its place.
    readonly property FilesPlace listPlace: step === "what" ? folderPlace : step === "labels" ? labelPlace
                                          : step === "result" && losses.count > 0 ? lossPlace : null

    function buttonOf(id: string): Item {
        for (let at = 0; at < buttons.count; ++at) {
            const button = buttons.itemAt(at) as StepButton
            if (button && button.modelData.id === id)
                return button
        }
        return null
    }

    // The first thing of the step that takes the keyboard.
    function first(): Item {
        if (step === "not-allowed" && steps.count > 0)
            return (steps.itemAt(0) as StepRow)?.button ?? null
        if (step === "asking")
            return card.firstActionOf(card.signInState)
        return firstOfStep[step] ?? buttons.itemAt(0)
    }

    function focusFirst(reason: int) {
        const item = first()
        if (item && visible)
            item.forceActiveFocus(reason)
    }

    // Only while nothing in the step has the keyboard yet.
    function settle() {
        if (contentItem.Window.activeFocusItem === start)
            focusFirst(keyboardFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }

    function follow() {
        // One that comes while the last fades away opens it again.
        if (step.length > 0 && (!visible || keeper.leaving)) {
            const isBack = visible
            openFromKeyboard()
            // The last step's part had the keys, and is hidden now.
            if (isBack)
                Qt.callLater(() => dialog.focusFirst(Qt.TabFocusReason))
        } else if (step.length === 0 && visible) {
            close()
        } else if (visible) {
            page.contentY = 0
            folders.currentIndex = 0
            labels.currentIndex = 0
            Qt.callLater(() => {
                dialog.focusFirst(dialog.keyboardFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
                dialog.say()
            })
        }
    }

    signal announced(string text)

    function say() {
        const words = [files.title, files.text, step === "not-allowed" ? files.busy : ""].filter(part => part.length > 0).join(". ")
        if (words.length === 0 || asking)
            return
        contentItem.Accessible.announce(words)
        announced(words)
    }

    title: files.title
    header: null
    preferredWidth: wide ? Theme.signInCardWidth : Theme.keyDialogWidth
    preferredHeight: asking ? card.implicitHeight
                   : Math.min(Theme.importDialogMost,
                              Math.max(Theme.importDialogHeight, body.implicitHeight + (listPlace ? listPlace.most - listPlace.least : 0) + foot.height + 2 * Theme.space24 + Theme.space16))
    initialFocusItem: start

    onStepChanged: {
        password.text = ""
        follow()
    }
    // With the dialog's own focus, not at the end of its fade: by then Tab may have gone on.
    onActiveFocusChanged: Qt.callLater(dialog.settle)
    onOpened: {
        settle()
        say()
    }
    // Esc: the browser isn't waited for any more, and the core gives up what it looked through.
    onClosed: {
        password.text = ""
        question.close()
        if (step.length > 0)
            files.close()
    }
    Component.onCompleted: follow()

    contentItem: FocusScope {
        implicitWidth: dialog.preferredWidth
        implicitHeight: dialog.preferredHeight
        // From the buttons too, which stand under what scrolls.
        Keys.onPressed: (event) => event.accepted = (dialog.asking ? cardPage : page).scrollWith(event)

        // The keyboard begins here, until the step is there: the scope itself would give it to what had it when the dialog
        // was closed, which can be on another step.
        Item {
            id: start
        }

        // --- Microsoft's permission, in the browser card of §3.3 ----------------------------------------------

        ScrollPage {
            id: cardPage

            anchors.fill: parent
            visible: dialog.asking
            followed: card
            contentHeight: Math.max(height, card.implicitHeight)

            SignInCard {
                id: card

                width: cardPage.width
                height: cardPage.contentHeight
                signIn: dialog.signIn
                framed: false
                narrow: dialog.narrow
            }
        }

        // --- Every other step ---------------------------------------------------------------------------------

        ScrollPage {
            id: page

            objectName: "filesPage"
            anchors.fill: parent
            anchors.bottomMargin: foot.height + Theme.space24 + Theme.space16
            visible: !dialog.asking
            followed: body
            contentHeight: Math.max(height, body.implicitHeight + Theme.space24)

            ColumnLayout {
                id: body

                x: Theme.space24
                y: Theme.space24
                width: page.width - 2 * x
                // A list takes what is left, as far as it needs it.
                height: implicitHeight + (dialog.listPlace
                                          ? Math.max(0, Math.min(dialog.listPlace.most - dialog.listPlace.least, page.height - y - implicitHeight)) : 0)
                spacing: Theme.space12

                CardBack {
                    buttonName: "filesBack"
                    visible: dialog.files.canGoBack
                    enabled: !dialog.files.isStarting
                    onClicked: dialog.files.act("back")
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.space10

                    Icon {
                        objectName: "filesSign"
                        Layout.alignment: Qt.AlignTop
                        Layout.topMargin: Theme.space4
                        visible: glyph.length > 0
                        glyph: dialog.files.sign
                        size: Theme.iconLg
                        color: dialog.files.sign === "warning" ? Theme.warning
                             : dialog.files.sign === "error" ? Theme.negative : Theme.muted
                    }
                    AnyScriptLabel {
                        objectName: "filesTitle"
                        Layout.fillWidth: true
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Xl
                        wrapMode: Text.Wrap
                        text: dialog.files.title
                        Accessible.role: Accessible.Heading
                    }
                }

                // The accounts and the folders.
                Label {
                    Layout.fillWidth: true
                    visible: account.visible
                    textStyle: Label.Sm
                    tone: Label.Muted
                    text: "Account"
                    Accessible.ignored: true
                }
                DropDown {
                    id: account

                    objectName: "filesAccount"
                    Layout.fillWidth: true
                    Layout.topMargin: Theme.space4 - body.spacing
                    visible: dialog.step === "where"
                    enabled: !dialog.files.isStarting
                    menuLeft: true
                    menuWidth: Math.max(Theme.menuWidth, width)
                    name: "Account"
                    choices: dialog.files.accounts
                    currentIndex: dialog.files.account
                    invalid: problem.length > 0
                    problem: dialog.files.problem
                    onChosen: (index) => dialog.files.selectAccount(index)
                }
                Label {
                    objectName: "filesProblem"
                    Layout.fillWidth: true
                    Layout.topMargin: Theme.space4 - body.spacing
                    visible: account.visible && text.length > 0
                    textStyle: Label.Sm
                    tone: Label.Negative
                    wrapMode: Text.Wrap
                    text: dialog.files.problem
                }
                Label {
                    Layout.fillWidth: true
                    visible: folder.visible
                    textStyle: Label.Sm
                    tone: Label.Muted
                    text: "In the folder"
                    Accessible.ignored: true
                }
                DropDown {
                    id: folder

                    objectName: "filesFolder"
                    Layout.fillWidth: true
                    Layout.topMargin: Theme.space4 - body.spacing
                    visible: dialog.step === "where" && dialog.files.folders.length > 0
                    enabled: !dialog.files.isStarting && dialog.files.account >= 0
                    menuLeft: true
                    menuWidth: Math.max(Theme.menuWidth, width)
                    name: "In the folder"
                    choices: dialog.files.folders
                    currentIndex: dialog.files.folder
                    Accessible.description: dialog.files.text
                    onChosen: (index) => dialog.files.selectFolder(index)
                }

                AnyScriptLabel {
                    objectName: "filesText"
                    Layout.fillWidth: true
                    Layout.topMargin: folder.visible ? Theme.space4 - body.spacing : 0
                    horizontalAlignment: Text.AlignLeft
                    visible: text.length > 0
                    textStyle: folder.visible ? Label.Sm : Label.Paragraph
                    tone: folder.visible ? Label.Muted : Label.Soft
                    wrapMode: Text.Wrap
                    text: dialog.files.text
                }

                // Where the mail, the events and the contacts go.
                Repeater {
                    model: dialog.files.places

                    delegate: FilesLine {
                        required property int index
                        required property var modelData

                        objectName: "filesGoes" + index
                        Layout.fillWidth: true
                        sign: modelData.sign
                        text: modelData.text
                    }
                }

                // --- Waiting ----------------------------------------------------------------------------------

                RowLayout {
                    Layout.fillWidth: true
                    visible: dialog.step === "looking"
                    spacing: Theme.space10

                    Spinner {
                        running: parent.visible
                    }
                    Label {
                        objectName: "filesBusy"
                        Layout.fillWidth: true
                        textStyle: Label.Base
                        tone: Label.Soft
                        wrapMode: Text.Wrap
                        text: dialog.files.busy
                    }
                }
                ProgressBar {
                    objectName: "filesProgress"
                    Layout.fillWidth: true
                    visible: dialog.step === "looking" && dialog.files.progress >= 0
                    value: dialog.files.progress
                    name: dialog.files.busy
                }

                // --- The password -----------------------------------------------------------------------------

                TextField {
                    id: password

                    objectName: "filesPassword"
                    Layout.fillWidth: true
                    visible: dialog.step === "password"
                    secret: true
                    label: "Password of the file"
                    problem: visible ? dialog.files.problem : ""
                    onAccepted: dialog.unlock()
                    onProblemChanged: if (problem.length > 0) {
                        input.selectAll()
                        input.forceActiveFocus(Qt.OtherFocusReason)
                    }
                }

                // --- The way at Outlook.com, or the message for the company -----------------------------------

                Repeater {
                    id: steps

                    model: dialog.files.steps

                    delegate: StepRow {
                        required property int index
                        required property var modelData

                        objectName: "filesStep" + index
                        Layout.fillWidth: true
                        number: index + 1
                        text: modelData.text
                        words: modelData.words
                        more: modelData.more
                        opens: modelData.opens
                        onOpenRequested: dialog.files.act("open-page")
                    }
                }
                Label {
                    objectName: "filesSoFar"
                    Layout.fillWidth: true
                    visible: dialog.step === "not-allowed"
                    textStyle: Label.Paragraph
                    tone: Label.Soft
                    wrapMode: Text.Wrap
                    text: dialog.files.busy
                }
                Label {
                    Layout.fillWidth: true
                    visible: toIt.visible
                    textStyle: Label.Paragraph
                    tone: Label.Soft
                    wrapMode: Text.Wrap
                    text: "Send this to your IT team:"
                }
                Rectangle {
                    id: toIt

                    objectName: "filesMessage"
                    Layout.fillWidth: true
                    visible: dialog.step === "not-allowed" && dialog.files.message.length > 0
                    implicitHeight: itWords.implicitHeight + 2 * Theme.roomyBoxPaddingVertical
                    radius: Theme.radiusCard
                    color: Theme.window
                    border.width: Theme.borderWidth
                    border.color: Theme.border

                    CardMessage {
                        id: itWords

                        x: Theme.roomyBoxPaddingHorizontal
                        y: Theme.roomyBoxPaddingVertical
                        width: parent.width - 2 * x
                        text: dialog.files.message
                    }
                }

                // --- How it ended -----------------------------------------------------------------------------

                Repeater {
                    model: dialog.files.lines

                    delegate: FilesLine {
                        required property int index
                        required property var modelData

                        objectName: "filesLine" + index
                        Layout.fillWidth: true
                        sign: modelData.sign
                        text: modelData.text
                        more: modelData.more
                    }
                }

                // --- What there is to know, over a list ---------------------------------------------------------

                Repeater {
                    id: notes

                    model: dialog.files.notes

                    delegate: FilesNote {
                        required property int index
                        required property var modelData

                        objectName: "filesNote" + index
                        Layout.fillWidth: true
                        note: modelData
                        onActed: (id) => dialog.files.act(id)
                    }
                }

                // --- The lists --------------------------------------------------------------------------------

                FilesPlace {
                    id: folderPlace

                    objectName: "filesFolderCard"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    visible: dialog.step === "what"

                    FilesFolders {
                        id: folders

                        anchors.fill: parent
                        files: dialog.files
                        model: MailFilesList {
                            show: "folders"
                        }
                    }
                }
                FilesPlace {
                    id: labelPlace

                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.leftMargin: -Theme.space8
                    Layout.rightMargin: -Theme.space8
                    framed: false
                    leastRows: 3 * Theme.menuRowTall
                    visible: dialog.step === "labels"

                    FilesLabels {
                        id: labels

                        anchors.fill: parent
                        files: dialog.files
                        model: MailFilesList {
                            show: "labels"
                        }
                    }
                }
                FilesPlace {
                    id: lossPlace

                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    leastRows: 4 * Theme.controlMd
                    visible: dialog.step === "result" && losses.count > 0

                    FilesLosses {
                        id: losses

                        anchors.fill: parent
                        files: dialog.files
                        model: MailFilesList {
                            show: "losses"
                        }
                    }
                }

                // Under the list, or the words about how it comes in.
                Repeater {
                    model: dialog.step === "not-allowed" || dialog.files.message.length === 0 ? [] : dialog.files.message.split("\n")

                    delegate: Label {
                        required property int index
                        required property string modelData

                        objectName: "filesUnder" + index
                        Layout.fillWidth: true
                        textStyle: Label.Note
                        tone: Label.Muted
                        wrapMode: Text.Wrap
                        text: modelData
                    }
                }

                CardDetails {
                    objectName: "filesDetails"
                    Layout.fillWidth: true
                    visible: text.length > 0
                    text: dialog.files.details
                    onCopyRequested: dialog.files.act("copy-details")
                }
            }
        }

        Flow {
            id: foot

            objectName: "filesFoot"
            visible: !dialog.asking
            x: Theme.space24
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.space24
            width: parent.width - 2 * x
            spacing: Theme.space8

            Repeater {
                id: buttons

                // They stay, with the keyboard on them, when only one of them can't be pressed any more.
                model: dialog.files.buttons.length

                delegate: StepButton {}
            }
        }
    }

    component StepButton: Button {
        id: button

        required property int index
        readonly property var modelData: dialog.files.buttons[index] ?? ({ id: "", text: "", primary: false, link: false, enabled: false })

        objectName: "files-" + modelData.id
        variant: modelData.primary ? Button.Primary : modelData.link ? Button.Link : Button.Secondary
        text: modelData.id === "copy" && copied.running ? "Copied" : modelData.text
        enabled: modelData.enabled
        onClicked: {
            if (dialog.step === "password" && modelData.id === "continue") {
                dialog.unlock()
                return
            }
            if (modelData.id === "copy")
                copied.restart()
            dialog.files.act(modelData.id)
        }

        Timer {
            id: copied

            interval: Theme.copiedFeedback
        }
    }

    // The field forgets the password as soon as the core has it.
    function unlock() {
        const typed = password.text
        password.text = ""
        files.unlock(typed)
    }

    // "Remove what came in?": nothing brings the messages back.
    ConfirmDialog {
        id: question

        objectName: "filesQuestion"
        readonly property string asked: dialog.files.question

        title: "Remove what came in?"
        message: asked
        actionText: "Remove them"
        cancelText: "Keep them"
        cancelPrimary: true
        onAskedChanged: {
            if (asked.length > 0 && !visible)
                openFromKeyboard()
            else if (asked.length === 0 && visible)
                close()
        }
        onConfirmed: dialog.files.answer(true)
        onClosed: if (asked.length > 0) dialog.files.answer(false)
    }
}
