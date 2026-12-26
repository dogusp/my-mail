pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The chosen event, in the reading pane's place (DESIGN §3.15): what, when and where, Join and its link, who
// is invited and what they answered, and the first words of its description. Read only: answering is
// done from the invitation (§3.1), changing it in Outlook on the web until phase 2.
//
// Everything is the core's (`details`, ARCHITECTURE §9.10). The titles, names and words are what others
// wrote: plain text, never markup.
FocusScope {
    id: pane

    required property var details
    // In the agenda's place: what the arrow back says; empty where the agenda stands beside it.
    property string backText

    readonly property bool shown: details.state === "event"

    // Both buttons of the bar fit beside each other with their words; measured apart from them, as a
    // hidden button has another width.
    readonly property bool roomy: width - (backText.length > 0 ? 2 * Theme.control + place.implicitWidth : 0)
                                  >= mailWords.advanceWidth + browserWords.advanceWidth
                                           + 2 * (Theme.icon + Theme.space6 + 2 * Theme.space10)
                                           + 2 * Theme.space12 + Theme.space8

    TextMetrics {
        id: mailWords

        font.family: Theme.fontFamily
        font.pixelSize: Theme.textMd
        font.weight: Theme.weightMedium
        text: "Mail everyone"
    }
    TextMetrics {
        id: browserWords

        font: mailWords.font
        text: "Open in Outlook on the web"
    }

    function focusPane(reason: int) {
        if (shown && joinButton.visible)
            joinButton.forceActiveFocus(reason)
        else
            (shown ? scroller : restingPlace).forceActiveFocus(reason)
    }

    // What had the keyboard is not shown any more: another meeting was chosen, or it is gone.
    // Qt leaves it on what is hidden.
    readonly property Item focusItem: Window.activeFocusItem
    readonly property bool focusHidden: visible && activeFocus && (focusItem === pane || !(focusItem?.visible ?? true))
    onFocusHiddenChanged: if (focusHidden) Qt.callLater(pane.passKeysOn)

    function passKeysOn() {
        // Meanwhile it may have gone elsewhere, or the pane is being put away: its functions are gone then.
        if (pane.focusHidden)
            pane.focusPane(Qt.OtherFocusReason)
    }

    // The focus goes back to the list.
    signal backRequested()

    Keys.onEscapePressed: (event) => {
        event.accepted = true
        pane.backRequested()
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.pane
    }

    RestingPlace {
        id: restingPlace

        objectName: "agendaMeetingWords"
        anchors.fill: parent
        visible: !pane.shown
        words: nothing.text
    }

    Label {
        id: nothing

        objectName: "agendaNoEvent"
        visible: !pane.shown
        width: Math.max(0, parent.width - 2 * Theme.space40)
        x: Theme.space40
        y: Math.max(0, Math.round((parent.height - Theme.emptyStateLift - height) / 2))
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
        textStyle: Label.Lg
        weight: Theme.weightMedium
        text: pane.details.state === "gone" ? "This meeting isn't in your calendar any more."
                                            : "Select a meeting to see its details"
    }

    Toolbar {
        id: toolbar

        objectName: "agendaToolbar"
        visible: pane.shown || pane.backText.length > 0
        anchors.left: parent.left
        anchors.right: parent.right
        name: "Meeting"

        IconButton {
            objectName: "meetingBack"
            visible: pane.backText.length > 0
            iconName: "chevron-left"
            text: pane.backText
            shortcut: "Esc"
            onClicked: pane.backRequested()
        }
        ToolbarPlace {
            id: place

            text: pane.backText.length > 0 ? "Agenda" : ""
            room: toolbar.width
        }

        ToolbarButton {
            id: mailEveryone

            objectName: "mailEveryone"
            visible: pane.shown && pane.details.canMailEveryone
            iconName: "mail"
            text: "Mail everyone"
            onClicked: pane.details.mailEveryone()
        }

        trailing: [
            ToolbarButton {
                objectName: "openInBrowser"
                visible: pane.shown && pane.details.canOpenInBrowser && pane.roomy
                iconName: "open-window"
                text: "Open in Outlook on the web"
                onClicked: pane.details.openInBrowser()
            },
            IconButton {
                objectName: "openInBrowserIcon"
                visible: pane.shown && pane.details.canOpenInBrowser && !pane.roomy
                iconName: "open-window"
                text: "Open in Outlook on the web"
                onClicked: pane.details.openInBrowser()
            }
        ]
    }

    Rectangle {
        visible: toolbar.visible
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: toolbar.bottom
        height: Theme.borderWidth
        color: Theme.border
    }

    Flickable {
        id: scroller

        objectName: "agendaScroller"
        visible: pane.shown
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: toolbar.bottom
        anchors.bottom: parent.bottom
        contentWidth: width
        contentHeight: column.height + 2 * Theme.space20
        boundsBehavior: Flickable.StopAtBounds
        acceptedButtons: Qt.NoButton
        clip: true

        function scrollBy(distance: real) {
            contentY = Math.max(0, Math.min(Math.max(0, contentHeight - height), contentY + distance))
        }

        T.ScrollBar.vertical: ScrollBar {}

        // Another event starts at its top.
        Connections {
            target: pane.details

            function onReplaced() {
                scroller.contentY = 0
            }
        }

        Column {
            id: column

            x: Theme.space28
            y: Theme.space20
            width: Math.max(0, scroller.width - 2 * x)
            spacing: Theme.space14

            AnyScriptLabel {
                objectName: "agendaDetailsTitle"
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                wrapMode: Text.Wrap
                textStyle: Label.TitleLg
                text: pane.details.title
                Accessible.role: Accessible.Heading
            }

            Column {
                width: parent.width
                spacing: Theme.space6

                Fact {
                    objectName: "detailsWhen"
                    glyph: "clock"
                    words: pane.details.whenText
                }
                Fact {
                    objectName: "detailsPlace"
                    glyph: pane.details.online ? "video" : "place"
                    words: pane.details.placeText
                }
                Fact {
                    objectName: "detailsRepeats"
                    glyph: "retry"
                    words: pane.details.repeatsText
                }
            }

            Flow {
                visible: pane.details.joinable
                width: parent.width
                spacing: Theme.space8

                Button {
                    id: joinButton

                    objectName: "detailsJoin"
                    visible: pane.details.joinable
                    variant: Button.Primary
                    iconName: "video"
                    text: "Join"
                    onClicked: pane.details.join()
                }
                Button {
                    objectName: "detailsCopyLink"
                    // As wide with either word, so nothing moves.
                    implicitWidth: Math.ceil(Math.max(implicitContentWidth, copyWidth.advanceWidth + 1)) + leftPadding + rightPadding
                    text: copied.running ? "Copied" : "Copy the link"
                    onClicked: {
                        pane.details.copyLink()
                        copied.restart()
                        Accessible.announce("Copied")
                    }

                    TextMetrics {
                        id: copyWidth

                        font.family: Theme.fontFamily
                        font.pixelSize: Theme.textBase
                        font.weight: Theme.weightMedium
                        text: "Copy the link"
                    }
                    Timer {
                        id: copied

                        interval: Theme.copiedFeedback
                    }
                }
            }

            Column {
                objectName: "detailsPeople"
                visible: pane.details.peopleText.length > 0
                width: parent.width

                Label {
                    objectName: "detailsInvited"
                    width: parent.width
                    topPadding: Theme.space6
                    bottomPadding: Theme.space6
                    horizontalAlignment: Text.AlignLeft
                    wrapMode: Text.Wrap
                    textStyle: Label.Sm
                    weight: Theme.weightMedium
                    tone: Label.Muted
                    text: pane.details.peopleText
                    Accessible.role: Accessible.Heading
                }

                Repeater {
                    model: pane.details.people
                    delegate: Person {}
                }
            }

            AnyScriptLabel {
                objectName: "detailsPreview"
                visible: text.length > 0
                width: Math.min(parent.width, Math.round(Theme.bodyMaxWidth * Theme.textScale))
                wrapMode: Text.Wrap
                textStyle: Label.Lg
                tone: Label.Soft
                text: pane.details.preview
            }
        }

        activeFocusOnTab: contentHeight > height || activeFocus
        Keys.onPressed: (event) => {
            if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
                return
            if (event.key === Qt.Key_Up)
                scrollBy(-Theme.space40)
            else if (event.key === Qt.Key_Down)
                scrollBy(Theme.space40)
            else if (event.key === Qt.Key_PageUp)
                scrollBy(Theme.space40 - height)
            else if (event.key === Qt.Key_PageDown || event.key === Qt.Key_Space)
                scrollBy(height - Theme.space40)
            else if (event.key === Qt.Key_Home)
                scrollBy(-contentHeight)
            else if (event.key === Qt.Key_End)
                scrollBy(contentHeight)
            else
                return
            event.accepted = true
        }

        FocusRing {
            parent: scroller
            shown: scroller.activeFocus
            inside: true
            targetRadius: 0
        }
    }

    component Fact: Item {
        id: fact

        property string glyph
        property string words

        visible: words.length > 0
        width: parent ? parent.width : 0
        implicitHeight: factWords.height

        Icon {
            id: factIcon

            y: Math.round((Theme.textBaseLine - height) / 2)
            glyph: fact.glyph
        }
        AnyScriptLabel {
            id: factWords

            objectName: "factWords"
            x: factIcon.width + Theme.space10
            width: parent.width - x
            horizontalAlignment: Text.AlignLeft
            wrapMode: Text.Wrap
            textStyle: Label.Base
            tone: Label.Soft
            text: fact.words
        }
    }

    component Person: Item {
        id: person

        required property string name
        required property string initials
        required property string answer
        required property string answerText
        required property string spokenName

        objectName: "detailsPerson"
        width: parent ? parent.width : 0
        implicitHeight: Theme.control

        Avatar {
            id: picture

            visible: person.initials.length > 0
            anchors.verticalCenter: parent.verticalCenter
            size: Theme.avatarCard
            textSize: Theme.textXs
            textColor: Theme.muted
            initials: person.initials
        }
        AnyScriptLabel {
            objectName: "personName"
            anchors.left: picture.right
            anchors.leftMargin: Theme.space10
            anchors.right: answerRow.left
            anchors.rightMargin: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            text: person.name
            elide: Text.ElideRight
            maximumLineCount: 1
            Accessible.ignored: true
        }
        Row {
            id: answerRow

            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.space6

            Icon {
                objectName: "personAnswerIcon"
                anchors.verticalCenter: parent.verticalCenter
                glyph: person.answer === "organiser" ? "person"
                     : person.answer === "accepted" ? "check"
                     : person.answer === "tentative" ? "info"
                     : person.answer === "declined" ? "window-close"
                     : person.answer === "none" ? "clock" : ""
                size: Theme.iconRow
                color: person.answer === "accepted" ? Theme.positive : Theme.muted
            }
            Label {
                objectName: "personAnswer"
                textStyle: Label.Md
                tone: Label.Soft
                text: person.answerText
                Accessible.ignored: true
            }
        }

        Accessible.role: Accessible.StaticText
        Accessible.name: spokenName
    }

    Connections {
        target: pane.details

        function onAnnouncement(text: string) {
            pane.Accessible.announce(text)
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Meeting"
}
