pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The small card (DESIGN §3.38): who somebody is, from their name in a message, in the details or in an invitation. Everything in it is the
// core's (`card`), and it opens when the core has it, so that it never shows half of somebody. Esc or a press elsewhere closes it and gives
// the keyboard back to the name.
PickerPopup {
    id: popup

    // The core's `PersonCard`.
    required property var card

    // Under which it opens, once the core knows who it is, and who gets the keyboard back.
    property Item place: null
    property Item asker: null
    // It was asked for here: every window has a card, and the core's one speaks to all of them.
    property bool asked: false

    // Asks for somebody: `account` is the message's or the meeting's.
    function showFor(address: string, name: string, account: string, place: Item, asker: Item, byKeyboard: bool) {
        popup.place = place
        popup.asker = asker
        openedFromKeyboard = byKeyboard
        asked = true
        card.openFor(address, name, account)
    }
    function openHere() {
        // What was pressed has gone meanwhile, with its message.
        if (!place || !place.visible || !place.Window.window) {
            card.close()
            return
        }
        returnFocusTo = asker
        parent = T.Overlay.overlay
        const at = place.mapToItem(parent, 0, 0)
        x = Qt.binding(() => Math.round(Math.max(margins, Math.min((parent?.width ?? 0) - width - margins, at.x - Theme.space12))))
        const under = at.y + place.height + Theme.space8
        // Over the name where there is no room under it.
        y = Qt.binding(() => {
            const room = parent?.height ?? 0
            return Math.round(under + height + margins <= room ? under : at.y - height - Theme.space8 >= margins
                              ? at.y - height - Theme.space8 : Math.max(margins, room - height - margins))
        })
        open()
    }

    objectName: "personCard"
    name: card.name
    width: Math.min(Theme.scaled(Theme.personCardWidth), (parent?.width ?? Theme.personCardWidth) - 2 * margins)
    height: Math.min(implicitHeight, (parent?.height ?? implicitHeight) - 2 * margins)
    leftPadding: Theme.space16
    rightPadding: Theme.space16
    topPadding: Theme.space14
    bottomPadding: foot.visible ? Theme.space6 : Theme.space14
    initialFocusItem: actions.first ?? foot.stop ?? popup.contentItem

    // The core has gone on to somebody asked for in another window by then.
    onAboutToHide: {
        if (asked)
            card.close()
        asked = false
    }

    Connections {
        target: popup.card

        function onReady() {
            if (!popup.asked)
                return
            // Asked for from another window meanwhile.
            if (popup.place?.Window.active === false && Application.active) {
                popup.asked = false
                popup.close()
            } else {
                popup.openHere()
            }
        }
        function onFinished() {
            popup.close()
        }
    }

    contentItem: Flickable {
        implicitHeight: column.height
        contentWidth: width
        contentHeight: column.height
        boundsBehavior: Flickable.StopAtBounds
        interactive: contentHeight > height
        clip: interactive

        T.ScrollBar.vertical: ScrollBar {}

        Column {
            id: column

            width: parent.width

            Item {
                width: parent.width
                implicitHeight: Math.max(face.height, who.height)

                ContactFace {
                    id: face

                    anchors.verticalCenter: parent.verticalCenter
                    size: Theme.personCardAvatar
                    textSize: Theme.textHeading
                    initials: popup.card.initials
                }
                Column {
                    id: who

                    anchors.left: face.right
                    anchors.leftMargin: Theme.space12
                    anchors.right: star.visible ? star.left : parent.right
                    anchors.rightMargin: star.visible ? Theme.space8 : 0
                    anchors.verticalCenter: parent.verticalCenter

                    AnyScriptLabel {
                        objectName: "cardName"
                        width: parent.width
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Heading
                        text: popup.card.name
                        wrapMode: Text.Wrap
                        Accessible.role: Accessible.Heading
                    }
                    // An address is shown whole, however long.
                    AnyScriptLabel {
                        objectName: "cardSubtitle"
                        visible: text.length > 0
                        width: parent.width
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Md
                        tone: Label.Muted
                        text: popup.card.subtitle
                        wrapMode: Text.Wrap
                    }
                }
                ContactStar {
                    id: star

                    objectName: "cardStar"
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    favourite: popup.card.favourite
                    starText: popup.card.starText
                    onClicked: popup.card.act("favourite")
                }
            }

            Column {
                objectName: "cardRows"
                visible: popup.card.rows.length > 0
                width: parent.width
                topPadding: Theme.space14
                spacing: Theme.space8

                Repeater {
                    model: popup.card.rows

                    Item {
                        id: line

                        required property var modelData

                        width: column.width
                        implicitHeight: lineText.height

                        Icon {
                            y: Math.round((Theme.textBaseLine - height) / 2)
                            glyph: line.modelData.icon
                            size: Theme.iconRow
                            color: Theme.muted
                        }
                        AnyScriptLabel {
                            id: lineText

                            objectName: "cardLine"
                            x: Theme.iconRow + Theme.space10
                            width: parent.width - x
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Base
                            tone: Label.Soft
                            text: line.modelData.text
                            wrapMode: Text.Wrap
                        }
                    }
                }
            }
            CalendarActions {
                id: actions

                objectName: "cardActions"
                visible: popup.card.actions.length > 0
                width: parent.width
                topPadding: Theme.space14
                actions: popup.card.actions
                onChosen: (id) => popup.card.act(id)
            }

            Item {
                visible: foot.visible
                width: parent.width
                implicitHeight: Theme.space12 + Theme.borderWidth + Theme.space6

                Rectangle {
                    y: Theme.space12
                    x: -Theme.space8
                    width: parent.width + 2 * Theme.space8
                    height: Theme.borderWidth
                    color: Theme.border
                }
            }
            EventToolbar {
                id: foot

                objectName: "cardFoot"
                visible: popup.card.foot.length > 0
                width: parent.width
                height: Theme.control
                inset: 0
                name: "Contact"
                entries: popup.card.foot
                onChosen: (id, button, byKeyboard) => {
                    if (id === "more") {
                        popup.card.openMenu(id)
                        menu.show(popup.card.menu, button, null, byKeyboard, true)
                    } else {
                        popup.card.act(id)
                    }
                }
            }
        }
    }

    ActionsMenu {
        id: menu

        objectName: "cardMenu"
        name: "More"
        onChosen: (command) => popup.card.runMenu(command)
    }
}
