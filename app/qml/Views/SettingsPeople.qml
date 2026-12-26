pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Settings → Encryption → People's keys (DESIGN §3.41): whose keys are here and what is known of each, then the companies the user
// trusts. The rows and their words are the core's (`PeopleKeys`, ARCHITECTURE §9.18). Nothing here asks a server: "Find a key…"
// only opens the panel for it.
//
// The list is one Tab stop: the arrows, Home, End and the page keys move in it, Enter opens a person, Delete takes a company's
// trust back.
SettingsPage {
    id: page

    required property var people

    // A row that is a company opens nothing.
    signal personRequested(row: int, fromKeyboard: bool)
    signal findRequested(address: string, name: string, fromKeyboard: bool)

    title: "People's keys"
    backText: "Encryption"

    // The button stays as it is, or the keyboard would lose its place; a second press does nothing.
    titleSide: WaitingLine {
        objectName: "peopleAdding"
        waiting: page.people.adding
        words: "Reading the file…"
    }

    // Back from a person: to his row, to what took its place, or to what can be done without any.
    function focusRow(row: int, reason: int) {
        if (rows.count === 0) {
            // Without anybody the field has nothing to look for.
            (find.enabled ? find : addButton).forceActiveFocus(reason)
            return
        }
        rows.currentIndex = Math.max(0, Math.min(row, rows.count - 1))
        rows.positionViewAtIndex(rows.currentIndex, ListView.Contain)
        list.forceActiveFocus(reason)
    }

    Flow {
        id: tools

        width: parent.width
        topPadding: Theme.space4
        bottomPadding: Theme.space8
        spacing: Theme.space10

        readonly property real beside: width - addButton.width - spacing

        PickerField {
            id: find

            objectName: "peopleField"
            height: addButton.height
            enabled: page.people.canSearch
            width: tools.beside >= Theme.scaled(Theme.settingWordsLeast) ? tools.beside : tools.width
            placeholderText: "Search people"
            clearable: true
            onTextEdited: page.people.search(text)
            Accessible.name: placeholderText
            Keys.onDownPressed: if (rows.count > 0) page.focusRow(0, Qt.TabFocusReason)
        }

        Button {
            id: addButton

            objectName: "peopleAdd"
            iconName: "plus"
            text: "Add from a file…"
            onClicked: page.people.chooseFile()
        }
    }

    // Why nothing, or not everything, came out of the chosen file.
    Label {
        objectName: "peopleFileProblem"
        visible: text.length > 0
        width: parent.width
        bottomPadding: Theme.space8
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Note
        tone: Label.Negative
        wrapMode: Text.Wrap
        text: page.people.fileProblem
        onTextChanged: if (page.people.fileProblem.length > 0) page.Accessible.announce(page.people.fileProblem)
    }

    BoxedNote {
        objectName: "peopleFailure"
        visible: text.length > 0
        width: parent.width
        glyph: "warning"
        inkColor: Theme.warning
        text: page.people.failure
        onTextChanged: if (text.length > 0) page.Accessible.announce(text)
        Component.onCompleted: if (text.length > 0) page.Accessible.announce(text)
    }

    Button {
        objectName: "peopleRetry"
        visible: page.people.failure.length > 0
        size: Button.Small
        text: "Try again"
        onClicked: page.people.open()
    }

    EmptyPicture {
        objectName: "noPeople"
        visible: page.people.state === "none"
        width: parent.width
        height: visible ? Math.max(Theme.scaled(Theme.settingWordsLeast), page.room - y - foot.height - page.spacing) : 0
        glyph: "key"
        title: "Nobody's key is here yet"
    }

    Label {
        objectName: "peopleNotFound"
        visible: page.people.state === "not-found"
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: page.people.emptyText
        onVisibleChanged: if (visible) page.Accessible.announce(text)
    }

    Button {
        objectName: "peopleFind"
        visible: page.people.state === "not-found" && page.people.wanted.length > 0
        size: Button.Small
        iconName: "search"
        text: "Find a key…"
        onClicked: page.findRequested(page.people.wanted, "", visualFocus)
    }

    T.Control {
        id: list

        objectName: "peopleList"
        visible: page.people.state === "rows"
        width: parent.width
        height: visible ? Math.max(3 * Theme.personRowHeight, page.room - y - foot.height - page.spacing) : 0
        padding: 0
        focusPolicy: Qt.StrongFocus

        contentItem: ListView {
            id: rows

            // A window of its own: hundreds of people make only the rows that are seen.
            objectName: "people"
            model: page.people
            currentIndex: 0
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            acceptedButtons: Qt.NoButton
            interactive: contentHeight > height
            keyNavigationEnabled: false
            highlightMoveDuration: 0
            // No rows made ahead: a search that leaves fewer rows than the one being made next has Qt look for a row that is gone.
            cacheBuffer: 0
            // The one that was first may have come back after a search with nothing in it.
            onCountChanged: if (currentIndex < 0 && count > 0) currentIndex = 0
            T.ScrollBar.vertical: ScrollBar {}

            delegate: Item {
                id: entry

                required property int index
                required property string name
                required property string initials
                required property string address
                required property string said
                required property string sign
                required property bool company
                readonly property bool current: ListView.isCurrentItem && list.activeFocus
                readonly property color ink: sign === "warning" ? Theme.warning : sign === "check" ? Theme.textSoft : Theme.muted
                // Under the words where there is no room beside them.
                readonly property bool stacked: width < Theme.personBeside

                function open(fromKeyboard: bool) {
                    if (!company)
                        page.personRequested(index, fromKeyboard)
                }

                width: ListView.view.width
                implicitHeight: Math.max(Theme.personRowHeight, words.implicitHeight + 2 * Theme.space8)

                Rectangle {
                    anchors.fill: parent
                    radius: Theme.radiusControl
                    color: entry.current ? Theme.selection : hover.hovered && !entry.company ? Theme.hover : Theme.none
                }

                Avatar {
                    id: picture

                    x: Theme.space12
                    anchors.verticalCenter: parent.verticalCenter
                    initials: entry.initials
                    size: Theme.avatarSm
                    textSize: Theme.textSm
                }

                Column {
                    id: words

                    x: picture.x + picture.width + Theme.space12
                    width: (entry.stacked ? entry.company ? remove.x : entry.width : place.x) - x - Theme.space12
                    anchors.verticalCenter: parent.verticalCenter

                    AnyScriptLabel {
                        width: parent.width
                        textStyle: Label.Base
                        elide: Text.ElideRight
                        text: entry.name
                        Accessible.ignored: true
                    }
                    AnyScriptLabel {
                        visible: text.length > 0
                        width: parent.width
                        textStyle: Label.Sm
                        tone: entry.current ? Label.Normal : Label.Muted
                        elide: Text.ElideMiddle
                        text: entry.address
                        Accessible.ignored: true
                    }
                    Item {
                        id: below

                        visible: entry.stacked && entry.said.length > 0
                        width: parent.width
                        implicitHeight: saying.implicitHeight
                    }
                }

                // What is known of the key, at the far edge or as the last line of the words.
                Item {
                    id: place

                    readonly property real edge: entry.company ? remove.x - Theme.space12 : entry.width - Theme.space12

                    visible: entry.said.length > 0
                    x: entry.stacked ? words.x : edge - width
                    y: entry.stacked ? words.y + below.y : Math.round((entry.height - height) / 2)
                    width: Math.min(saying.implicitWidth + saying.x, entry.stacked ? words.width : entry.width)
                    height: saying.implicitHeight

                    Icon {
                        objectName: "personSign"
                        anchors.verticalCenter: parent.verticalCenter
                        glyph: entry.sign
                        size: Theme.iconInline
                        color: entry.current && entry.sign !== "warning" ? Theme.text : entry.ink
                    }

                    Label {
                        id: saying

                        objectName: "personSaid"
                        x: Theme.iconInline + Theme.space6
                        width: parent.width - x
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Note
                        tone: entry.sign === "warning" ? Label.Warning : entry.current ? Label.Normal
                            : entry.sign === "check" ? Label.Soft : Label.Muted
                        elide: Text.ElideRight
                        text: entry.said
                        Accessible.ignored: true
                    }
                }

                HoverHandler {
                    id: hover
                }

                TapHandler {
                    onTapped: {
                        rows.currentIndex = entry.index
                        list.forceActiveFocus(Qt.MouseFocusReason)
                        entry.open(false)
                    }
                }

                Button {
                    id: remove

                    objectName: "removeCompany" + entry.index
                    visible: entry.company
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.focusRingWidth + Theme.focusRingOffset
                    anchors.verticalCenter: parent.verticalCenter
                    size: Button.Small
                    focusPolicy: Qt.NoFocus
                    text: "Remove"
                    Accessible.name: "Remove " + entry.name
                    onClicked: page.people.removeRow(entry.index)
                }

                FocusRing {
                    shown: list.visualFocus && entry.ListView.isCurrentItem
                    inside: true
                    targetRadius: Theme.radiusControl
                }

                Accessible.role: Accessible.ListItem
                Accessible.name: [name, address, said].filter(part => part.length > 0).join(", ")
                Accessible.description: company ? "Shortcut: Delete" : ""
                Accessible.focusable: true
                Accessible.focused: current
                Accessible.onPressAction: open(true)
            }
        }

        function moveTo(row: int) {
            rows.currentIndex = Math.max(0, Math.min(row, rows.count - 1))
            rows.positionViewAtIndex(rows.currentIndex, ListView.Contain)
        }

        Keys.onPressed: (event) => {
            const seen = Math.max(1, Math.floor(height / Theme.personRowHeight) - 1)
            const row = rows.currentIndex
            if (event.key === Qt.Key_Up)
                moveTo(row - 1)
            else if (event.key === Qt.Key_Down)
                moveTo(row + 1)
            else if (event.key === Qt.Key_PageUp)
                moveTo(row - seen)
            else if (event.key === Qt.Key_PageDown)
                moveTo(row + seen)
            else if (event.key === Qt.Key_Home)
                moveTo(0)
            else if (event.key === Qt.Key_End)
                moveTo(rows.count - 1)
            else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space)
                page.personRequested(row, true)
            else if (event.key === Qt.Key_Delete)
                page.people.removeRow(row)
            else
                return
            event.accepted = true
        }

        Accessible.role: Accessible.List
        Accessible.name: page.title
    }

    Label {
        id: foot

        objectName: "peopleFoot"
        width: parent.width
        topPadding: Theme.space8
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: "Keys come here by themselves from signed messages. They are also on each person's card in Contacts."
    }
}
