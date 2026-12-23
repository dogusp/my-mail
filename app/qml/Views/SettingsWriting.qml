pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Settings → Writing (DESIGN §3.9): the signatures, which one goes with which mail, and how long a
// message can be taken back. Everything applies at once; the core keeps it (`writing`, ARCHITECTURE
// §9.7) and offers Undo for a signature that was deleted.
Flickable {
    id: page

    required property var writing
    readonly property bool any: writing.signatureNames.length > 0
    readonly property alias editor: signatureEditor

    // What is written so far is kept before anything replaces it.
    function keep() {
        if (signatureEditor.dirty)
            writing.setHtml(signatureEditor.html())
        signatureEditor.dirty = false
    }

    function select(index: int) {
        if (index === writing.current || index < 0 || index >= writing.signatureNames.length)
            return
        keep()
        writing.select(index)
    }

    function add() {
        keep()
        nameField.awaited = true
        writing.add()
        nameField.forceActiveFocus(Qt.TabFocusReason)
    }

    // The control with the focus stays in sight.
    readonly property Item focused: Window.activeFocusItem
    onFocusedChanged: {
        let owner = focused
        while (owner && owner !== contentItem)
            owner = owner.parent
        if (!owner)
            return
        const top = focused.mapToItem(contentItem, 0, 0).y
        if (top < contentY)
            contentY = Math.max(0, top - Theme.space8)
        else if (top + focused.height > contentY + height)
            contentY = Math.min(Math.max(0, contentHeight - height), top + focused.height + Theme.space8 - height)
    }

    contentWidth: width
    contentHeight: column.height
    boundsBehavior: Flickable.StopAtBounds
    interactive: contentHeight > height
    clip: true
    Component.onDestruction: keep()

    T.ScrollBar.vertical: ScrollBar {}

    component Heading: Label {
        width: column.width
        textStyle: Label.Base
        weight: Theme.weightSemiBold
        wrapMode: Text.Wrap
        Accessible.role: Accessible.Heading
    }

    component Line: Rectangle {
        height: Theme.borderWidth
        color: Theme.border
    }

    Connections {
        target: page.writing

        function onContentReplaced() {
            signatureEditor.load(page.writing.html)
            signatureEditor.dirty = false
        }

        function onPictureReady(name: string, bytes: var, place: bool) {
            if (Editor.addPicture(signatureEditor.textDocument, name, bytes) && place)
                signatureEditor.insertPicture(name)
        }
    }

    Column {
        id: column

        // Room for the focus rings at the sides.
        x: Theme.space4
        width: page.width - 2 * x
        spacing: Theme.space12
        bottomPadding: Theme.space8

        Heading {
            text: "Signatures"
            topPadding: Theme.space6
        }

        // --- None yet ----------------------------------------------------------------------------
        Column {
            objectName: "noSignatures"
            visible: !page.any
            width: parent.width
            topPadding: Theme.space20
            bottomPadding: Theme.space20
            spacing: Theme.space8

            Label {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                textStyle: Label.Lg
                weight: Theme.weightMedium
                text: "No signatures yet"
            }
            Label {
                width: parent.width
                horizontalAlignment: Text.AlignHCenter
                textStyle: Label.Note
                tone: Label.Muted
                text: "Your name and contact details, added below what you write."
                wrapMode: Text.Wrap
            }
            Button {
                objectName: "addFirstSignature"
                anchors.horizontalCenter: parent.horizontalCenter
                variant: Button.Primary
                text: "Add a signature"
                onClicked: page.add()
            }
        }

        // --- The signatures, and the one that is edited --------------------------------------------
        Rectangle {
            id: box

            objectName: "signatureBox"
            visible: page.any
            width: parent.width
            height: Theme.headerHeight * 2 + Theme.signatureBoxHeight
            radius: Theme.radiusCard
            color: Theme.window
            border.width: Theme.borderWidth
            border.color: Theme.border

            Item {
                id: side

                width: Theme.signatureListWidth
                height: parent.height

                T.Control {
                    id: names

                    objectName: "signatureNames"
                    anchors.fill: parent
                    anchors.bottomMargin: addButton.height + 2 * Theme.space6
                    padding: Theme.space6
                    focusPolicy: Qt.StrongFocus

                    contentItem: ListView {
                        id: nameList

                        model: page.writing.signatureNames
                        currentIndex: page.writing.current
                        clip: true
                        boundsBehavior: Flickable.StopAtBounds
                        keyNavigationEnabled: false

                        delegate: Rectangle {
                            id: entry

                            required property int index
                            required property string modelData
                            readonly property bool current: index === page.writing.current

                            objectName: "signatureName" + index
                            width: ListView.view.width
                            height: Theme.control
                            radius: Theme.radiusControl
                            color: current ? Theme.selection : hover.hovered ? Theme.hover : Theme.none

                            Label {
                                x: Theme.space10
                                width: parent.width - 2 * x
                                anchors.verticalCenter: parent.verticalCenter
                                textStyle: Label.Base
                                tone: entry.current ? Label.Normal : Label.Soft
                                text: entry.modelData
                                elide: Text.ElideRight
                                Accessible.ignored: true
                            }

                            FocusRing {
                                shown: entry.current && names.visualFocus
                                inside: true
                            }
                            HoverHandler {
                                id: hover
                            }
                            TapHandler {
                                onTapped: {
                                    page.select(entry.index)
                                    names.forceActiveFocus(Qt.MouseFocusReason)
                                    names.focusReason = Qt.MouseFocusReason
                                }
                            }

                            Accessible.role: Accessible.ListItem
                            Accessible.name: modelData
                            Accessible.selectable: true
                            Accessible.selected: current
                        }
                    }

                    Keys.onUpPressed: page.select(page.writing.current - 1)
                    Keys.onDownPressed: page.select(page.writing.current + 1)

                    Accessible.role: Accessible.List
                    Accessible.name: "Signatures"
                }

                TextButton {
                    id: addButton

                    objectName: "addSignature"
                    x: Theme.space6
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: Theme.space6
                    small: true
                    text: "Add a signature"
                    onClicked: page.add()
                }

                Line {
                    width: Theme.borderWidth
                    height: parent.height
                    anchors.right: parent.right
                }
            }

            Item {
                anchors.left: side.right
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.bottom: parent.bottom

                Item {
                    id: nameRow

                    width: parent.width
                    height: Theme.headerHeight

                    Label {
                        id: nameLabel

                        x: Theme.space14
                        anchors.verticalCenter: parent.verticalCenter
                        textStyle: Label.Sm
                        weight: Theme.weightMedium
                        tone: Label.Muted
                        text: "Name"
                        Accessible.ignored: true
                    }

                    T.TextField {
                        id: nameField

                        // A new signature was asked for: its name comes from the core, and what is typed then
                        // takes its place.
                        property bool awaited: false

                        Connections {
                            target: page.writing

                            function onSignatureNamesChanged() {
                                if (nameField.awaited)
                                    Qt.callLater(nameField.selectAll)
                                nameField.awaited = false
                            }
                        }

                        objectName: "signatureNameField"
                        anchors.left: nameLabel.right
                        anchors.leftMargin: Theme.space10
                        anchors.right: removeButton.left
                        anchors.rightMargin: Theme.space10
                        anchors.verticalCenter: parent.verticalCenter
                        height: Theme.control
                        padding: 0
                        verticalAlignment: TextInput.AlignVCenter
                        selectByMouse: true
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.textBase
                        color: Theme.text
                        selectionColor: Theme.selection
                        selectedTextColor: Theme.text
                        background: Item {
                            FocusRing {
                                shown: nameField.activeFocus
                            }
                        }
                        text: page.writing.signatureNames[page.writing.current] ?? ""
                        onEditingFinished: {
                            if (!nameMenu.taken && text !== (page.writing.signatureNames[page.writing.current] ?? ""))
                                page.writing.rename(text)
                        }

                        FieldMenu {
                            id: nameMenu

                            target: nameField
                        }

                        Accessible.role: Accessible.EditableText
                        Accessible.name: "Name of the signature"
                    }

                    IconButton {
                        id: removeButton

                        objectName: "deleteSignature"
                        anchors.right: parent.right
                        anchors.rightMargin: Theme.space8
                        anchors.verticalCenter: parent.verticalCenter
                        iconName: "delete"
                        text: "Delete this signature"
                        onClicked: {
                            signatureEditor.dirty = false
                            page.writing.removeCurrent()
                        }
                    }

                    Line {
                        width: parent.width
                        anchors.bottom: parent.bottom
                    }
                }

                FormatBar {
                    id: formatBar

                    anchors.top: nameRow.bottom
                    width: parent.width
                    area: signatureEditor
                    onLinkRequested: linkPanel.openFor(signatureEditor, formatBar.linkButton)
                    onPictureRequested: page.writing.choosePicture()
                }

                Line {
                    anchors.left: formatBar.left
                    anchors.right: formatBar.right
                    anchors.bottom: formatBar.bottom
                }

                Flickable {
                    id: editorFlick

                    anchors.top: formatBar.bottom
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: Theme.borderWidth
                    contentWidth: width
                    contentHeight: signatureEditor.height
                    boundsBehavior: Flickable.StopAtBounds
                    clip: true

                    T.ScrollBar.vertical: ScrollBar {}

                    RichTextArea {
                        id: signatureEditor

                        // Changed since the core had it.
                        property bool dirty: false

                        objectName: "signatureEditor"
                        name: "Signature"
                        width: editorFlick.width
                        height: Math.max(editorFlick.height, implicitHeight)
                        topPadding: Theme.space12
                        bottomPadding: Theme.space12
                        leftPadding: Theme.space14
                        rightPadding: Theme.space14
                        font.pixelSize: Theme.textBase
                        minimumLineHeight: Theme.paragraphLine
                        Component.onCompleted: {
                            load(page.writing.html)
                            page.writing.open()
                        }
                        onEdited: dirty = true
                        onActiveFocusChanged: if (!activeFocus) page.keep()
                        onCursorRectangleChanged: {
                            const end = cursorRectangle.y + cursorRectangle.height
                            if (end > editorFlick.contentY + editorFlick.height)
                                editorFlick.contentY = end - editorFlick.height
                            else if (cursorRectangle.y < editorFlick.contentY)
                                editorFlick.contentY = cursorRectangle.y
                        }
                        onLinkRequested: linkPanel.openFor(signatureEditor, formatBar.linkButton)
                        onPicturePasted: page.writing.takeClipboard(false)
                        onFilesPasted: page.writing.takeClipboard(false)
                        onPictureMenuRequested: pictureMenu.openAt(signatureEditor)
                    }
                }
            }

            ComposeLinkPanel {
                id: linkPanel
            }
            ComposePictureMenu {
                id: pictureMenu

                attachable: false
            }
        }

        // --- Which one goes where --------------------------------------------------------------------
        Heading {
            visible: page.any
            topPadding: Theme.space8
            text: "Which signature goes where"
        }

        Column {
            id: choiceTable

            objectName: "signatureChoices"
            visible: page.any
            width: parent.width

            readonly property real choiceWidth: Math.min(Theme.signatureChoiceWidth, Math.floor(width / 3))
            readonly property real nameWidth: width - 2 * (choiceWidth + Theme.space12)

            Row {
                width: parent.width
                bottomPadding: Theme.space6
                spacing: Theme.space12

                Item {
                    width: choiceTable.nameWidth
                    height: 1
                }
                Repeater {
                    model: ["New messages", "Replies and forwards"]

                    delegate: Label {
                        required property string modelData

                        width: choiceTable.choiceWidth
                        textStyle: Label.Sm
                        weight: Theme.weightMedium
                        tone: Label.Muted
                        text: modelData
                        elide: Text.ElideRight
                    }
                }
            }

            Repeater {
                model: page.writing.accountTitles

                delegate: Item {
                    id: choice

                    required property int index
                    required property string modelData

                    function signatureOf(list: list<int>): int {
                        const signature = list[index] ?? -1
                        return signature < 0 ? page.writing.signatureNames.length : signature
                    }

                    function choose(replies: bool, picked: int) {
                        page.writing.choose(index, replies, picked < page.writing.signatureNames.length ? picked : -1)
                    }

                    width: choiceTable.width
                    height: Theme.signatureChoiceHeight

                    Line {
                        width: parent.width
                    }

                    Row {
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: Theme.space12

                        Label {
                            width: choiceTable.nameWidth
                            height: Theme.control
                            textStyle: Label.Base
                            text: choice.modelData
                            elide: Text.ElideMiddle
                        }
                        DropDown {
                            objectName: "newChoice" + choice.index
                            width: choiceTable.choiceWidth
                            name: "New messages, " + choice.modelData
                            choices: page.offered
                            currentIndex: choice.signatureOf(page.writing.newChoices)
                            onChosen: (picked) => choice.choose(false, picked)
                        }
                        DropDown {
                            objectName: "replyChoice" + choice.index
                            width: choiceTable.choiceWidth
                            name: "Replies and forwards, " + choice.modelData
                            choices: page.offered
                            currentIndex: choice.signatureOf(page.writing.replyChoices)
                            onChosen: (picked) => choice.choose(true, picked)
                        }
                    }
                }
            }
        }

        // --- Undo send -------------------------------------------------------------------------------
        Column {
            width: parent.width
            topPadding: Theme.space8
            spacing: Theme.space4

            Heading {
                text: "Undo send"
            }
            Label {
                width: parent.width
                textStyle: Label.Note
                tone: Label.Muted
                text: "How long a message waits after Send, so that it can be taken back."
                wrapMode: Text.Wrap
            }
        }

        OptionGroup {
            objectName: "undoTimes"
            width: parent.width
            labels: page.writing.undoTimes
            currentIndex: page.writing.undoTime
            onChosen: (index) => page.writing.setUndoTime(index)
            Accessible.name: "Undo send"
        }

        SettingsSpelling {
            width: parent.width
        }
    }

    readonly property list<string> offered: writing.signatureNames.concat(["No signature"])
}
