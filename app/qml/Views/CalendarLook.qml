pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The quick look (DESIGN §3.28): an event beside its place in the grid, with what one most likely wants to do. Everything in it is
// the core's (`details`): a view that can't show a line or a button doesn't exist. Esc or a press elsewhere closes it and gives the
// keyboard back to the event.
PickerPopup {
    id: look

    required property var details

    // `more` and `categories` open at their button.
    signal menuRequested(string id, Item button, bool byKeyboard)
    // Another time was asked for here, before the core hears of it.
    signal proposeAsked()

    function act(id: string) {
        if (id === "propose")
            proposeAsked()
        details.act(id)
    }

    // Beside `place`, on the side with more room, and inside the window.
    function showBeside(place: Item, view: Item, byKeyboard: bool) {
        openedFromKeyboard = byKeyboard
        returnFocusTo = view
        parent = T.Overlay.overlay
        const at = place.mapToItem(parent, 0, 0)
        const right = at.x + place.width + Theme.space8
        const left = at.x - width - Theme.space8
        // Neither side has room in a narrow window: under it then.
        const beside = right + width + margins <= parent.width || left >= margins
        x = right + width + margins <= parent.width ? right : left >= margins ? left
          : Math.round(Math.max(margins, Math.min(parent.width - width - margins, at.x + (place.width - width) / 2)))
        const top = beside ? at.y : at.y + place.height + Theme.space6
        y = Qt.binding(() => Math.round(Math.max(margins, Math.min((parent?.height ?? 0) - height - margins, top))))
        open()
    }

    objectName: "calendarLook"
    name: details.spokenName
    width: Math.min(Theme.scaled(Theme.quickLookWidth), (parent?.width ?? Theme.quickLookWidth) - 2 * margins)
    height: Math.min(implicitHeight, (parent?.height ?? implicitHeight) - 2 * margins)
    leftPadding: Theme.space16
    rightPadding: Theme.space16
    topPadding: Theme.space14
    bottomPadding: Theme.space14
    // Never on what takes the event away: a second Enter would do it. The foot comes back to the button used last, also for another event.
    readonly property bool stopDeletes: foot.stopId === "delete"
    initialFocusItem: actions.first ?? (stopDeletes ? null : foot.stop) ?? closeButton
    initialHold: actions.first ? actions.firstHold : foot.stopHold

    onAboutToHide: details.close()

    Connections {
        target: look.details

        function onFinished() {
            look.close()
        }
        // The panel is there before the core has told of the event: its first button comes later, and has the keys then (§4.4).
        function onReplaced() {
            if (closeButton.activeFocus)
                look.takeFocus()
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

        // The keys of the event act here too (§4.4).
        Keys.onPressed: (event) => {
            const action = Session.placeAction("calendar", event.key, event.modifiers)
            if (action === "delete" && look.details.foot.some(one => one.id === "delete"))
                look.details.act("delete")
            else if (action === "open-window" && look.details.foot.some(one => one.id === "window"))
                look.details.act("window")
            else if (action === "move-to-calendar")
                look.details.moveToCalendar()
            else
                return
            event.accepted = true
        }

        Column {
            id: column

            width: parent.width
            spacing: Theme.space10

            Item {
                width: parent.width
                implicitHeight: Math.max(title.implicitHeight, closeButton.height)

                CalendarMark {
                    id: sign

                    objectName: "lookSign"
                    y: title.y + Math.round((Theme.textXlLine - height) / 2)
                    shape: look.details.shape
                    colour: look.details.colour
                }
                AnyScriptLabel {
                    id: title

                    objectName: "lookTitle"
                    x: sign.width + Theme.space10
                    y: Math.max(0, Math.round((closeButton.height - Theme.textXlLine) / 2))
                    width: closeButton.x - x - Theme.space8
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Xl
                    text: look.details.title
                    font.strikeout: look.details.struck
                    wrapMode: Text.Wrap
                    Accessible.role: Accessible.Heading
                }
                IconButton {
                    id: closeButton

                    objectName: "lookClose"
                    anchors.right: parent.right
                    iconName: "window-close"
                    iconSize: Theme.iconSm
                    text: "Close"
                    shortcut: "Esc"
                    onClicked: look.close()
                }
            }

            EventCategories {
                x: title.x
                width: parent.width - x
                categories: look.details.categories
            }
            CalendarNotice {
                width: parent.width
                notice: look.details.notice
                onPane: true
                onChosen: (id) => look.act(id)
            }
            CalendarFacts {
                objectName: "lookFacts"
                width: parent.width
                facts: look.details.facts
            }
            AnyScriptLabel {
                objectName: "lookPreview"
                visible: text.length > 0
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Md
                tone: Label.Muted
                text: look.details.preview
                wrapMode: Text.Wrap
                maximumLineCount: 3
                elide: Text.ElideRight
            }
            CalendarProposal {
                width: parent.width
                proposal: look.details.proposal
                onChosen: (id) => look.act(id)
            }
            CalendarActions {
                id: actions

                objectName: "lookActions"
                visible: look.details.actions.length > 0
                width: parent.width
                actions: look.details.actions
                onChosen: (id, button, byKeyboard) => look.act(id)
            }

            Rectangle {
                visible: foot.visible
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }
            EventToolbar {
                id: foot

                objectName: "lookFoot"
                visible: look.details.foot.length > 0
                width: parent.width
                height: Theme.control
                inset: 0
                name: "Event"
                entries: look.details.foot
                onChosen: (id, button, byKeyboard) => {
                    if (id === "more" || id === "categories")
                        look.menuRequested(id, button, byKeyboard)
                    else
                        look.act(id)
                }
            }
        }
    }
}
