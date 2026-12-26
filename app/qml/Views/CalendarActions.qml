pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The buttons of an event (DESIGN §3.28), as the core offers them: `kind` is `primary`, `secondary` or `link`. They wrap where they
// don't fit beside each other. `chosen` says which one was pressed.
Flow {
    id: row

    // `[{ id, text, icon, kind, keys }]`
    required property var actions
    property int size: Button.Small

    signal chosen(string id, Item button, bool byKeyboard)

    // The one that is likeliest.
    readonly property Item first: {
        for (const part of children) {
            const button = (part as Loader)?.item as Item
            if (button)
                return button
        }
        return null
    }

    // Its hold: some of these answer an invitation or ask somebody for something.
    readonly property KeyHold firstHold: holdOf(first)

    function holdOf(button: Item): KeyHold {
        return (button as Button)?.hold ?? (button as TextButton)?.hold ?? null
    }

    // What stands there. The core can tell more of an event a moment after it is shown, and all buttons are made anew then: the one with the
    // keyboard keeps it, by its name and not by its place. Where it is gone the first has it, and answers no press that was meant for it.
    property var standing: []

    onActionsChanged: renew()
    Component.onCompleted: if (standing !== actions) renew()

    function part(id: string): Item {
        for (const one of children) {
            const button = (one as Loader)?.item as Item
            if (button && one.modelData.id === id)
                return button
        }
        return null
    }
    function renew() {
        const had = standing.map(action => part(action.id)).find(button => button?.activeFocus) ?? null
        const id = had?.actionId ?? ""
        const reason = had?.focusReason ?? Qt.OtherFocusReason
        const last = holdOf(had)?.last ?? 0
        standing = actions
        if (id.length === 0)
            return
        const same = part(id)
        const next = same ?? first
        if (!next)
            return
        if (same)
            holdOf(same).last = last
        else
            holdOf(next).rest()
        next.forceActiveFocus(reason)
    }

    // Copying says so on its button for a moment.
    property string copied

    Timer {
        id: copiedTime

        interval: Theme.copiedFeedback
        onTriggered: row.copied = ""
    }

    function press(id: string, button: Item, byKeyboard: bool) {
        if (id === "copy-link") {
            copied = id
            copiedTime.restart()
            Accessible.announce("Copied")
        }
        chosen(id, button, byKeyboard)
    }

    spacing: Theme.space8

    Repeater {
        model: row.standing

        Loader {
            id: place

            required property var modelData
            readonly property string words: row.copied === modelData.id ? "Copied" : modelData.text

            sourceComponent: modelData.kind === "link" ? link : button

            Component {
                id: button

                Button {
                    id: control

                    readonly property string actionId: place.modelData.id

                    objectName: "action-" + place.modelData.id
                    // As wide with either word, so nothing moves.
                    implicitWidth: Math.ceil(Math.max(implicitContentWidth, whole.advanceWidth + 1)) + leftPadding + rightPadding
                    size: row.size
                    variant: place.modelData.kind === "primary" ? Button.Primary : Button.Secondary
                    iconName: place.modelData.icon ?? ""
                    text: place.words
                    shortcut: place.modelData.keys ?? ""
                    onClicked: row.press(place.modelData.id, this, visualFocus)
                    Accessible.description: place.modelData.note ?? ""

                    ToolTip {
                        objectName: "tip-" + place.modelData.id
                        visible: text.length > 0 && (control.hovered || control.visualFocus)
                        text: place.modelData.note ?? ""
                    }
                    TextMetrics {
                        id: whole

                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.textBase
                        font.weight: Theme.weightMedium
                        text: place.modelData.id === "copy-link" ? place.modelData.text : ""
                    }
                }
            }
            Component {
                id: link

                TextButton {
                    readonly property string actionId: place.modelData.id

                    objectName: "action-" + place.modelData.id
                    // It stands in one line with three buttons in the quick look.
                    leftPadding: Theme.space6
                    rightPadding: 0
                    height: row.size === Button.Small ? Theme.control : row.size === Button.Compact ? Theme.buttonCompactHeight : implicitHeight
                    small: true
                    text: place.words
                    onClicked: row.press(place.modelData.id, this, visualFocus)
                    Accessible.description: place.modelData.note ?? ""
                }
            }
        }
    }
}
