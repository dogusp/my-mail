pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The search box of the header (DESIGN §3.16): the field, its ×, and under it, while nothing is typed,
// the recent searches. What is typed goes to the core (`search`, ARCHITECTURE §9.10) 150 ms after the
// last key, or at once with Enter; what it means is decided there.
//
// Keys: Down goes to the results; Esc closes the search and gives the keyboard back (`backRequested`); in the
// company's directory Enter asks it (`search.asks`, `search.ask`); in the
// recent searches Up and Down move the mark, Enter searches again and Delete removes one. The focus
// stays in the field all the while.
FocusScope {
    id: box

    required property var search
    // Its shortcut, as the user reads it ("Ctrl E"); hidden while the field has the focus.
    property string keys
    // What it searches: mail, the calendar or the contacts.
    property string placeholder: "Search mail and people"
    // Where Tab goes from the × while the results are shown (§4.3), in place of what follows the box.
    property Item resultsStart: null

    readonly property bool recentsShown: field.activeFocus && !dismissed && !search.active
                                         && search.recents.length > 0
                                         && field.length === 0 && field.preeditText.length === 0
    // The marked line of the recent searches; the one after them is "Clear recent searches".
    property int marked: 0
    // Put away with a press elsewhere, until the field is entered again.
    property bool dismissed: false
    readonly property int lineCount: search.recents.length + 1

    // The keyboard wants to go to the results.
    signal resultsRequested()
    // The search was closed: the folder is back, and the keyboard with it.
    signal backRequested()

    // Ctrl+E: the field, with what it says selected so that typing replaces it.
    function focusField(reason: int) {
        dismissed = false
        field.forceActiveFocus(reason)
        field.selectAll()
    }

    function send() {
        debounce.stop()
        if (field.text !== search.text)
            search.setText(field.text)
    }

    // Another place has another search: the field says what that one looks for.
    onSearchChanged: {
        debounce.stop()
        field.text = search.text
    }

    function close() {
        debounce.stop()
        field.clear()
        search.close()
        backRequested()
    }

    function runMarked() {
        if (marked < search.recents.length)
            search.useRecent(marked)
        else
            search.clearRecents()
    }

    function removeRecent(index: int) {
        search.removeRecent(index)
        marked = Math.max(0, Math.min(marked, search.recents.length - 1))
    }

    onRecentsShownChanged: {
        marked = 0
        if (recentsShown)
            recents.open()
        else
            recents.close()
    }
    onMarkedChanged: if (recentsShown) sayMarked()

    // The focus is in the field, so the marked line is said, not focused.
    function sayMarked() {
        field.Accessible.announce(marked < search.recents.length ? search.recents[marked] : "Clear recent searches")
    }

    implicitWidth: Theme.searchWidth
    implicitHeight: Theme.controlMd

    Timer {
        id: debounce

        interval: Theme.searchDebounce
        onTriggered: box.send()
    }

    Connections {
        target: box.search

        // A recent search, one from the palette, or a search that was closed; never while typing.
        function onTextChanged() {
            if (!debounce.running && field.text !== box.search.text)
                field.text = box.search.text
        }
    }

    SearchField {
        id: field

        objectName: "searchBoxField"
        anchors.fill: parent
        focus: true
        placeholderText: box.placeholder
        keys: activeFocus ? "" : box.keys
        rightPadding: clear.visible ? clear.width + 2 * Theme.space6
                    : keys.length > 0 ? Theme.space48 + Theme.space8 : Theme.space10
        text: box.search.text
        Accessible.description: box.keys.length > 0 ? "Shortcut: " + Session.shownKeys(box.keys) : ""

        onTextEdited: debounce.restart()
        onActiveFocusChanged: {
            if (!activeFocus)
                box.dismissed = false
        }

        Keys.onPressed: (event) => {
            const plain = event.modifiers === Qt.NoModifier || event.modifiers === Qt.KeypadModifier
            if (!plain)
                return
            const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
            if (event.key === Qt.Key_Escape)
                box.close()
            else if (box.recentsShown && event.key === Qt.Key_Down)
                box.marked = Math.min(box.lineCount - 1, box.marked + 1)
            else if (box.recentsShown && event.key === Qt.Key_Up)
                box.marked = Math.max(0, box.marked - 1)
            else if (box.recentsShown && enter)
                box.runMarked()
            else if (box.recentsShown && event.key === Qt.Key_Delete && box.marked < box.search.recents.length)
                box.removeRecent(box.marked)
            else if (box.search.active && event.key === Qt.Key_Down) {
                // What was typed last is searched for, not left behind.
                box.send()
                if (box.search.active)
                    box.resultsRequested()
            }
            else if (enter && (box.search.asks ?? false)) {
                box.send()
                box.search.ask(field.text)
            } else if (enter && (debounce.running || field.text !== box.search.text))
                box.send()
            else if (enter && box.search.active)
                box.resultsRequested()
            else
                return
            event.accepted = true
        }
    }

    IconButton {
        id: clear

        objectName: "searchClear"
        visible: field.length > 0 || field.preeditText.length > 0
        anchors.right: parent.right
        anchors.rightMargin: Theme.space6
        anchors.verticalCenter: parent.verticalCenter
        implicitWidth: Theme.space24
        implicitHeight: Theme.space24
        iconName: "window-close"
        iconSize: Theme.iconDismiss
        text: "Clear the search"
        shortcut: "Esc"
        KeyNavigation.tab: box.search.active ? box.resultsStart : null
        onClicked: box.close()
    }

    T.Popup {
        id: recents

        objectName: "recentSearches"

        readonly property PopupName spokenName: PopupName {
            popup: recents
            name: "Recent searches"
        }

        y: box.height + Theme.space4
        width: Math.max(box.width, Theme.menuWidth)
        margins: Theme.space6
        padding: Theme.menuPadding
        // The field keeps the focus and its keys.
        focus: false
        closePolicy: T.Popup.CloseOnPressOutsideParent
        implicitHeight: implicitContentHeight + topPadding + bottomPadding
        onAboutToHide: if (box.recentsShown) box.dismissed = true

        background: FloatingSurface {
            elevation: FloatingSurface.Popup
        }

        contentItem: Column {
            spacing: Theme.menuGap

            MenuLabel {
                width: parent.width
                text: "Recent searches"
            }

            Repeater {
                model: box.search.recents

                Line {
                    id: recent

                    required property int index
                    required property string modelData

                    objectName: "recent" + index
                    lineIndex: index
                    glyph: "clock"
                    text: modelData
                    onChosen: box.search.useRecent(index)

                    IconButton {
                        objectName: "removeRecent"
                        anchors.right: parent.right
                        anchors.rightMargin: Theme.space10
                        anchors.verticalCenter: parent.verticalCenter
                        implicitWidth: Theme.recentRemove
                        implicitHeight: Theme.recentRemove
                        focusPolicy: Qt.NoFocus
                        iconName: "window-close"
                        iconSize: Theme.iconDismiss
                        text: "Remove " + recent.modelData
                        onClicked: box.removeRecent(recent.index)
                    }
                }
            }

            Item {
                width: parent.width
                height: Theme.borderWidth + 2 * Theme.menuSeparatorMargin

                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width
                    height: Theme.borderWidth
                    color: Theme.border
                }
            }

            Line {
                objectName: "clearRecents"
                lineIndex: box.lineCount - 1
                text: "Clear recent searches"
                soft: true
                onChosen: box.search.clearRecents()
            }

            Accessible.role: Accessible.List
            Accessible.name: "Recent searches"
        }
    }

    component Line: Item {
        id: line

        required property int lineIndex
        property string glyph
        property string text
        property bool soft: false
        readonly property bool marked: lineIndex === box.marked

        signal chosen()

        width: parent ? parent.width : 0
        implicitHeight: Theme.menuRowHeight

        Rectangle {
            objectName: "recentOverlay"
            anchors.fill: parent
            radius: Theme.radiusControl
            color: press.pressed ? Theme.press : line.marked || hover.hovered ? Theme.hover : Theme.none
            border.width: Theme.contrast && line.marked ? Theme.borderWidth : 0
            border.color: Theme.text
        }
        Icon {
            id: lineIcon

            x: Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            glyph: line.glyph
        }
        AnyScriptLabel {
            objectName: "recentText"
            anchors.left: parent.left
            anchors.leftMargin: Theme.space10 + (lineIcon.visible ? lineIcon.width + Theme.space10 : 0)
            anchors.right: parent.right
            anchors.rightMargin: Theme.space10 + (lineIcon.visible ? Theme.recentRemove + Theme.space10 : 0)
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            tone: line.soft ? Label.Soft : Label.Normal
            text: line.text
            elide: Text.ElideRight
            maximumLineCount: 1
            Accessible.ignored: true
        }

        HoverHandler {
            id: hover
        }
        TapHandler {
            id: press

            onTapped: line.chosen()
        }

        Accessible.role: Accessible.ListItem
        Accessible.name: text
        Accessible.selectable: true
        Accessible.selected: marked
        Accessible.onPressAction: chosen()
    }
}
