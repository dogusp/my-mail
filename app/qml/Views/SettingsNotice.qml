import QtQuick
import MyMail

// Something a page of Settings has to say (DESIGN §3.41): a sign, a bold title, the words and what can be done about it, in a 1 px
// `border` box with radius 8 and the whole width of the page.
Rectangle {
    id: notice

    property string glyph: "warning"
    property color inkColor: Theme.warning
    required property string title
    property alias text: words.text
    // `objectName` of the words, for tests.
    property alias textName: words.objectName
    property alias buttons: actions.data
    // Under the buttons.
    default property alias more: column.data

    signal announced(string text)

    property string said

    // Said when it comes, and again only with other words.
    onVisibleChanged: {
        if (visible)
            Qt.callLater(notice.say)
        else
            said = ""
    }
    onTextChanged: Qt.callLater(notice.say)
    Component.onCompleted: Qt.callLater(notice.say)
    function say() {
        const sentence = title + ". " + text
        if (!visible || text.length === 0 || sentence === said)
            return
        said = sentence
        Accessible.announce(sentence)
        announced(sentence)
    }

    implicitHeight: column.height + 2 * Theme.space12
    radius: Theme.radiusCard
    color: Theme.none
    border.width: Theme.borderWidth
    border.color: Theme.border

    Icon {
        x: Theme.space14
        y: Theme.space12 + Math.round((Theme.textBaseLine - height) / 2)
        glyph: notice.glyph
        color: notice.inkColor
    }

    Column {
        id: column

        x: Theme.space14 + Theme.icon + Theme.space12
        y: Theme.space12
        width: parent.width - x - Theme.space14
        spacing: Theme.space8

        Label {
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            weight: Theme.weightSemiBold
            wrapMode: Text.Wrap
            text: notice.title
            Accessible.role: Accessible.Heading
        }

        Label {
            id: words

            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Note
            tone: Label.Soft
            wrapMode: Text.Wrap
        }

        Flow {
            id: actions

            width: parent.width
            spacing: Theme.space8
        }
    }
}
