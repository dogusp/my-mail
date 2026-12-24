pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A numbered step (DESIGN §2.16): `stepMark`, what to do (14 `text`, what has to be typed or pressed there
// in 600), a line 12 `muted` under it, and "Open" at the right when it has a page. The words come one by
// one, each with its weight, and are drawn beside each other, never as markup.
Item {
    id: step

    required property int number
    // The whole sentence, for screen readers.
    required property string text
    property var words: [{ text: text, strong: false }]
    property string more
    property bool opens: false
    readonly property alias button: open

    signal openRequested()

    implicitWidth: Theme.signInCardWidth
    implicitHeight: Math.max(mark.height, content.height, open.visible ? open.height : 0)

    Rectangle {
        id: mark

        width: Theme.stepMark
        height: Theme.stepMark
        radius: height / 2
        color: Theme.none
        border.width: Theme.borderWidth
        border.color: Theme.borderStrong

        Label {
            anchors.centerIn: parent
            textStyle: Label.Sm
            weight: Theme.weightSemiBold
            text: step.number
            Accessible.ignored: true
        }
    }

    Column {
        id: content

        anchors.left: mark.right
        anchors.leftMargin: Theme.space10
        anchors.right: open.visible ? open.left : parent.right
        anchors.rightMargin: open.visible ? Theme.space12 : 0
        topPadding: Math.max(0, Math.round((Theme.stepMark - Theme.textBaseLine) / 2))

        Flow {
            width: parent.width
            spacing: space.advanceWidth

            TextMetrics {
                id: space

                font.family: Theme.fontFamily
                font.pixelSize: Theme.textBase
                text: " "
            }

            Repeater {
                model: step.words

                delegate: Label {
                    required property var modelData

                    objectName: modelData.strong ? "strongWord" : "plainWord"
                    textStyle: Label.Base
                    weight: modelData.strong ? Theme.weightSemiBold : Theme.weightRegular
                    text: modelData.text
                    Accessible.ignored: true
                }
            }
        }

        Label {
            objectName: "stepMore"
            width: parent.width
            visible: text.length > 0
            textStyle: Label.Sm
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: step.more
            Accessible.ignored: true
        }
    }

    Button {
        id: open

        objectName: "openStep" + step.number
        anchors.right: parent.right
        visible: step.opens
        size: Button.Compact
        iconName: "open-window"
        text: "Open"
        Accessible.name: step.text
        onClicked: step.openRequested()
    }

    Accessible.role: Accessible.ListItem
    Accessible.name: step.number + ". " + step.text
    Accessible.description: step.more
}
