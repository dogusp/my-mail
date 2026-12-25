pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// What is known of a person (DESIGN §3.37): "Email", "Phone" and the like with their values, the kind behind an address or a number, and
// Copy. A value that leads somewhere is a link. Everything here was written by somebody else and is plain text.
Column {
    id: list

    // The core's `ContactDetails`, with `fields` `[{ id, label, value, note, action, actionText, copies, multiline, spoken }]`.
    required property var details
    property bool narrow: false

    readonly property real labelWidth: Theme.scaled(narrow ? Theme.fieldLabelNarrow : Theme.fieldLabelWidth)

    Repeater {
        // Their number: a value that changes stays the same item and keeps the keyboard.
        model: list.details.fields.length

        Item {
            id: fact

            required property int index
            readonly property var field: list.details.fields[index] ?? ({ id: "", label: "", value: "", note: "", action: "", actionText: "",
                                                                         copies: false, multiline: false, spoken: "" })
            readonly property bool leads: field.action.length > 0 && field.actionText.length === 0

            objectName: "contactFact" + index
            width: list.width
            implicitHeight: Math.max(Theme.controlLg, values.height + 2 * Theme.space8)

            Label {
                y: Math.round((Theme.controlLg - height) / 2)
                width: list.labelWidth
                textStyle: Label.Md
                tone: Label.Muted
                text: fact.field.label
                elide: Text.ElideRight
                Accessible.ignored: true
            }

            Flow {
                id: values

                x: list.labelWidth + Theme.space12
                y: Math.max(Theme.space8, Math.round((Theme.controlLg - height) / 2))
                width: Math.max(0, parent.width - x - (far.visible ? far.room + Theme.space12 : 0))
                spacing: Theme.space8

                AnyScriptLabel {
                    objectName: "factValue"
                    visible: !fact.leads
                    width: Math.min(Math.ceil(implicitWidth), values.width)
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Base
                    text: fact.leads ? "" : fact.field.value
                    wrapMode: Text.Wrap
                    Accessible.name: fact.field.spoken
                }
                T.AbstractButton {
                    id: link

                    objectName: "factLink"
                    visible: fact.leads
                    width: Math.min(Math.ceil(linkText.implicitWidth), values.width)
                    height: linkText.height
                    focusPolicy: Qt.TabFocus
                    hoverEnabled: true
                    onClicked: list.details.actField(fact.index)

                    // An address is shown whole, however long.
                    contentItem: Text {
                        id: linkText

                        text: fact.leads ? fact.field.value : ""
                        textFormat: Text.PlainText
                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.textBase
                        font.underline: link.hovered
                        lineHeightMode: Text.FixedHeight
                        lineHeight: Theme.textBaseLine
                        color: link.hovered || link.down ? Theme.accentHover : Theme.link
                        wrapMode: Text.WrapAnywhere
                        horizontalAlignment: Text.AlignLeft
                    }
                    background: Item {
                        FocusRing {
                            shown: link.visualFocus
                            targetRadius: Theme.radiusSmall
                        }
                    }
                    HoverHandler {
                        cursorShape: Qt.PointingHandCursor
                    }
                    Keys.onReturnPressed: (event) => { link.animateClick(); event.accepted = true }
                    Keys.onEnterPressed: (event) => { link.animateClick(); event.accepted = true }

                    Accessible.role: Accessible.Link
                    Accessible.name: fact.field.spoken
                    Accessible.focusable: true
                    Accessible.onPressAction: link.click()
                }
                Label {
                    objectName: "factNote"
                    visible: text.length > 0
                    height: Theme.textBaseLine
                    verticalAlignment: Text.AlignVCenter
                    textStyle: Label.Sm
                    tone: Label.Muted
                    text: fact.field.note
                    Accessible.ignored: true
                }
            }

            Row {
                id: far

                // As much as it takes with either word, so that nothing wraps anew for a moment.
                readonly property real room: Math.max(width, copy.visible ? Math.ceil(copiedWord.advanceWidth) + copy.leftPadding + 1 : 0)

                anchors.right: parent.right
                y: Math.round((Theme.controlLg - height) / 2)
                visible: fact.field.copies || fact.field.actionText.length > 0

                TextButton {
                    objectName: "factAction"
                    visible: text.length > 0
                    small: true
                    rightPadding: 0
                    text: fact.field.actionText
                    onClicked: list.details.actField(fact.index)
                    Accessible.description: fact.field.spoken
                }
                TextButton {
                    id: copy

                    objectName: "factCopy"
                    visible: fact.field.copies
                    small: true
                    rightPadding: 0
                    text: copied.running ? "Copied" : "Copy"
                    Accessible.name: copied.running ? "Copied" : "Copy " + fact.field.value
                    onClicked: {
                        list.details.copyField(fact.index)
                        copied.restart()
                        copy.Accessible.announce("Copied")
                    }

                    Timer {
                        id: copied

                        interval: Theme.copiedFeedback
                    }
                    TextMetrics {
                        id: copiedWord

                        font: copy.font
                        text: "Copied"
                    }
                }
            }
        }
    }
}
