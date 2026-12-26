pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// An account's own page (DESIGN §3.35), inside Settings → Accounts: its line, its rows with what changes them, and what
// works with it. The words are the core's (`AccountPage`, ARCHITECTURE §9.2).
SettingsPage {
    id: page

    required property var account

    // The core opens the card for it; `title` is what the dialog is called.
    signal cardRequested(string action, string title)
    // Before it is closed: what was typed is kept.
    signal leaving()

    function press(action: string, title: string, button: Item) {
        if (action === "labels") {
            labelsPanel.openUnder(button, (button as Button)?.visualFocus ?? false)
            return
        }
        if (action === "own-client" && page.account.question.text.length > 0) {
            if ((button as Button)?.visualFocus ?? false)
                leavingQuestion.openFromKeyboard()
            else
                leavingQuestion.openFromPointer()
            return
        }
        page.asking = button
        page.cardRequested(action, title)
        page.account.press(action)
    }

    // The button that opened a card, and once it closed the row that waits for its button: while its server is asked the row has none, and
    // the keyboard fell to somewhere else in the dialog. It comes back with the button, unless the user has moved on from there.
    property Item asking: null
    property string awaited: ""
    property Item fellTo: null
    readonly property Item keyboard: Window.activeFocusItem

    // Qt gives a new button the focus by itself when the one before was the last in the page, and shows no ring then: that is no way on.
    onKeyboardChanged: if (keyboard !== fellTo && !isIn(rowOf(page.column, awaited))) awaited = ""

    function isIn(row: Item): bool {
        for (let one = keyboard; one && row; one = one.parent) {
            if (one === row)
                return true
        }
        return false
    }

    function returnTo(action: string) {
        // Still there: it has the keyboard again already.
        if (asking)
            return
        fellTo = keyboard
        awaited = action
        giveBack((rowOf(page.column, action)?.controlItem as Loader)?.item as Item)
    }

    function giveBack(button: Item) {
        if (awaited.length === 0 || !button)
            return
        awaited = ""
        button.forceActiveFocus(Qt.TabFocusReason)
        // Qt may have put it there already, with a reason of its own.
        const control = button as T.Control
        if (control)
            control.focusReason = Qt.TabFocusReason
    }

    title: account.title
    backText: "Accounts"

    Label {
        objectName: "accountLine"
        width: parent.width
        bottomPadding: Theme.space12
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: page.account.line
    }

    // What the user has to look at (`AccountPage.notice`).
    Rectangle {
        objectName: "accountNotice"
        width: parent.width
        visible: page.account.notice.title.length > 0
        implicitHeight: noticeWords.implicitHeight + 2 * Theme.space12
        radius: Theme.radiusCard
        color: Theme.window
        border.width: Theme.borderWidth
        border.color: Theme.border

        Icon {
            x: Theme.roomyBoxPaddingHorizontal
            y: Theme.space12 + Math.round((Theme.textBaseLine - height) / 2)
            glyph: "info"
            color: Theme.muted
        }

        Column {
            id: noticeWords

            x: Theme.roomyBoxPaddingHorizontal + Theme.icon + Theme.space12
            y: Theme.space12
            width: parent.width - x - Theme.roomyBoxPaddingHorizontal
            spacing: Theme.space4

            Label {
                width: parent.width
                textStyle: Label.Base
                weight: Theme.weightSemiBold
                wrapMode: Text.Wrap
                text: page.account.notice.title
                Accessible.role: Accessible.Heading
            }
            Label {
                width: parent.width
                bottomPadding: Theme.space6
                textStyle: Label.Paragraph
                tone: Label.Soft
                wrapMode: Text.Wrap
                text: page.account.notice.text
            }
            Button {
                objectName: "noticeButton"
                size: Button.Small
                text: page.account.notice.button
                onClicked: page.press(page.account.notice.action, page.account.notice.title, this)
            }
        }

        Accessible.role: Accessible.Grouping
        Accessible.name: page.account.notice.title
    }

    Column {
        width: parent.width

        Repeater {
            id: rows

            // The rows stay when what they say changes, and the keyboard stays where it is.
            model: page.account.rows.length

            delegate: SettingRow {
                id: row

                required property int index
                readonly property var modelData: page.account.rows[index] ?? ({ action: "", title: "", line: "", button: "", warning: false, control: "button", value: "", checked: false, choices: [] })

                objectName: "accountSetting" + index
                width: parent?.width ?? 0
                settingId: modelData.action
                name: modelData.title
                note: modelData.warning ? "" : modelData.line
                warning: modelData.warning ? modelData.line : ""
                last: index === rows.count - 1 && !contactsRow.visible

                Loader {
                    sourceComponent: row.modelData.control === "text" ? nameField
                                     : row.modelData.control === "check" ? checkBox
                                     : row.modelData.control === "choice" ? choiceButton
                                     : row.modelData.button.length > 0 ? changeButton : null
                }

                Component {
                    id: changeButton

                    Button {
                        id: changer

                        objectName: "change-" + row.modelData.action
                        focus: true
                        size: Button.Small
                        text: row.modelData.button
                        Accessible.name: row.modelData.button + " " + row.modelData.title
                        onClicked: page.press(row.modelData.action, row.modelData.title, changer)
                        Component.onCompleted: {
                            if (page.awaited.length > 0 && page.awaited === row.modelData.action)
                                Qt.callLater(page.giveBack, changer)
                        }
                    }
                }

                Component {
                    id: checkBox

                    CheckBox {
                        objectName: "check-" + row.modelData.action
                        focus: true
                        showText: true
                        text: row.modelData.value
                        value: row.modelData.checked ? CheckMark.On : CheckMark.Off
                        Accessible.description: row.modelData.title
                        onToggleRequested: page.account.check(row.modelData.action, !row.modelData.checked)
                    }
                }

                Component {
                    id: choiceButton

                    SelectButton {
                        id: chooser

                        objectName: "choose-" + row.modelData.action
                        focus: true
                        small: true
                        implicitWidth: Theme.scaled(Theme.settingChoiceWidth)
                        text: row.modelData.value
                        spokenName: row.modelData.title + ": " + text
                        open: choices.visible
                        onClicked: choices.show(row.modelData.choices.map((one, at) => ({
                            command: String(at), text: one, keys: "", destructive: false, group: "", marked: one === row.modelData.value
                        })), chooser, null, visualFocus, false)

                        ActionsMenu {
                            id: choices

                            objectName: "rowChoices"
                            name: row.modelData.title
                            onChosen: (at) => page.account.choose(row.modelData.action, Number(at))
                        }
                    }
                }

                // It holds when it is left or `Enter` is pressed, as every setting that is typed.
                Component {
                    id: nameField

                    TextField {
                        id: nameInput

                        readonly property string kept: row.modelData.value

                        function keep() {
                            if (text !== kept)
                                page.account.rename(text)
                        }

                        objectName: "accountName"
                        focus: true
                        implicitWidth: Theme.scaled(Theme.settingWordsLeast)
                        text: kept
                        input.Accessible.name: row.modelData.title
                        input.maximumLength: 256
                        onKeptChanged: text = kept
                        input.onEditingFinished: keep()

                        Connections {
                            target: page

                            function onLeaving() {
                                nameInput.keep()
                            }
                        }
                    }
                }
            }
        }
    }

    // The account's own servers for the calendar and contacts would leave it (DESIGN §3.35).
    ConfirmDialog {
        id: leavingQuestion

        objectName: "leavingQuestion"
        title: page.account.question.title
        message: page.account.question.text
        actionText: page.account.question.act
        onConfirmed: {
            page.cardRequested("own-client", page.account.notice.title)
            page.account.press("own-client-anyway")
        }
    }

    // Which labels the folder list shows: each holds at once, and the panel stays for the next one.
    PickerPopup {
        id: labelsPanel

        objectName: "labelsPanel"
        name: "Labels in the folder list"
        width: Theme.pickerWidth
        padding: Theme.menuPadding
        initialFocusItem: labelsList.field
        onAboutToShow: labelsList.start()
        onClosed: page.account.findLabels("")

        contentItem: PickersLabels {
            id: labelsList

            name: labelsPanel.name
            boxes: true
            rows: page.account.labels
            emptyText: page.account.labelsEmpty
            maximumHeight: Math.min(Theme.pickerRows * (Theme.menuRowHeight + Theme.menuGap), labelsPanel.roomBelow)
            onSearched: (text) => page.account.findLabels(text)
            onChosen: (row) => page.account.toggleLabel(row)
            onAllChosen: (shown) => page.account.showLabels(shown)
        }

        // What the window leaves the list between the field and the two buttons.
        readonly property real roomBelow: {
            const window = parent ? parent.Window.window : null
            return window ? Math.max(3 * Theme.menuRowHeight, window.height - 2 * margins - 5 * Theme.menuRowHeight)
                          : Number.MAX_VALUE
        }
    }

    SettingRow {
        id: contactsRow

        objectName: "accountContacts"
        visible: page.account.contactsOffered ?? false
        width: parent.width
        settingId: "contacts"
        name: "Contacts"
        note: "Show this account's contacts in my-mail. When this is off, they stay on the server."
        last: true

        Switch {
            objectName: "showContacts"
            text: "Contacts"
            note: contactsRow.note
            on: page.account.contactsShown ?? false
            onToggleRequested: (on) => page.account.setContactsShown(on)
        }
    }

    NoticeBar {
        objectName: "accountProblem"
        width: parent.width
        visible: message.length > 0
        message: page.account.problem
    }

    Label {
        visible: page.account.problem.length > 0 && text.length > 0
        width: parent.width
        textStyle: Label.Mono
        tone: Label.Muted
        wrapMode: Text.WrapAnywhere
        text: page.account.details
    }

    SettingsHeading {
        id: heading

        visible: page.account.works.length > 0
        text: "What works with this account"
    }

    // Two columns, the first half in the first; one where there is less room.
    Grid {
        id: works

        readonly property bool narrow: width < Theme.scaled(Theme.settingWordsLeast) * 2

        objectName: "accountWorks"
        width: parent.width
        visible: page.account.works.length > 0
        topPadding: Theme.space6
        // The rows decide; there is always a column for what is left.
        columns: 16
        rows: Math.max(1, Math.ceil(page.account.works.length / (narrow ? 1 : 2)))
        flow: Grid.TopToBottom
        rowSpacing: Theme.space6
        columnSpacing: Theme.space16

        Repeater {
            model: page.account.works

            delegate: Item {
                id: work

                required property int index
                required property var modelData

                objectName: "works" + index
                width: works.narrow ? works.width : Math.floor((works.width - works.columnSpacing) / 2)
                implicitHeight: words.implicitHeight

                Icon {
                    y: Math.round((Theme.noteLine - height) / 2)
                    glyph: work.modelData.works ? "check" : "minus"
                    color: work.modelData.works ? Theme.positive : Theme.muted
                }
                Label {
                    id: words

                    x: Theme.icon + Theme.space8
                    width: parent.width - x
                    textStyle: Label.Note
                    tone: work.modelData.works ? Label.Normal : Label.Muted
                    wrapMode: Text.Wrap
                    text: work.modelData.text
                    Accessible.ignored: true
                }

                Accessible.role: Accessible.ListItem
                Accessible.name: modelData.text + ", " + (modelData.works ? "yes" : "no")
            }
        }

        Accessible.role: Accessible.List
        Accessible.name: heading.text
    }

    Label {
        width: parent.width
        topPadding: Theme.space8
        visible: page.account.works.some(one => !one.works)
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: "What isn't there is what the server doesn't offer. my-mail leaves those parts out for this account."
    }
}
