pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Settings → Mail → Allowed senders (DESIGN §3.19): whose pictures load by themselves, and taking that
// back. The rows are the core's (`PictureSenders`, ARCHITECTURE §9.13), which also searches and
// offers Undo for one that was removed. Names and addresses are what others wrote.
SettingsPage {
    id: page

    required property var senders
    readonly property alias list: senderList

    title: "Pictures: allowed senders"
    backText: "Mail"

    titleSide: PickerField {
        id: find

        objectName: "senderField"
        visible: page.senders.canSearch
        width: visible ? Math.min(Theme.scaled(Theme.shortcutsFieldWidth), page.column.width) : 0
        small: true
        placeholderText: "Find a sender"
        onTextEdited: page.senders.search(text)
    }

    Label {
        width: parent.width
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: "Their pictures load when you open a message. Add one with “Always for…” in the bar over a message."
        visible: page.senders.state !== "none"
    }

    EmptyPicture {
        objectName: "noSenders"
        visible: page.senders.state === "none"
        width: parent.width
        height: visible ? Math.max(Theme.scaled(Theme.settingWordsLeast), page.room - y) : 0
        glyph: "picture"
        title: "No senders yet"
        note: "Pictures are blocked in every message.\nChoose “Always for…” over a message to allow its sender."
    }

    Label {
        objectName: "senderNotFound"
        visible: page.senders.state === "not-found"
        width: parent.width
        topPadding: Theme.space12
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: page.senders.emptyText
        onVisibleChanged: if (visible) page.Accessible.announce(text)
    }

    ListView {
        id: senderList

        // A window of its own: hundreds of senders make only the rows that are seen.
        objectName: "senders"
        visible: page.senders.state === "rows"
        width: parent.width
        height: visible ? Math.max(3 * Theme.menuRowTall, page.room - y) : 0
        model: page.senders
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        acceptedButtons: Qt.NoButton
        interactive: contentHeight > height
        keyNavigationEnabled: false
        // No rows made ahead: a search that leaves fewer rows than the one being made next has Qt look for
        // a row that is gone ("DelegateModel::cancel: index out range"). These rows are light.
        cacheBuffer: 0
        T.ScrollBar.vertical: ScrollBar {}
        Accessible.role: Accessible.List
        Accessible.name: "Allowed senders"

        delegate: Item {
            id: entry

            required property int index
            required property string name
            required property string initials
            required property string address
            required property string whenText

            width: ListView.view.width
            implicitHeight: Math.max(Theme.avatarSm, words.implicitHeight) + 2 * Theme.space8 + Theme.borderWidth

            Rectangle {
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }

            Avatar {
                id: picture

                anchors.verticalCenter: parent.verticalCenter
                initials: entry.initials
                size: Theme.avatarSm
            }

            Column {
                id: words

                anchors.left: picture.right
                anchors.leftMargin: Theme.space12
                anchors.right: when.visible ? when.left : remove.left
                anchors.rightMargin: Theme.space12
                anchors.verticalCenter: parent.verticalCenter

                AnyScriptLabel {
                    width: parent.width
                    textStyle: Label.Base
                    weight: Theme.weightMedium
                    elide: Text.ElideRight
                    text: entry.name
                    Accessible.ignored: true
                }
                AnyScriptLabel {
                    width: parent.width
                    textStyle: Label.Sm
                    tone: Label.Muted
                    elide: Text.ElideMiddle
                    text: entry.address
                    Accessible.ignored: true
                }
            }

            Label {
                id: when

                visible: entry.width > implicitWidth + remove.width + Theme.scaled(Theme.settingWordsLeast)
                anchors.right: remove.left
                anchors.rightMargin: Theme.space16
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Sm
                tone: Label.Muted
                text: entry.whenText
                Accessible.ignored: true
            }

            Button {
                id: remove

                objectName: "removeSender" + entry.index
                anchors.right: parent.right
                anchors.rightMargin: Theme.focusRingWidth + Theme.focusRingOffset
                anchors.verticalCenter: parent.verticalCenter
                size: Button.Small
                text: "Remove"
                Accessible.name: "Remove " + entry.name
                onActiveFocusChanged: if (activeFocus) senderList.positionViewAtIndex(entry.index, ListView.Contain)
                onClicked: {
                    // The next one takes its place, or the one before it.
                    const next = Math.min(entry.index, senderList.count - 2)
                    const keyboard = visualFocus
                    page.senders.removeRow(entry.index)
                    if (keyboard)
                        page.focusRow(next)
                }
            }

            Accessible.role: Accessible.ListItem
            Accessible.name: [name, address, whenText].join(", ")
        }
    }

    function focusRow(row: int) {
        if (row < 0) {
            backButton.forceActiveFocus(Qt.TabFocusReason)
            return
        }
        senderList.positionViewAtIndex(row, ListView.Contain)
        senderList.forceLayout()
        const item = senderList.itemAtIndex(row)
        const button = item?.children.find(child => child.objectName === "removeSender" + row) as Button
        // It would remove the next one: the second press of a quick pair does not.
        button?.takeKeys(Qt.TabFocusReason)
    }
}
