pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// One message in the reading pane (DESIGN §3.1): who it is from and its details, the invitation,
// the blocked pictures, the files and the body. On its own it stands on the pane; in a conversation
// it is a card, one line until it is opened.
Item {
    id: message

    required property int index
    // This is no message but the line in place of folded ones.
    required property string moreText
    // The date heading above it; empty for none.
    required property string heading
    required property bool open
    required property bool unread
    required property string sender
    required property string address
    required property string initials
    required property string summary
    required property string time
    required property string preview
    required property string spokenName
    required property bool nameMismatch
    required property var people
    required property var invitation
    required property bool picturesBlocked
    required property string picturesMissing
    required property string picturesFrom
    required property var attachments
    required property string bodyState
    required property string bodyText
    required property var quotes
    required property var links
    required property string page
    required property bool paper
    required property string errorReason
    required property string errorDetails

    readonly property bool isMore: moreText.length > 0
    // Between the heading and the message, as between two messages.
    property real gap: Theme.space14
    readonly property real cardTop: headingText.visible ? headingText.height + gap : 0
    property bool detailsShown: false

    // On screen or about to be (the pane says so): only then a folded message is more than its
    // place, which is as high as the line will be.
    property bool near: false
    readonly property real foldedHeight: Math.max(Theme.avatarCard, Theme.textBaseLine)
                                         + 2 * Theme.space10 + 2 * Theme.borderWidth

    // Near enough for the view of an HTML message, which the pane decides.
    property bool live: false
    // Its page is not drawn (yet), so how high it is may be a guess.
    readonly property bool waiting: hasPage && ((whole.item as Whole)?.waiting ?? true)
    // Its page is on its way to the screen, whether another is there until then or not.
    readonly property bool isDrawing: pageView?.bodyState === "loading"
    // Its page has no height yet.
    readonly property bool isUnmeasured: isDrawing || (pageView?.bodyState === "shown" && !pageView.laidOut)
    readonly property bool starved: pageView?.starved ?? false
    readonly property bool hasPage: open && !isMore && bodyState === "html"

    // The core's object, whose rows these are.
    property var reading
    // The search whose words are marked in the text; null where there is none.
    property var search: null
    // It is one of several.
    property bool card: false
    property Component htmlView

    // What shows an HTML message, for the pane to scroll it; null for any other.
    readonly property var pageView: (whole.item as Whole)?.pageView ?? null

    signal proposeRequested(Item button, bool fromKeyboard)
    signal unfoldMoreRequested(bool byKeyboard)
    signal lackingPicturesRequested()

    // Opening takes the folded row away: the keyboard goes on from the sender.
    function unfold(byKeyboard: bool) {
        reading.setOpen(index, true)
        const opened = whole.item as Whole
        if (byKeyboard && opened)
            opened.senderItem.forceActiveFocus(Qt.TabFocusReason)
    }

    // The keyboard goes on here.
    function takeFocus() {
        near = true
        const stop = isMore ? more.item as Item : open ? (whole.item as Whole)?.senderItem : folded.item as Item
        stop?.forceActiveFocus(Qt.TabFocusReason)
    }

    function fold() {
        near = true
        reading.setOpen(index, false)
        if (folded.item)
            (folded.item as Item).forceActiveFocus(Qt.TabFocusReason)
    }

    objectName: "readingMessage"
    implicitHeight: isMore ? more.height
                  : open ? whole.y + whole.height + (card ? Theme.space14 : 0) : cardTop + foldedHeight

    Label {
        id: headingText

        objectName: "messageHeading"
        visible: message.heading.length > 0
        width: parent.width
        topPadding: Theme.space2
        bottomPadding: Theme.space2
        textStyle: Label.Sm
        weight: Theme.weightMedium
        tone: Label.Muted
        text: message.heading
        elide: Text.ElideRight
        Accessible.role: Accessible.Heading
    }

    Rectangle {
        objectName: "messageCard"
        visible: message.card && !message.isMore
        anchors.fill: parent
        anchors.topMargin: message.cardTop
        radius: Theme.radiusCard
        color: Theme.window
        border.width: Theme.borderWidth
        border.color: Theme.border
    }

    Loader {
        id: folded

        y: message.cardTop
        width: parent.width
        height: message.foldedHeight
        active: !message.open && message.near && !message.isMore
        sourceComponent: ReadingFolded {
            objectName: "foldedMessage"
            senderName: message.sender
            initials: message.initials
            unread: message.unread
            preview: message.preview
            time: message.time
            spokenName: message.spokenName
            onClicked: message.unfold(visualFocus)
            onUnfoldRequested: message.unfold(true)
        }
    }

    Loader {
        id: more

        width: parent.width
        active: message.isMore
        sourceComponent: ConversationMore {
            objectName: "moreMessages"
            text: message.moreText
            onUnfoldRequested: message.unfoldMoreRequested(visualFocus)
        }
    }

    Loader {
        id: whole

        x: message.card ? Theme.space16 : 0
        y: message.cardTop + (message.card ? Theme.space14 : 0)
        width: parent.width - 2 * x
        active: message.open
        sourceComponent: Whole {}
    }

    component Whole: Column {
        readonly property alias senderItem: senderRow
        readonly property var pageView: messageBody.pageView
        readonly property bool waiting: messageBody.wantsPlaceholder

        spacing: message.card ? Theme.space10 : Theme.space14

        ReadingSender {
            id: senderRow

            objectName: "senderRow"
            width: parent.width
            card: message.card
            senderName: message.sender
            address: message.address
            initials: message.initials
            summary: message.summary
            unread: message.unread
            detailsOpen: message.detailsShown
            onClicked: message.detailsShown = !message.detailsShown
            // Left folds a message of a conversation, as it closes one in the list.
            Keys.onLeftPressed: (event) => {
                event.accepted = message.card
                if (message.card)
                    message.fold()
            }
        }

        Item {
            objectName: "nameMismatch"
            visible: message.nameMismatch
            width: parent.width
            implicitHeight: mismatchText.implicitHeight

            Icon {
                y: Math.round((Theme.textMdLine - height) / 2)
                glyph: "warning"
                size: Theme.iconRow
                color: Theme.warning
            }

            Label {
                id: mismatchText

                x: Theme.iconRow + Theme.space8
                width: parent.width - x
                wrapMode: Text.Wrap
                textStyle: Label.Md
                tone: Label.Soft
                text: "This name doesn't match the sender's address."
                Accessible.role: Accessible.AlertMessage
            }
        }

        Loader {
            objectName: "detailsLoader"
            width: parent.width
            visible: message.detailsShown
            active: message.detailsShown
            sourceComponent: ReadingDetails {
                objectName: "senderDetails"
                people: message.people
                onCopyRequested: (person) => message.reading.copyAddress(message.index, person)
            }
        }

        Repeater {
            model: message.invitation
            delegate: ReadingInvitation {
                objectName: "invitationCard"
                width: message.width - 2 * whole.x
                // It differs from what is round it.
                color: message.card ? Theme.pane : Theme.window
                onAnswered: (answer) => message.reading.answerInvitation(message.index, answer)
                onProposeRequested: (button, fromKeyboard) => message.proposeRequested(button, fromKeyboard)
                onRemoveRequested: message.reading.removeFromCalendar(message.index)
            }
        }

        ReadingPictures {
            objectName: "picturesBar"
            visible: message.picturesBlocked || message.picturesMissing.length > 0
            width: parent.width
            from: message.picturesFrom
            missing: message.picturesMissing
            onOnceRequested: message.reading.showPictures(message.index)
            onShowRequested: message.lackingPicturesRequested()
            onAlwaysRequested: message.reading.alwaysShowPictures(message.index)
        }

        Flow {
            id: cards

            // The cards beside each other are as high as the highest of them.
            function rowHeight(index: int): real {
                const width = files.count > 0 ? files.itemAt(0)?.width ?? 1 : 1
                const columns = Math.max(1, Math.floor((cards.width + spacing) / (width + spacing)))
                const first = index - index % columns
                let highest = 0
                for (let at = first; at < Math.min(files.count, first + columns); ++at)
                    highest = Math.max(highest, files.itemAt(at)?.implicitHeight ?? 0)
                return highest
            }

            objectName: "attachments"
            visible: files.count > 0
            width: parent.width
            spacing: Theme.space8

            Repeater {
                id: files

                model: message.attachments
                delegate: ReadingAttachment {
                    required property int index

                    objectName: "attachmentCard"
                    width: Math.min(implicitWidth, cards.width)
                    height: Math.max(implicitHeight, cards.rowHeight(index))
                    onOpenRequested: message.reading.openAttachment(message.index, index)
                    onSaveRequested: message.reading.saveAttachment(message.index, index)
                    onRetryRequested: message.reading.tryAttachmentAgain(message.index, index)
                }
            }
        }

        TextButton {
            objectName: "saveAll"
            // Its words sit on the content's edge.
            x: -leftPadding
            visible: files.count > 3
            text: "Save all"
            Accessible.name: "Save all files"
            onClicked: message.reading.saveAllAttachments(message.index)
        }

        ReadingBody {
            id: messageBody

            objectName: "messageBody"
            width: parent.width
            row: message.index
            bodyState: message.bodyState
            bodyText: message.bodyText
            quotes: message.quotes
            links: message.links
            page: message.page
            paper: message.paper
            ground: message.card ? Theme.window : Theme.pane
            errorReason: message.errorReason
            errorDetails: message.errorDetails
            search: message.search
            reading: message.reading
            htmlView: message.htmlView
            live: message.live
        }
    }
}
