pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import MyMail

// Saving mail, calendars and contacts as files (DESIGN §3.43), in two steps: what ("Save as files"), then as what and where
// ("As what?"). Only mail has a choice of files; without any the second step asks for the place alone. It is there as long as the core has a step (`saving.step`); the core writes the words and counts. `Esc` closes it.
Dialog {
    id: dialog

    // ARCHITECTURE §9.16, "Saving".
    required property var saving

    readonly property bool choosing: saving.step === "what"
    readonly property bool asksKind: !choosing && saving.kind >= 0
    readonly property alias dayPopup: dayPicker

    signal announced(string text)

    function first(): Item {
        return choosing ? account : asksKind ? kinds : placeChoose
    }

    function focusFirst() {
        if (visible)
            first().forceActiveFocus(keyboardFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }

    // Only while nothing in the step has the keyboard yet.
    function settle() {
        if (contentItem.Window.activeFocusItem === start)
            focusFirst()
    }

    function say() {
        contentItem.Accessible.announce(title)
        announced(title)
    }

    function follow() {
        // One that comes while the last fades away opens it again.
        if (saving.step.length > 0 && (!visible || keeper.leaving)) {
            const isBack = visible
            openFromKeyboard()
            // The last step's part had the keys, and is hidden now.
            if (isBack)
                Qt.callLater(dialog.focusFirst)
        } else if (saving.step.length === 0 && visible) {
            close()
        } else if (visible) {
            page.contentY = 0
            Qt.callLater(() => {
                dialog.focusFirst()
                dialog.say()
            })
        }
    }

    title: asksKind ? "As what?" : "Save as files"
    header: null
    preferredWidth: Theme.keyDialogWidth
    preferredHeight: Math.min(Theme.importDialogMost,
                              Math.max(Theme.importDialogHeight, body.implicitHeight + (place.visible ? place.most - place.least : 0) + foot.height + 2 * Theme.space24 + Theme.space16))
    initialFocusItem: start

    onActiveFocusChanged: Qt.callLater(dialog.settle)
    onOpened: {
        settle()
        say()
    }
    onClosed: {
        dayPicker.close()
        if (saving.step.length > 0)
            saving.act("close")
    }
    Connections {
        target: dialog.saving

        function onStepChanged() {
            dialog.follow()
        }
    }
    Component.onCompleted: follow()

    // "The beginning" or "Today", or a day of the month that opens under it.
    component End: DropDown {
        id: end

        required property string which

        objectName: "save-" + which
        small: true
        menuLeft: true
        choices: [which === "first" ? "The beginning" : "Today", "Choose a date…"]
        onChosen: (index) => {
            if (index === 0) {
                dialog.saving.clearDay(which)
                return
            }
            dialog.saving.day.open(which)
            // The menu gives the keyboard back first.
            Qt.callLater(() => dayPicker.openUnder(end, true))
        }
    }

    contentItem: FocusScope {
        implicitWidth: dialog.preferredWidth
        implicitHeight: dialog.preferredHeight
        // From the buttons too, which stand under what scrolls.
        Keys.onPressed: (event) => event.accepted = page.scrollWith(event)

        // The keyboard begins here, until the step is there: the scope itself would give it to what had it when the dialog
        // was closed, which can be on another step.
        Item {
            id: start
        }

        ScrollPage {
            id: page

            objectName: "savePage"
            anchors.fill: parent
            anchors.bottomMargin: foot.height + Theme.space24 + Theme.space16
            followed: body
            contentHeight: Math.max(height, body.implicitHeight + Theme.space24)

            ColumnLayout {
                id: body

                x: Theme.space24
                y: Theme.space24
                width: page.width - 2 * x
                // The list takes what is left, as far as it needs it.
                height: implicitHeight + (place.visible ? Math.max(0, Math.min(place.most - place.least, page.height - y - implicitHeight)) : 0)
                spacing: Theme.space12

                CardBack {
                    buttonName: "saveBack"
                    visible: !dialog.choosing
                    onClicked: dialog.saving.act("back")
                }
                Label {
                    objectName: "saveTitle"
                    Layout.fillWidth: true
                    textStyle: Label.Xl
                    wrapMode: Text.Wrap
                    text: dialog.title
                    Accessible.role: Accessible.Heading
                }

                // --- What -------------------------------------------------------------------------------------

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

                    objectName: "saveAccount"
                    Layout.fillWidth: true
                    Layout.topMargin: Theme.space4 - body.spacing
                    visible: dialog.choosing
                    menuLeft: true
                    menuWidth: Math.max(Theme.menuWidth, width)
                    name: "Account"
                    choices: dialog.saving.accounts
                    currentIndex: dialog.saving.account
                    onChosen: (index) => dialog.saving.selectAccount(index)
                }
                FilesPlace {
                    id: place

                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    visible: dialog.choosing

                    FilesFolders {
                        anchors.fill: parent
                        files: dialog.saving
                        model: MailFilesList {
                            show: "saved"
                        }
                    }
                }
                Flow {
                    Layout.fillWidth: true
                    visible: dialog.choosing
                    spacing: Theme.space8

                    Label {
                        height: Theme.control
                        verticalAlignment: Text.AlignVCenter
                        tone: Label.Muted
                        text: "From"
                        Accessible.ignored: true
                    }
                    End {
                        which: "first"
                        name: "From"
                        currentIndex: dialog.saving.firstIsDay ? 1 : 0
                        text: dialog.saving.firstText
                    }
                    Label {
                        height: Theme.control
                        verticalAlignment: Text.AlignVCenter
                        tone: Label.Muted
                        text: "to"
                        Accessible.ignored: true
                    }
                    End {
                        which: "last"
                        name: "to"
                        currentIndex: dialog.saving.lastIsDay ? 1 : 0
                        text: dialog.saving.lastText
                    }
                }

                // --- As what ----------------------------------------------------------------------------------

                ChoiceCards {
                    id: kinds

                    objectName: "saveKinds"
                    Layout.fillWidth: true
                    visible: dialog.asksKind
                    labels: ["One file for each folder (.mbox)", "One file for each message (.eml)"]
                    notes: ["Best for another mail program or a backup", "Best for keeping or handing on single messages. Sorted into folders."]
                    currentIndex: dialog.saving.kind
                    onChosen: (index) => dialog.saving.selectKind(index)
                    Accessible.name: "As what?"
                }
                Label {
                    Layout.fillWidth: true
                    visible: !dialog.choosing
                    textStyle: Label.Sm
                    tone: Label.Muted
                    text: "Save in"
                    Accessible.ignored: true
                }
                RowLayout {
                    Layout.fillWidth: true
                    Layout.topMargin: Theme.space4 - body.spacing
                    visible: !dialog.choosing
                    spacing: Theme.space8

                    Rectangle {
                        Layout.fillWidth: true
                        implicitHeight: Theme.controlLg
                        radius: Theme.radiusControl
                        color: Theme.window
                        border.width: Theme.borderWidth
                        border.color: Theme.border

                        // The end of a long path says which folder it is.
                        AnyScriptLabel {
                            objectName: "savePlace"
                            anchors.fill: parent
                            anchors.leftMargin: Theme.space12
                            anchors.rightMargin: Theme.space12
                            verticalAlignment: Text.AlignVCenter
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Base
                            elide: Text.ElideLeft
                            text: dialog.saving.place
                            Accessible.role: Accessible.StaticText
                            Accessible.name: "Save in " + text
                        }
                    }
                    Button {
                        id: placeChoose

                        objectName: "savePlaceChoose"
                        text: "Choose…"
                        Accessible.description: "Save in"
                        onClicked: dialog.saving.act("choose")
                    }
                }

                // --- What there is to know ----------------------------------------------------------------------

                Repeater {
                    model: dialog.saving.notes

                    delegate: FilesNote {
                        required property int index
                        required property var modelData

                        objectName: "saveNote" + index
                        Layout.fillWidth: true
                        note: modelData
                        onActed: (id) => dialog.saving.act(id)
                    }
                }
                Repeater {
                    model: dialog.saving.message.length > 0 ? dialog.saving.message.split("\n") : []

                    delegate: Label {
                        required property int index
                        required property string modelData

                        objectName: "saveUnder" + index
                        Layout.fillWidth: true
                        textStyle: Label.Note
                        tone: Label.Muted
                        wrapMode: Text.Wrap
                        text: modelData
                    }
                }
            }
        }

        Flow {
            id: foot

            x: Theme.space24
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.space24
            width: parent.width - 2 * x
            spacing: Theme.space8

            Repeater {
                // They stay, with the keyboard on them, when only one of them can't be pressed any more.
                model: dialog.saving.buttons.length

                delegate: Button {
                    required property int index
                    readonly property var modelData: dialog.saving.buttons[index] ?? ({ id: "", text: "", primary: false, enabled: false })

                    objectName: "save-" + modelData.id
                    variant: modelData.primary ? Button.Primary : Button.Secondary
                    text: modelData.text
                    enabled: modelData.enabled
                    onClicked: dialog.saving.act(modelData.id)
                }
            }
        }
    }

    PickerPopup {
        id: dayPicker

        objectName: "saveDayPopup"
        name: "Choose a day"
        width: Theme.scaled(Theme.datePickerWidth)
        padding: Theme.space14
        initialFocusItem: month

        Connections {
            target: dialog.saving.day

            function onFinished() {
                dayPicker.close()
            }
        }

        contentItem: DatePicker {
            id: month

            objectName: "saveMonth"
            dates: dialog.saving.day
            onConfirmed: dialog.saving.day.takeDay()
        }
    }
}
