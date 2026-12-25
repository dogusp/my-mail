pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Settings → Writing (DESIGN §3.9): the signatures, which one goes with which mail, and how long a
// message can be taken back. Everything applies at once; the core keeps it (`writing`, ARCHITECTURE
// §9.7) and offers Undo for a signature that was deleted. Where there is one pane at a time (§3.44) the signatures are
// a list, and the one that is edited comes in place of the page.
Flickable {
    id: page

    required property var writing
    readonly property bool any: writing.signatureNames.length > 0
    readonly property alias editor: signatureEditor
    property bool narrow: false
    // A signature stands in the page's place.
    readonly property bool editing: steps.canGoBack

    PaneSteps {
        id: steps

        narrow: page.narrow
        area: page
        secondPart: signatureSide
        onSecond: page.any && (linkPanel.engaged || pictureMenu.menu.engaged)
        onSecondEntered: (reason) => {
            page.contentY = 0
            signatureEditor.forceActiveFocus(reason)
        }
        onFirstEntered: (reason) => (page.any ? names : firstButton).forceActiveFocus(reason)
    }

    // Back to the list; false when it is there.
    function leaveEditor(reason: int): bool {
        if (!editing)
            return false
        keep()
        return steps.back(reason)
    }

    // The last one is gone; what is shown instead is there a moment later.
    onAnyChanged: if (!any) Qt.callLater(steps.back, Qt.OtherFocusReason)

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
        writing.add()
        steps.open(names, Qt.TabFocusReason)
        nameField.forceActiveFocus(Qt.TabFocusReason)
        // What is typed takes the place of the name it comes with.
        nameField.selectAll()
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
            visible: !page.editing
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
                id: firstButton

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
            height: steps.narrow && !page.editing ? side.ownHeight
                  : (stacked && !page.editing ? side.ownHeight : 0)
                    + Math.max(nameRow.height + formatBar.height + missing.space + Theme.signatureBoxHeight,
                               page.editing ? page.height - column.bottomPadding : 0)
            radius: Theme.radiusCard
            color: Theme.window
            border.width: Theme.borderWidth
            border.color: Theme.border

            // Large text or a narrow window: the list stands above the editor, not beside it.
            readonly property bool stacked: steps.narrow || width - Theme.signatureListWidth < Theme.signatureEditorLeast

            Item {
                id: side

                visible: steps.firstShown
                width: box.stacked ? parent.width : Theme.signatureListWidth
                height: box.stacked ? ownHeight : parent.height

                // Above the editor: up to three names, and the button.
                readonly property real ownHeight: (steps.narrow ? nameList.count * Theme.controlLg
                                                                : Math.min(3, nameList.count) * Theme.control)
                                                  + names.anchors.bottomMargin + 2 * names.padding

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
                        highlightMoveDuration: 0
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
                            height: steps.narrow ? Theme.controlLg : Theme.control
                            radius: Theme.radiusControl
                            color: current ? Theme.selection : hover.hovered ? Theme.hover : Theme.none

                            Label {
                                x: Theme.space10
                                width: parent.width - 2 * x - (opens.visible ? opens.width + Theme.space10 : 0)
                                anchors.verticalCenter: parent.verticalCenter
                                textStyle: Label.Base
                                tone: entry.current ? Label.Normal : Label.Soft
                                text: entry.modelData
                                elide: Text.ElideRight
                                Accessible.ignored: true
                            }

                            Icon {
                                id: opens

                                visible: steps.narrow
                                anchors.right: parent.right
                                anchors.rightMargin: Theme.space10
                                anchors.verticalCenter: parent.verticalCenter
                                glyph: "chevron-right"
                                size: Theme.iconSm
                                color: entry.current ? Theme.text : Theme.muted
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
                                    if (steps.narrow)
                                        steps.open(names, Qt.OtherFocusReason)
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
                    Keys.onPressed: (event) => {
                        event.accepted = steps.narrow && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                                                          || event.key === Qt.Key_Space)
                        if (event.accepted)
                            steps.open(names, Qt.TabFocusReason)
                    }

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
                    visible: !steps.narrow
                    width: box.stacked ? parent.width : Theme.borderWidth
                    height: box.stacked ? Theme.borderWidth : parent.height
                    anchors.right: parent.right
                    anchors.bottom: parent.bottom
                }
            }

            FocusScope {
                id: signatureSide

                visible: steps.secondShown
                x: box.stacked ? 0 : side.width
                y: box.stacked && !page.editing ? side.ownHeight : 0
                width: parent.width - x
                height: parent.height - y

                Item {
                    id: nameRow

                    width: parent.width
                    height: Math.max(Theme.headerHeight, nameField.height + 2 * Theme.space6)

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
                        selectionColor: Theme.textMarked
                        selectedTextColor: Theme.textMarkedOn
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
                            const reason = visualFocus ? Qt.TabFocusReason : Qt.OtherFocusReason
                            signatureEditor.dirty = false
                            page.writing.removeCurrent()
                            steps.back(reason)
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

                NoticeBar {
                    id: missing

                    readonly property real space: message.length > 0 ? height + Theme.space8 : 0

                    objectName: "signatureMissing"
                    visible: page.any && message.length > 0
                    anchors.top: formatBar.bottom
                    anchors.topMargin: Theme.space8
                    anchors.left: parent.left
                    anchors.leftMargin: Theme.space8
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.space8
                    message: page.writing.textMissing
                }

                Flickable {
                    id: editorFlick

                    anchors.top: formatBar.bottom
                    anchors.topMargin: missing.space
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
                        onPastedInPart: page.writing.pastedInPart()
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
            visible: page.any && !page.editing
            topPadding: Theme.space8
            text: "Which signature goes where"
        }

        Column {
            id: choiceTable

            objectName: "signatureChoices"
            visible: page.any && !page.editing
            width: parent.width

            readonly property real choiceWidth: Math.min(Theme.signatureChoiceWidth, Math.floor(width / 3))
            readonly property real nameWidth: width - 2 * (choiceWidth + Theme.space12)
            readonly property list<string> kinds: ["New messages", "Replies and forwards"]

            Row {
                visible: !box.stacked
                width: parent.width
                bottomPadding: Theme.space6
                spacing: Theme.space12

                Item {
                    width: choiceTable.nameWidth
                    height: 1
                }
                Repeater {
                    model: choiceTable.kinds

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
                    height: Theme.signatureChoiceHeight * (box.stacked ? 3 : 1)

                    Line {
                        width: parent.width
                    }

                    // One of its choices: beside its name, or in a line of its own with its words before it.
                    component Choice: Item {
                        id: line

                        required property int kind
                        property alias currentIndex: list.currentIndex
                        property alias listName: list.objectName

                        x: box.stacked ? 0 : choiceTable.nameWidth + Theme.space12
                                             + kind * (choiceTable.choiceWidth + Theme.space12)
                        y: box.stacked ? (kind + 1) * height : 0
                        width: box.stacked ? choiceTable.width : choiceTable.choiceWidth
                        height: Theme.signatureChoiceHeight

                        Label {
                            visible: box.stacked
                            anchors.left: parent.left
                            anchors.right: list.left
                            anchors.rightMargin: Theme.space12
                            anchors.verticalCenter: parent.verticalCenter
                            textStyle: Label.Sm
                            weight: Theme.weightMedium
                            tone: Label.Muted
                            text: choiceTable.kinds[line.kind]
                            wrapMode: Text.Wrap
                            Accessible.ignored: true
                        }

                        DropDown {
                            id: list

                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            width: box.stacked ? Math.floor(parent.width / 2) : parent.width
                            name: choiceTable.kinds[line.kind] + ", " + choice.modelData
                            choices: page.offered
                            onChosen: (picked) => choice.choose(line.kind === 1, picked)
                        }
                    }

                    Label {
                        width: box.stacked ? parent.width : choiceTable.nameWidth
                        height: Theme.signatureChoiceHeight
                        verticalAlignment: Text.AlignVCenter
                        textStyle: Label.Base
                        text: choice.modelData
                        elide: Text.ElideMiddle
                    }
                    Choice {
                        kind: 0
                        listName: "newChoice" + choice.index
                        currentIndex: choice.signatureOf(page.writing.newChoices)
                    }
                    Choice {
                        kind: 1
                        listName: "replyChoice" + choice.index
                        currentIndex: choice.signatureOf(page.writing.replyChoices)
                    }
                }
            }
        }

        // --- Undo send -------------------------------------------------------------------------------
        Column {
            visible: !page.editing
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
            visible: !page.editing
            width: parent.width
            labels: page.writing.undoTimes
            currentIndex: page.writing.undoTime
            onChosen: (index) => page.writing.setUndoTime(index)
            Accessible.name: "Undo send"
        }

        SettingsSpelling {
            visible: !page.editing
            width: parent.width
        }
    }

    readonly property list<string> offered: writing.signatureNames.concat(["No signature"])
}
