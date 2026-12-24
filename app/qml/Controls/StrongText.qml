pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A paragraph in which some words stand out in 600 (DESIGN §3.34: the names a password goes to). The words come
// one by one, each with its weight and with what follows it without a space, and are drawn beside each other,
// never as markup: a name in it can be anything. A long one goes on in the next line. Screen readers get `text`.
Flow {
    id: paragraph

    required property string text
    // `{text, strong, after}`
    required property var words

    spacing: space.advanceWidth

    TextMetrics {
        id: space

        font.family: Theme.fontFamily
        font.pixelSize: Theme.paragraph
        text: " "
    }

    Repeater {
        model: paragraph.words

        delegate: Row {
            id: word

            required property var modelData

            Label {
                objectName: word.modelData.strong ? "strongWord" : "plainWord"
                width: Math.min(implicitWidth, paragraph.width - after.width)
                textStyle: Label.Paragraph
                tone: word.modelData.strong ? Label.Normal : Label.Soft
                weight: word.modelData.strong ? Theme.weightSemiBold : Theme.weightRegular
                wrapMode: Text.WrapAnywhere
                text: word.modelData.text
                Accessible.ignored: true
            }
            Label {
                id: after

                anchors.bottom: parent.bottom
                textStyle: Label.Paragraph
                tone: Label.Soft
                text: word.modelData.after
                Accessible.ignored: true
            }
        }
    }

    Accessible.role: Accessible.StaticText
    Accessible.name: text
}
