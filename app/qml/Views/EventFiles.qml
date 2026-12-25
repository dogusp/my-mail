pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The files of an event under its text (DESIGN §3.29), the same cards as the writing window's (§3.2).
Item {
    id: tray

    // The core's `EventDraftFiles`.
    required property var files
    // The height of the window: many files scroll, so the text keeps its room.
    required property real room
    property bool narrow: false

    // The last file left: the keyboard goes back to the text.
    signal emptied()

    // The first file that can't go along gets the keyboard.
    function focusWrong() {
        for (let at = 0; at < fileCards.count; at++) {
            const card = fileCards.itemAt(at) as AttachmentCard
            if (card?.wrong) {
                card.focusRemove(Qt.OtherFocusReason)
                return
            }
        }
    }

    visible: files.count > 0
    height: visible ? Math.min(cards.height, Math.max(Theme.controlXl, Math.round(room / 4))) + 2 * Theme.space12 : 0

    Rectangle {
        width: parent.width
        height: Theme.borderWidth
        color: Theme.border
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

            readonly property real across: Math.max(1, Math.floor((width + spacing)
                                                                  / (Theme.scaled(Theme.composeAttachmentMinWidth) + spacing)))

            x: Theme.space16
            width: tray.width - 2 * x
            spacing: Theme.space10

            Repeater {
                id: fileCards

                function keepFocus(place: int) {
                    const next = itemAt(Math.min(place, count - 1)) as AttachmentCard
                    if (next)
                        next.focusRemove(Qt.TabFocusReason)
                    else
                        tray.emptied()
                }

                model: tray.files
                onItemRemoved: (index, item) => {
                    if ((item as AttachmentCard)?.inUse)
                        Qt.callLater(keepFocus, index)
                }

                delegate: AttachmentCard {
                    objectName: "file" + index
                    width: Math.min(Theme.scaled(Theme.composeAttachmentMaxWidth),
                                    Math.floor((cards.width - (cards.across - 1) * cards.spacing) / cards.across), cards.width)
                    narrow: tray.narrow
                    onRemoveRequested: tray.files.removeRow(index)
                    onRetryRequested: tray.files.tryAgain(index)
                }
            }
        }
    }

    Connections {
        target: tray.files

        function onAnnouncement(text: string) {
            tray.Accessible.announce(text)
        }
    }

    // What was wrong already when the form opened, told once somebody can hear it.
    Component.onCompleted: {
        if (files.problems.length > 0)
            Qt.callLater(() => tray.Accessible.announce(tray.files.problems))
    }

    Accessible.role: Accessible.List
    Accessible.name: "Attached files"
}
