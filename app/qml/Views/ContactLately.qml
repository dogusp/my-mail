pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// "Lately" (DESIGN §3.37): the last three messages, meetings and files with a person, read from this computer. A press opens one.
Column {
    id: list

    // The core's `ContactDetails`, with `lately` `[{ kind, icon, title, time, spoken }]`.
    required property var details

    visible: details.latelyKnown && details.lately.length > 0

    Rectangle {
        width: parent.width
        height: Theme.borderWidth
        color: Theme.border
    }
    Label {
        objectName: "latelyHeading"
        width: parent.width
        topPadding: Theme.space12
        bottomPadding: Theme.space4
        textStyle: Label.Base
        weight: Theme.weightSemiBold
        text: "Lately"
        Accessible.role: Accessible.Heading
    }
    Repeater {
        model: list.details.lately.length

        T.AbstractButton {
            id: one

            required property int index
            readonly property var item: list.details.lately[index] ?? ({ icon: "", title: "", time: "", spoken: "" })

            objectName: "lately" + index
            // The words stand in line with the rest, the ground reaches out.
            x: -Theme.space8
            width: list.width + 2 * Theme.space8
            implicitHeight: Theme.control
            focusPolicy: Qt.TabFocus
            hoverEnabled: true
            onClicked: list.details.openLately(index)

            contentItem: Item {
                Icon {
                    id: sign

                    x: Theme.space8
                    anchors.verticalCenter: parent.verticalCenter
                    glyph: one.item.icon
                    size: Theme.iconRow
                }
                AnyScriptLabel {
                    anchors.left: sign.right
                    anchors.leftMargin: Theme.space10
                    anchors.right: when.left
                    anchors.rightMargin: Theme.space10
                    anchors.verticalCenter: parent.verticalCenter
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Md
                    text: one.item.title
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    Accessible.ignored: true
                }
                Label {
                    id: when

                    anchors.right: parent.right
                    anchors.rightMargin: Theme.space8
                    anchors.verticalCenter: parent.verticalCenter
                    textStyle: Label.Sm
                    tone: Label.Muted
                    text: one.item.time
                    Accessible.ignored: true
                }
            }
            background: Rectangle {
                radius: Theme.radiusControl
                color: one.down ? Theme.press : one.hovered ? Theme.hover : Theme.none

                FocusRing {
                    shown: one.visualFocus
                    targetRadius: Theme.radiusControl
                }
            }

            Keys.onReturnPressed: (event) => { one.animateClick(); event.accepted = true }
            Keys.onEnterPressed: (event) => { one.animateClick(); event.accepted = true }

            Accessible.role: Accessible.Button
            Accessible.name: one.item.spoken
            Accessible.focusable: true
            Accessible.onPressAction: one.click()
        }
    }
}
