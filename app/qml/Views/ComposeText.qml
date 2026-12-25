pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The text of a mail being written (DESIGN §3.2): what the user writes, the signature, and the quoted
// mail behind its fold, each with an editor of its own, so that changing the signature or folding the
// quote never touches the text. It scrolls with the cursor. A link under the cursor and a chosen
// picture have their small bars here. What is written is handed to the core when it asks
// (`contentWanted`) and before anything that depends on it (`flush`).
FocusScope {
    id: root

    required property var draft
    property real paddingHorizontal: Theme.space24
    property real paddingVertical: Theme.space18

    // Where the panel for a new link opens.
    property Item linkButton: null
    // What the text is, for screen readers.
    property string bodyName: "Message"
    // The part the formatting bar works on: the one used last.
    property RichTextArea current: bodyPart
    readonly property alias bodyArea: bodyPart
    readonly property alias signatureArea: signaturePart
    readonly property alias quoteArea: quotePart
    readonly property real contentHeight: column.height
    readonly property bool used: activeFocus
    readonly property bool quoteOpen: draft.hasQuote && draft.quoteShown

    // What is said above the quote of an encrypted message, or in place of one (`DraftProtection.quote`); null where nothing is.
    property var quoteNotice: null

    signal pictureRequested()
    signal quoteNoticeActed(string action)

    function focusText(reason: int) {
        current = bodyPart
        bodyPart.forceActiveFocus(reason)
    }

    // Gives the core the text as it is now.
    function flush() {
        draft.setContent(bodyPart.html(), signaturePart.html(), quotePart.html())
    }

    function load(part: string) {
        if (part === "body")
            bodyPart.load(draft.bodyHtml)
        else if (part === "signature")
            signaturePart.load(draft.signatureHtml)
        else if (part === "quote")
            quotePart.load(draft.quoteHtml)
    }

    function openLinkPanel() {
        linkPanel.openFor(current, linkButton)
    }

    // Shows the cursor of the part that has it.
    function follow() {
        const area = current
        if (!area.activeFocus)
            return
        const cursor = area.mapToItem(column, 0, area.cursorRectangle.y).y
        const height = area.cursorRectangle.height
        if (cursor < flick.contentY)
            flick.contentY = Math.max(0, cursor - paddingVertical)
        else if (cursor + height > flick.contentY + flick.height)
            flick.contentY = Math.min(Math.max(0, flick.contentHeight - flick.height),
                                      cursor + height + paddingVertical - flick.height)
    }

    Component.onCompleted: ["body", "signature", "quote"].forEach(load)

    Connections {
        target: root.draft

        function onContentReplaced(part: string) {
            root.load(part)
        }

        function onContentWanted() {
            root.flush()
        }

        function onMentionFound(words: string) {
            bodyPart.mark(words)
        }

        // A picture the text calls by `name`; every part may.
        function onPictureReady(name: string, bytes: var, place: bool) {
            let known = false
            for (const area of [bodyPart, signaturePart, quotePart])
                known = Editor.addPicture(area.textDocument, name, bytes) || known
            if (known && place)
                root.current.insertPicture(name)
        }
    }

    component Part: RichTextArea {
        id: part

        required property string partName

        width: column.width - 2 * root.paddingHorizontal
        readOnly: root.draft.held
        x: root.paddingHorizontal

        onEdited: root.draft.edited(partName)
        onActiveFocusChanged: {
            if (activeFocus)
                root.current = part
        }
        onCursorRectangleChanged: Qt.callLater(root.follow)
        onLinkRequested: root.openLinkPanel()
        onLinkOpened: (target) => root.draft.openLink(target)
        onPicturePasted: root.draft.takeClipboard(false)
        onFilesPasted: root.draft.takeClipboard(false)
        onPastedInPart: root.draft.pastedInPart(partName)
        onPictureMenuRequested: pictureMenu.openAt(part)
    }

    Flickable {
        id: flick

        objectName: "composeFlick"
        anchors.fill: parent
        contentWidth: width
        contentHeight: column.height
        boundsBehavior: Flickable.StopAtBounds
        interactive: contentHeight > height
        clip: true

        T.ScrollBar.vertical: ScrollBar {}

        // The empty rest of the page belongs to the text.
        MouseArea {
            objectName: "composeRest"
            width: flick.width
            height: Math.max(flick.height, column.height)
            cursorShape: Qt.IBeamCursor
            onClicked: {
                bodyPart.forceActiveFocus(Qt.MouseFocusReason)
                bodyPart.cursorPosition = bodyPart.length
            }
        }

        Column {
            id: column

            width: flick.width
            topPadding: root.paddingVertical
            bottomPadding: root.paddingVertical

            Part {
                id: bodyPart

                objectName: "bodyArea"
                name: root.bodyName
                partName: "body"
                spelling: true
                focus: true
                onLeftDown: {
                    if (signaturePart.visible)
                        signaturePart.forceActiveFocus(Qt.TabFocusReason)
                    else if (quotePart.visible)
                        quotePart.forceActiveFocus(Qt.TabFocusReason)
                }
            }

            Item {
                width: 1
                height: Theme.composeSignatureGap
                visible: signaturePart.visible
            }

            Part {
                id: signaturePart

                objectName: "signatureArea"
                name: "Signature"
                partName: "signature"
                visible: root.draft.hasSignature
                font.pixelSize: Theme.textBase
                minimumLineHeight: Theme.paragraphLine
                color: Theme.muted
                onLeftUp: bodyPart.forceActiveFocus(Qt.BacktabFocusReason)
                onLeftDown: {
                    if (quotePart.visible)
                        quotePart.forceActiveFocus(Qt.TabFocusReason)
                }
            }

            Item {
                width: 1
                height: Theme.space16
                visible: fold.visible || secretNotice.visible
            }

            ProtectionNotice {
                id: secretNotice

                objectName: "quoteProtection"
                x: root.paddingHorizontal
                width: column.width - 2 * root.paddingHorizontal
                notice: root.quoteNotice ?? ({})
                onPane: false
                onActed: (action) => root.quoteNoticeActed(action)
                onFocusLeft: root.focusText(Qt.OtherFocusReason)
            }

            Item {
                width: 1
                height: Theme.space12
                visible: fold.visible && secretNotice.visible
            }

            T.Button {
                id: fold

                objectName: "quoteFold"
                x: root.paddingHorizontal
                visible: root.draft.hasQuote
                implicitWidth: implicitContentWidth + leftPadding + rightPadding
                implicitHeight: Theme.controlSm
                leftPadding: Theme.space10
                rightPadding: Theme.space10
                focusPolicy: Qt.TabFocus
                hoverEnabled: true
                text: root.draft.quoteShown ? "Hide quoted text" : "Show quoted text"
                onClicked: root.draft.setQuoteShown(!root.draft.quoteShown)

                contentItem: Row {
                    spacing: Theme.space6

                    Icon {
                        anchors.verticalCenter: parent.verticalCenter
                        glyph: root.draft.quoteShown ? "chevron-down" : "chevron-right"
                        size: Theme.iconSm
                        color: Theme.textSoft
                    }

                    Label {
                        anchors.verticalCenter: parent.verticalCenter
                        textStyle: Label.Sm
                        weight: Theme.weightMedium
                        tone: Label.Soft
                        text: fold.text
                        Accessible.ignored: true
                    }
                }

                background: Rectangle {
                    radius: height / 2
                    color: fold.down ? Theme.press : fold.hovered ? Theme.hover : Theme.none
                    border.width: Theme.borderWidth
                    border.color: Theme.border

                    FocusRing {
                        shown: fold.visualFocus
                        targetRadius: parent.radius
                    }
                }

                Keys.onReturnPressed: click()
                Keys.onEnterPressed: click()

                Accessible.role: Accessible.Button
                Accessible.name: text
                Accessible.onPressAction: click()
            }

            Label {
                objectName: "quoteIntro"
                visible: root.quoteOpen
                x: root.paddingHorizontal
                width: column.width - 2 * root.paddingHorizontal
                topPadding: Theme.space14
                bottomPadding: Theme.space8
                textStyle: Label.Md
                tone: Label.Muted
                text: root.draft.quoteIntro
                wrapMode: Text.Wrap
            }

            // A part of the quote is missing. Folded, it is said when it goes out like that.
            Item {
                visible: root.draft.hasQuote && root.draft.quoteMissing.length > 0
                width: 1
                height: quoteNotice.y + quoteNotice.height + Theme.space8

                NoticeBar {
                    id: quoteNotice

                    objectName: "quoteMissing"
                    x: root.paddingHorizontal
                    y: root.quoteOpen ? 0 : Theme.space8
                    width: column.width - 2 * root.paddingHorizontal
                    message: root.draft.quoteMissing
                }
            }

            Item {
                width: column.width
                height: quotePart.height
                visible: root.quoteOpen

                // The quoted mail as a whole stands behind one bar.
                Rectangle {
                    x: root.paddingHorizontal
                    width: Theme.quoteBarWidth
                    height: parent.height
                    color: Theme.borderStrong
                }

                Part {
                    id: quotePart

                    objectName: "quoteArea"
                    name: "Quoted text"
                    partName: "quote"
                    visible: root.quoteOpen
                    width: column.width - 2 * root.paddingHorizontal
                    leftPadding: Theme.quoteBarWidth + Theme.space14
                    font.pixelSize: Theme.textBase
                    minimumLineHeight: Theme.paragraphLine
                    color: Theme.muted
                    onLeftUp: {
                        const above = signaturePart.visible ? signaturePart : bodyPart
                        above.forceActiveFocus(Qt.BacktabFocusReason)
                    }
                }
            }
        }

        ComposeLinkBar {
            id: linkBar

            objectName: "linkBar"
            // Off while the panel edits the link or the text has a selection to work on.
            visible: root.used && root.current.link.length > 0 && !linkPanel.visible
                     && root.current.selectedText.length === 0
            target: root.current.link
            maximumWidth: column.width - 2 * root.paddingHorizontal

            readonly property point place: {
                const area = root.current
                const cursor = area.cursorRectangle
                return visible ? area.mapToItem(column, cursor.x, cursor.y + cursor.height) : Qt.point(0, 0)
            }
            x: Math.max(root.paddingHorizontal,
                        Math.min(place.x - width / 2, column.width - root.paddingHorizontal - width))
            y: place.y + Theme.space4
            onOpenRequested: root.draft.openLink(target)
            onEditRequested: root.openLinkPanel()
            onCopyRequested: Editor.copyLink(target)
            onRemoveRequested: {
                Editor.removeLink(root.current.textDocument, root.current.cursorPosition)
                root.current.refresh()
            }
        }
    }

    ComposeLinkPanel {
        id: linkPanel

        objectName: "linkPanel"
    }

    ComposePictureMenu {
        id: pictureMenu

        objectName: "pictureMenu"
        onAttachRequested: (name) => root.draft.attachPicture(name)
    }
}
