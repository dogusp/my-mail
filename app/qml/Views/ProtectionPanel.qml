pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What a mark of a signed or encrypted message means (DESIGN §3.39): a title, a line for each thing there is to know, and the
// kind of the encryption at the foot. The words are the core's (`protection`, ARCHITECTURE §9.5).
PickerPopup {
    id: panel

    required property var protection

    signal chosen(string action)

    readonly property var lines: protection.lines ?? []
    readonly property string foot: protection.foot ?? ""
    readonly property var links: protection.links ?? []

    // What a button changed in what is shown is told.
    readonly property string said: lines.map(line => line.text).join(" ")
    onSaidChanged: if (opened) whole.Accessible.announce(said)

    name: protection.title ?? ""
    width: Math.min(Theme.scaled(Theme.protectionPanel), parent?.Window.width - 2 * margins)
    topPadding: Theme.space14
    bottomPadding: Theme.space14
    leftPadding: Theme.space16
    rightPadding: Theme.space16
    initialFocusItem: whole

    contentItem: FocusScope {
        id: whole

        implicitHeight: Math.min(column.height, (panel.parent?.Window.height ?? column.height) - 4 * Theme.space16)

        // The focus is on the panel itself, so that it is read as one; Tab goes to its buttons.
        activeFocusOnTab: false
        Accessible.role: Accessible.Dialog
        Accessible.name: panel.name
        Accessible.description: [panel.said, panel.foot].filter(part => part.length > 0).join(" ")
        Accessible.focusable: true
        Keys.onPressed: (event) => event.accepted = page.scrollWith(event)

        ScrollPage {
            id: page

            objectName: "protectionPage"
            anchors.fill: parent
            followed: column
            contentHeight: column.height

            Column {
                id: column

                width: parent.width
                spacing: Theme.space10

                AnyScriptLabel {
                    objectName: "protectionTitle"
                    width: parent.width
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Lg
                    weight: Theme.weightSemiBold
                    wrapMode: Text.Wrap
                    text: panel.name
                    Accessible.role: Accessible.Heading
                }

                Repeater {
                    model: panel.lines.length

                    Item {
                        id: line

                        required property int index
                        readonly property var shown: panel.lines[index] ?? ({})
                        readonly property var actions: shown.actions ?? []

                        objectName: "protectionLine"
                        width: column.width
                        implicitHeight: words.height + (button.visible ? button.height : 0)

                        Icon {
                            y: Math.round((Theme.textBaseLine - height) / 2)
                            glyph: line.shown.icon ?? ""
                            color: line.shown.tone === "warning" ? Theme.warning
                                 : line.shown.tone === "negative" ? Theme.negative : Theme.muted
                        }

                        AnyScriptLabel {
                            id: words

                            objectName: "protectionLineText"
                            x: Theme.icon + Theme.space10
                            width: parent.width - x
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Base
                            tone: Label.Soft
                            wrapMode: Text.Wrap
                            text: line.shown.text ?? ""
                        }

                        TextButton {
                            id: button

                            objectName: "protectionLineButton"
                            x: words.x - leftPadding
                            y: words.height
                            visible: line.actions.length > 0
                            text: line.actions[0]?.text ?? ""
                            Accessible.description: line.actions[0]?.tip ?? ""
                            onClicked: panel.chosen(line.actions[0].action)

                            ToolTip {
                                visible: text.length > 0 && (button.hovered || button.visualFocus)
                                text: line.actions[0]?.tip ?? ""
                            }
                        }
                    }
                }

                AnyScriptLabel {
                    objectName: "protectionFoot"
                    visible: text.length > 0
                    width: parent.width
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Sm
                    tone: Label.Muted
                    wrapMode: Text.Wrap
                    text: panel.foot
                }

                // "Priya's certificate": the groups of the key.
                Repeater {
                    model: panel.links.length

                    TextButton {
                        required property int index

                        objectName: "protectionLink"
                        x: -leftPadding
                        text: panel.links[index]?.text ?? ""
                        onClicked: panel.chosen(panel.links[index].action)
                    }
                }
            }
        }
    }
}
