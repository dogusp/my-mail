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
    // That it has several, which are among its files; empty otherwise.
    required property string invitationsText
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
    // It is wanted dark in the dark theme, when it has colours of its own.
    required property bool darkened
    required property string errorReason
    required property string errorDetails
    required property bool picturesNever
    // What of it is signed or encrypted (DESIGN §3.39).
    required property var protection

    // Only the dark theme darkens, and only what has colours of its own.
    readonly property bool canDarken: bodyState === "html" && paper && Theme.dark && !Theme.contrast

    readonly property var marks: protection.marks ?? []
    readonly property var frames: protection.frames ?? []
    // The one of its marks that the panel is open under.
    property Item openMark: null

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

    // A press on somebody's name asks for the small card (DESIGN §3.38).
    property bool opensPeople: false

    signal proposeRequested(Item button, bool fromKeyboard)
    signal personRequested(string address, string name, Item place, Item asker, bool byKeyboard)
    signal unfoldMoreRequested(bool byKeyboard)
    signal lackingPicturesRequested()
    // What a mark means.
    signal protectionRequested(Item mark, bool byKeyboard)

    // A question about an answer to its invitation is over.
    function takeKeyboardBack() {
        (whole.item as Whole)?.takeKeyboardBack()
    }

    // A button of what is said of a signature or of encryption.
    function actOnProtection(part: string, action: string, byKeyboard: bool) {
        if (action === "explain")
            (whole.item as Whole)?.explain(byKeyboard)
        else
            reading.actOnProtection(index, part, action)
    }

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

        function takeKeyboardBack() {
            (invitationCards.itemAt(0) as ReadingInvitation)?.takeKeyboardBack()
        }

        // The mark that warns is the last one.
        function explain(byKeyboard: bool) {
            const mark = marks.itemAt(marks.count - 1)
            if (mark)
                message.protectionRequested(mark, byKeyboard)
        }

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
            opensPerson: message.opensPeople && message.address.length > 0
            canDarken: message.canDarken
            darkened: message.darkened
            onDarkenedRequested: (on) => message.reading.setDarkened(message.index, on)
            onClicked: {
                if (opensPerson)
                    message.personRequested(message.address, message.sender, place, senderRow, visualFocus)
                else
                    message.detailsShown = !message.detailsShown
            }
            onDetailsRequested: message.detailsShown = !message.detailsShown
            // Left folds a message of a conversation, as it closes one in the list.
            Keys.onLeftPressed: (event) => {
                event.accepted = message.card
                if (message.card)
                    message.fold()
            }
        }

        SenderWarning {
            objectName: "nameMismatch"
            visible: message.nameMismatch
            text: "This name doesn't match the sender's address."
        }

        SenderWarning {
            objectName: "otherSender"
            visible: text.length > 0
            text: message.protection.otherSender ?? ""
        }

        // In line with the sender's name.
        Flow {
            objectName: "protectionMarks"
            x: (message.card ? Theme.avatarCard + Theme.space10 : Theme.avatarLg + Theme.space12) - Theme.space6
            visible: marks.count > 0
            width: parent.width - x
            spacing: Theme.space4

            Repeater {
                id: marks

                model: message.marks.length
                delegate: ProtectionMark {
                    required property int index
                    readonly property var mark: message.marks[index] ?? ({})

                    objectName: "protectionMark"
                    width: Math.min(implicitWidth, parent?.width ?? implicitWidth)
                    glyph: mark.icon ?? ""
                    tone: mark.tone ?? ""
                    text: mark.text ?? ""
                    spoken: mark.spoken ?? ""
                    shown: message.openMark === this
                    onClicked: message.protectionRequested(this, visualFocus)
                }
            }
        }

        ProtectionNotice {
            width: parent.width
            onPane: !message.card
            notice: message.protection.notices?.[0] ?? ({})
            onActed: (action, byKeyboard) => message.actOnProtection("", action, byKeyboard)
            onUnlockRequested: (passphrase, kept) => message.reading.unlockKey(message.index, "", passphrase, kept)
            onKeyTried: (choice) => message.reading.tryKey(message.index, "", choice)
            onFocusLeft: senderRow.forceActiveFocus(Qt.TabFocusReason)
        }

        Loader {
            objectName: "detailsLoader"
            width: parent.width
            visible: message.detailsShown
            active: message.detailsShown
            sourceComponent: ReadingDetails {
                objectName: "senderDetails"
                people: message.people
                opensPeople: message.opensPeople
                onPersonRequested: (address, name, place, asker, byKeyboard) =>
                    message.personRequested(address, name, place, asker, byKeyboard)
                onCopyRequested: (person) => message.reading.copyAddress(message.index, person)
            }
        }

        Repeater {
            id: invitationCards

            model: message.invitation
            delegate: ReadingInvitation {
                objectName: "invitationCard"
                width: message.width - 2 * whole.x
                // It differs from what is round it.
                color: message.card ? Theme.pane : Theme.window
                onAnswered: (answer) => message.reading.answerInvitation(message.index, answer)
                onProposeRequested: (button, fromKeyboard) => message.proposeRequested(button, fromKeyboard)
                onRemoveRequested: message.reading.removeFromCalendar(message.index)
                onSendAgainRequested: message.reading.sendAnswerAgain(message.index)
                onTakeRequested: message.reading.takeIntoCalendar(message.index)
                onTryCalendarRequested: message.reading.tryCalendarAgain(message.index)
                onShowRequested: message.reading.showInCalendar(message.index)
            }
        }

        ReadingInvitations {
            objectName: "invitationsBar"
            visible: text.length > 0
            width: parent.width
            text: message.invitationsText
        }

        ReadingPictures {
            objectName: "picturesBar"
            visible: message.picturesBlocked || message.picturesNever || message.picturesMissing.length > 0
            never: message.picturesNever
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
            visible: message.bodyState !== "closed"
            width: parent.width
            row: message.index
            bodyState: message.bodyState
            bodyText: message.bodyText
            quotes: message.quotes
            links: message.links
            page: message.page
            paper: message.paper
            darkened: message.canDarken && message.darkened
            ground: message.card ? Theme.window : Theme.pane
            errorReason: message.errorReason
            errorDetails: message.errorDetails
            search: message.search
            reading: message.reading
            htmlView: message.htmlView
            live: message.live
        }

        Repeater {
            model: message.frames.length
            delegate: ProtectionFrame {
                required property int index

                width: message.width - 2 * whole.x
                onPane: !message.card
                shown: message.frames[index] ?? ({})
                zoom: message.reading.zoom
                onActed: (action, byKeyboard) => message.actOnProtection(part, action, byKeyboard)
                onUnlockRequested: (passphrase, kept) => message.reading.unlockKey(message.index, part, passphrase, kept)
                onKeyTried: (choice) => message.reading.tryKey(message.index, part, choice)
                onLinkActivated: (url) => message.reading.openLink(message.index, url)
                onLinkPointed: (url) => message.reading.pointAtLink(url)
            }
        }
    }

    // Something about who it is from that the user should see.
    component SenderWarning: Item {
        id: warning

        required property string text

        width: parent?.width ?? 0
        implicitHeight: warningText.implicitHeight

        Icon {
            y: Math.round((Theme.textMdLine - height) / 2)
            glyph: "warning"
            size: Theme.iconRow
            color: Theme.warning
        }

        AnyScriptLabel {
            id: warningText

            x: Theme.iconRow + Theme.space8
            width: parent.width - x
            horizontalAlignment: Text.AlignLeft
            wrapMode: Text.Wrap
            textStyle: Label.Md
            tone: Label.Soft
            text: warning.text
            Accessible.role: Accessible.AlertMessage
        }
    }
}
