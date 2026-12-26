pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What is under a message's header (DESIGN §3.1, "Body" and "States"): its text, its HTML in the
// locked-down view, four static bars while it is on its way, or why it is not here and what to do.
// The core decides which; the words that never change are written here.
Item {
    id: body

    required property int row
    required property string bodyState
    required property string bodyText
    required property var quotes
    required property var links
    required property string page
    required property bool paper
    // A message on paper is dark, and so is its paper.
    property bool darkened: false
    required property string errorReason
    required property string errorDetails
    required property var reading
    property var search: null
    // What the message stands on: the pane, or its card in a conversation.
    property color ground: Theme.pane
    // Draws an HTML message (ARCHITECTURE §9.5).
    required property Component htmlView
    // An HTML message has its view (ReadingHtml).
    property bool live: true

    readonly property bool wantsPlaceholder: bodyState === "loading"
        || bodyState === "html" && ((shown.item as ReadingHtml)?.waiting ?? true)
    // Set `bodyPlaceholderDelay` after the wait began: a body that comes at once shows no bars.
    property bool placeholderShown: false
    property bool detailsOpen: false

    // What shows an HTML message; null for any other.
    readonly property var pageView: (shown.item as ReadingHtml)?.pageView ?? null

    implicitHeight: Math.max(shown.item ? (shown.item as Item).implicitHeight : 0,
                             waiting.item ? (waiting.item as Item).implicitHeight : 0)

    onBodyStateChanged: detailsOpen = false

    Timer {
        interval: Theme.bodyPlaceholderDelay
        running: body.wantsPlaceholder
        onTriggered: body.placeholderShown = true
    }
    onWantsPlaceholderChanged: placeholderShown = false

    Loader {
        id: shown

        objectName: "bodyLoader"
        width: parent.width
        sourceComponent: {
            switch (body.bodyState) {
            case "text": return textBody
            case "html": return htmlBody
            case "offline": return offlineNotice
            case "error": return errorNotice
            case "gone": return goneNotice
            default: return null
            }
        }
    }

    // Over a page that is not drawn yet, so that no empty sheet of paper is seen.
    Rectangle {
        objectName: "bodyCover"
        anchors.fill: parent
        visible: body.bodyState === "html" && body.wantsPlaceholder
        color: body.ground
    }

    Loader {
        id: waiting

        width: parent.width
        sourceComponent: body.wantsPlaceholder && body.placeholderShown ? placeholder : null
    }

    Component {
        id: textBody

        ReadingText {
            bodyText: body.bodyText
            quotes: body.quotes
            links: body.links
            zoom: body.reading.zoom
            marks: body.search && body.search.marking >= 0 ? body.search.marksOf("body", bodyText) : ""
            onLinkActivated: (url) => body.reading.openLink(body.row, url)
            onLinkPointed: (url) => body.reading.pointAtLink(url)
        }
    }

    Component {
        id: htmlBody

        ReadingHtml {
            page: body.page
            paper: body.paper
            darkened: body.darkened
            ground: body.ground
            zoom: body.reading.zoom
            htmlView: body.htmlView
            live: body.live
            search: body.search
            onLinkActivated: (url) => body.reading.openLink(body.row, url)
            onLinkPointed: (url) => body.reading.pointAtLink(url)
        }
    }

    Component {
        id: placeholder

        Column {
            objectName: "bodyPlaceholder"
            topPadding: Theme.space6
            spacing: Theme.space12

            Repeater {
                model: [Theme.placeholderBodyFirst, Theme.placeholderBodySecond, Theme.placeholderBodyThird,
                        Theme.placeholderBodyFourth]
                delegate: PlaceholderBar {
                    required property real modelData

                    part: modelData
                    space: body.width
                    implicitHeight: Theme.placeholderBarBody
                }
            }

            Accessible.role: Accessible.StaticText
            Accessible.name: "Getting this message…"
        }
    }

    Component {
        id: offlineNotice

        Column {
            objectName: "bodyOffline"
            topPadding: Theme.space20
            spacing: Theme.space12

            Label {
                width: Math.min(body.width, Theme.scaled(Theme.bodyNoticeWidth))
                wrapMode: Text.Wrap
                textStyle: Label.Lg
                tone: Label.Soft
                text: "This message isn't on this computer yet. It will load when you're back online."
            }

            RetryButton {}
        }
    }

    Component {
        id: errorNotice

        Column {
            objectName: "bodyError"
            topPadding: Theme.space12
            spacing: Theme.space12

            Label {
                width: body.width
                wrapMode: Text.Wrap
                textStyle: Label.Lg
                weight: Theme.weightMedium
                text: "Couldn't load this message."
            }

            Label {
                objectName: "bodyErrorReason"
                width: body.width
                wrapMode: Text.Wrap
                textStyle: Label.Paragraph
                tone: Label.Soft
                text: body.errorReason
            }

            RetryButton {}

            TextButton {
                objectName: "bodyDetailsButton"
                // Its glyph sits on the content's edge.
                x: -leftPadding
                visible: body.errorDetails.length > 0
                tone: TextButton.Soft
                font.pixelSize: Theme.textMd
                iconName: body.detailsOpen ? "chevron-down" : "chevron-right"
                iconSize: Theme.iconSm
                text: "Details"
                onClicked: body.detailsOpen = !body.detailsOpen
                Accessible.expandable: true
                Accessible.expanded: body.detailsOpen
            }

            CopyBox {
                objectName: "bodyDetails"
                color: Qt.colorEqual(body.ground, Theme.window) ? Theme.pane : Theme.window
                visible: body.detailsOpen && body.errorDetails.length > 0
                width: body.width
                wrapping: true
                text: body.errorDetails
                buttonText: "Copy details"
                onCopyRequested: body.reading.copyErrorDetails(body.row)
            }
        }
    }

    Component {
        id: goneNotice

        Label {
            objectName: "bodyGone"
            topPadding: Theme.space20
            wrapMode: Text.Wrap
            textStyle: Label.Lg
            tone: Label.Soft
            text: "This message was moved or deleted in another app."
        }
    }

    component RetryButton: Button {
        objectName: "bodyRetry"
        size: Button.Small
        leftPadding: Theme.space14
        rightPadding: Theme.space14
        text: "Try again"
        onClicked: body.reading.tryAgain(body.row)
    }
}
