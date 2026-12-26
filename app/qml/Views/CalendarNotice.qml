import QtQuick
import MyMail

// What has to be said over an event (the notice of DESIGN §2.16, §3.29): "Were the others told?", with the two ways on. The core writes it
// (`{ icon, title, text, actions }`); there is nothing here without one.
Rectangle {
    id: card

    property var notice: ({})
    // It lies on `pane`; everywhere else it is `pane` itself.
    property bool onPane: false

    // Off where several stand together and their owner says them (`ContactPage`).
    property bool speaks: true

    signal chosen(string id)

    readonly property string title: notice.title ?? ""
    readonly property string words: notice.text ?? ""

    objectName: "calendarNotice"
    visible: words.length > 0
    implicitHeight: visible ? column.height + 2 * Theme.space12 : 0
    radius: Theme.radiusCard
    color: onPane ? Theme.window : Theme.pane
    border.width: Theme.borderWidth
    border.color: Theme.border

    readonly property string sentence: [title, words].filter(part => part.length > 0).join(" ")
    property string said
    signal announced(string text)

    // Said when it comes, and again only with other words.
    onVisibleChanged: {
        if (visible)
            Qt.callLater(card.say)
        else
            said = ""
    }
    onSentenceChanged: Qt.callLater(card.say)
    Component.onCompleted: Qt.callLater(card.say)
    function say() {
        if (!speaks || !visible || sentence === said)
            return
        said = sentence
        Accessible.announce(sentence)
        announced(sentence)
    }

    Icon {
        id: picture

        x: Theme.space14
        y: Theme.space12 + Math.round(((card.title.length > 0 ? Theme.textLgLine : Theme.paragraphLine) - height) / 2)
        glyph: card.notice.icon ?? ""
        color: card.notice.icon === "warning" ? Theme.warning : card.notice.icon === "error" ? Theme.negative : Theme.muted
    }
    Column {
        id: column

        x: picture.x + Theme.icon + Theme.space12
        y: Theme.space12
        width: parent.width - x - Theme.space14
        spacing: Theme.space4

        Label {
            visible: text.length > 0
            width: parent.width
            textStyle: Label.Lg
            weight: Theme.weightSemiBold
            text: card.title
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
        AnyScriptLabel {
            objectName: "calendarNoticeWords"
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Paragraph
            tone: Label.Soft
            text: card.words
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
        CalendarActions {
            objectName: "calendarNoticeActions"
            visible: actions.length > 0
            width: parent.width
            topPadding: Theme.space4
            actions: card.notice.actions ?? []
            onChosen: (id) => card.chosen(id)
        }
    }

    Accessible.role: Accessible.StaticText
    Accessible.name: sentence
}
