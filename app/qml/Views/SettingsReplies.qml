pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Settings → Automatic replies (DESIGN §3.22): for each account whether they go out, from when until when, and
// what they say. Unlike the other pages nothing goes out before the button at the foot: a half-written answer
// must not. The core (`replies`, ARCHITECTURE §9.13) says what is true, what can be changed and every
// sentence; it keeps what is typed, also when the dialog closes.
SettingsPage {
    id: page

    required property var replies
    readonly property bool formShown: replies.state === "form" || replies.state === "fixed"
    readonly property bool fixed: replies.state === "fixed"
    readonly property bool speaking: formShown && replies.mode > 0
    readonly property alias editor: replyText

    // Which text the editor has.
    property string loaded: ""

    // Where another device changed the text that is edited, the caret stays where it was, as far as there is text.
    function load() {
        const at = replyText.cursorPosition
        const which = replies.account + " " + replies.text
        replyText.load(replies.html)
        replyText.cursorPosition = loaded === which ? Math.min(at, replyText.length) : 0
        loaded = which
    }

    // What is written so far is kept before anything replaces it.
    function keep() {
        settle.stop()
        if (replyText.dirty)
            replies.setHtml(replyText.html())
        replyText.dirty = false
    }

    // The contacts are to be shown.
    signal contactsRequested()

    title: "Automatic replies"

    Component.onCompleted: replies.open()
    Component.onDestruction: {
        keep()
        replies.close()
    }

    Connections {
        target: page.replies

        function onLeaving() {
            page.keep()
        }

        // Read anew while somebody types: what is typed stands, and the core hears of it.
        function onContentReplaced() {
            if (replyText.dirty) {
                page.keep()
                return
            }
            settle.stop()
            page.load()
            replyText.dirty = false
        }

        // What was asked for cannot be done with this: the keyboard goes where it is wrong.
        function onDatesRefused() {
            page.bringIntoSight(dates)
            dates.untilButton.forceActiveFocus(Qt.TabFocusReason)
        }

        function onAnnouncement(text: string) {
            page.Accessible.announce(text)
        }
    }

    // The core hears of a change when the typing rests, so the button knows that there is one.
    Timer {
        id: settle

        interval: Theme.typingRest
        onTriggered: page.keep()
    }

    TabGroup {
        id: accounts

        objectName: "replyAccounts"
        visible: page.replies.accountTitles.length > 1
        width: parent.width
        leftPadding: 0
        rightPadding: 0
        labels: page.replies.accountTitles
        dots: page.replies.accountsOn
        dotMeaning: "automatic replies are on"
        currentIndex: page.replies.account
        onChosen: (index) => {
            page.keep()
            page.replies.selectAccount(index)
        }
        Accessible.name: "Account"
    }

    // --- Nothing to show yet, or at all ------------------------------------------------------------

    Column {
        objectName: "repliesLoading"
        visible: page.replies.state === "loading"
        width: parent.width
        topPadding: Theme.space22
        spacing: Theme.space14

        Repeater {
            model: [0.48, 0.70, 0.62]

            PlaceholderBar {
                required property real modelData

                part: modelData
                space: page.column.width
                height: Theme.space12
            }
        }

        Accessible.role: Accessible.StatusBar
        Accessible.name: page.replies.pageTitle
        onVisibleChanged: if (visible) Accessible.announce(page.replies.pageTitle)
    }

    EmptyPicture {
        objectName: "repliesPage"
        visible: page.replies.state === "failed" || page.replies.state === "not-allowed"
        width: parent.width
        height: visible ? Math.max(Theme.scaled(Theme.settingWordsLeast), page.room - y) : 0
        glyph: page.replies.state === "failed" ? "error" : "lock"
        title: page.replies.pageTitle
        note: page.replies.pageNote
        action: page.replies.pageAction
        actionIcon: page.replies.state === "failed" ? "" : "open-window"
        actionSize: Button.Small
        onActed: page.replies.act()
    }

    // --- The form ------------------------------------------------------------------------------------

    Item {
        visible: page.formShown && page.replies.notice.length > 0
        width: parent.width
        implicitHeight: notice.height + Theme.space8

        NoticeBar {
            id: notice

            objectName: "repliesNotice"
            y: Theme.space8
            width: parent.width
            iconName: page.replies.noticeKind
            iconColor: page.replies.noticeKind === "error" ? Theme.negative
                     : page.replies.noticeKind === "warning" ? Theme.warning : Theme.muted
            message: page.replies.notice
            actionText: page.replies.noticeAction
            onActed: page.replies.act()
        }
    }

    Item {
        visible: page.formShown
        width: parent.width
        implicitHeight: mode.implicitHeight + Theme.space10

        OptionGroup {
            id: mode

            objectName: "replyMode"
            y: Theme.space8
            width: parent.width
            enabled: !page.fixed && !page.replies.saving
            labels: ["Off", "On", "Between two dates"]
            currentIndex: page.replies.mode
            onChosen: (index) => {
                page.keep()
                page.replies.setMode(index)
            }
            Accessible.name: "Automatic replies"
            Accessible.description: page.replies.modeNote
        }
    }

    Label {
        objectName: "replyModeNote"
        visible: page.formShown && text.length > 0
        width: parent.width
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: page.replies.modeNote
    }

    RepliesDates {
        id: dates

        objectName: "replyDates"
        visible: page.formShown && page.replies.mode === 2
        enabled: !page.fixed && !page.replies.saving
        width: parent.width
        replies: page.replies
    }

    SettingsHeading {
        visible: page.speaking
        text: "What it says"
        bottomPadding: Theme.space6
    }

    Item {
        visible: page.speaking && !box.unheard && page.replies.textMissing.length > 0
        width: parent.width
        implicitHeight: missing.height + Theme.space8

        NoticeBar {
            id: missing

            objectName: "replyMissing"
            width: parent.width
            message: page.replies.textMissing
        }
    }

    Rectangle {
        id: box

        readonly property bool several: page.replies.textNames.length > 1 && !page.fixed
        // In a narrow dialog the two names are over the text instead of beside it.
        readonly property bool beside: width >= Theme.signatureListWidth + Theme.scaled(Theme.settingChoiceWidth)
        readonly property bool outside: several && page.replies.text === 1
        readonly property bool unheard: page.replies.unheardText.length > 0

        objectName: "replyBox"
        visible: page.speaking
        width: parent.width
        height: (several && !beside ? names.ownHeight : 0)
                + (page.fixed ? Math.min(replyText.implicitHeight, Theme.scaled(Theme.replyEditorHeight)) + 2 * Theme.borderWidth
                              : Math.max(least, Math.min(wanted, page.room - y - narrowed.space - foot.least - Theme.space6)))
        readonly property real wanted: Theme.scaled(outside ? Theme.replyEditorTall : Theme.replyEditorHeight)
                                       + (audience.tight ? Theme.control : 0)
        // Smaller when that keeps the button in sight, but always with room for a few lines.
        readonly property real least: audience.height + formatBar.height + 4 * Theme.paragraphLine
        radius: Theme.radiusCard
        color: Theme.window
        border.width: Theme.borderWidth
        border.color: Theme.border

        T.Control {
            id: names

            objectName: "replyTexts"
            visible: box.several
            width: box.beside ? Theme.signatureListWidth : parent.width
            readonly property real ownHeight: implicitContentHeight + 2 * padding
            height: box.beside ? parent.height : ownHeight
            padding: Theme.space6
            focusPolicy: Qt.StrongFocus

            contentItem: Column {
                spacing: Theme.borderWidth

                Repeater {
                    model: page.replies.textNames

                    Rectangle {
                        id: entry

                        required property int index
                        required property string modelData
                        readonly property bool current: index === page.replies.text

                        objectName: "replyText" + index
                        width: parent?.width ?? 0
                        height: Theme.control
                        radius: Theme.radiusControl
                        color: current ? Theme.selection : hover.hovered ? Theme.hover : Theme.none

                        Rectangle {
                            visible: entry.current
                            width: Theme.selectionBar
                            height: parent.height
                            radius: width / 2
                            color: Theme.accent
                        }

                        Label {
                            x: Theme.space10
                            width: parent.width - 2 * x
                            anchors.verticalCenter: parent.verticalCenter
                            textStyle: Label.Base
                            tone: entry.current ? Label.Normal : Label.Soft
                            text: entry.modelData
                            elide: Text.ElideRight
                            Accessible.ignored: true
                        }

                        FocusRing {
                            shown: entry.current && names.visualFocus
                            inside: true
                        }
                        HoverHandler {
                            id: hover
                        }
                        TapHandler {
                            onTapped: {
                                page.choose(entry.index)
                                names.forceActiveFocus(Qt.MouseFocusReason)
                                names.focusReason = Qt.MouseFocusReason
                            }
                        }

                        Accessible.role: Accessible.ListItem
                        Accessible.name: modelData
                        Accessible.selectable: true
                        Accessible.selected: current
                    }
                }
            }

            Keys.onUpPressed: page.choose(0)
            Keys.onDownPressed: page.choose(1)

            Accessible.role: Accessible.List
            Accessible.name: "Who gets which text"
        }

        Rectangle {
            visible: names.visible
            x: box.beside ? names.width - width : 0
            y: box.beside ? 0 : names.height - height
            width: box.beside ? Theme.borderWidth : parent.width
            height: box.beside ? parent.height : Theme.borderWidth
            color: Theme.border
        }

        Item {
            id: textSide

            x: box.several && box.beside ? names.width : 0
            y: box.several && !box.beside ? names.height : 0
            width: parent.width - x
            height: parent.height - y

            Item {
                id: audience

                visible: box.outside
                width: parent.width
                // The button goes under the choice when both do not fit.
                readonly property real choiceEnd: audienceLabel.x + audienceLabel.implicitWidth + Theme.space8
                    + Theme.scaled(Theme.replyAudienceWidth) + (toContacts.visible ? toContacts.implicitWidth : 0)
                readonly property bool tight: copyOther.visible && choiceEnd + copyOther.implicitWidth + 2 * Theme.space8 > width
                readonly property real rowHeight: Math.max(Theme.headerHeight, Theme.control + Theme.space12)
                height: visible ? rowHeight + (tight ? Theme.control + Theme.space6 : 0) : 0

                Label {
                    id: audienceLabel

                    x: Theme.space14
                    height: audience.rowHeight
                    verticalAlignment: Text.AlignVCenter
                    tone: Label.Muted
                    text: "Who gets it"
                    Accessible.ignored: true
                }

                DropDown {
                    id: audienceChoice

                    objectName: "replyAudience"
                    anchors.left: audienceLabel.right
                    anchors.leftMargin: Theme.space8
                    y: Math.round((audience.rowHeight - height) / 2)
                    width: Math.min(Theme.scaled(Theme.replyAudienceWidth),
                                    parent.width - x - Theme.space8 - (toContacts.visible ? toContacts.width : 0))
                    small: true
                    enabled: !page.replies.saving
                    menuWidth: Theme.scaled(Theme.audienceMenuWidth)
                    menuLeft: true
                    name: "Who gets it"
                    choices: ["Anyone", "My contacts", "Nobody"]
                    notes: ["Also newsletters' addresses and strangers", "Only people in this account's contacts",
                            "Only your organisation gets a reply"]
                    currentIndex: page.replies.audience
                    onChosen: (index) => {
                        page.keep()
                        page.replies.setAudience(index)
                    }
                }

                // Who they are (DESIGN §3.37).
                TextButton {
                    id: toContacts

                    objectName: "showContacts"
                    visible: page.replies.audience === 1
                    anchors.left: audienceChoice.right
                    y: Math.round((audience.rowHeight - height) / 2)
                    font.pixelSize: Theme.textMd
                    text: "Contacts"
                    onClicked: page.contactsRequested()
                }

                TextButton {
                    id: copyOther

                    objectName: "copyOtherText"
                    visible: !box.unheard && page.replies.canCopyOther
                    x: audience.tight ? Theme.space14 - leftPadding : parent.width - width - Theme.space8
                    y: audience.tight ? audience.rowHeight - Theme.space4
                                      : Math.round((audience.rowHeight - height) / 2)
                    tone: TextButton.Soft
                    font.pixelSize: Theme.textMd
                    text: "Copy the other text"
                    onClicked: {
                        page.keep()
                        page.replies.copyOther()
                    }
                }

                Rectangle {
                    anchors.bottom: parent.bottom
                    width: parent.width
                    height: Theme.borderWidth
                    color: Theme.border
                }
            }

            Label {
                objectName: "replyUnheard"
                visible: box.unheard
                anchors.top: audience.bottom
                anchors.bottom: parent.bottom
                x: Theme.space14
                width: parent.width - 2 * x
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                tone: Label.Muted
                wrapMode: Text.Wrap
                text: page.replies.unheardText
            }

            FormatBar {
                id: formatBar

                objectName: "replyFormats"
                visible: !page.fixed && !box.unheard
                anchors.top: audience.bottom
                width: parent.width
                height: visible ? implicitHeight : 0
                enabled: !page.replies.saving
                area: replyText
                pictures: false
                onLinkRequested: linkPanel.openFor(replyText, formatBar.linkButton)
            }

            Rectangle {
                visible: formatBar.visible
                anchors.bottom: formatBar.bottom
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }

            Flickable {
                id: editorFlick

                visible: !box.unheard
                anchors.top: formatBar.bottom
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: Theme.borderWidth
                contentWidth: width
                contentHeight: replyText.height
                boundsBehavior: Flickable.StopAtBounds
                clip: true

                T.ScrollBar.vertical: ScrollBar {}

                RichTextArea {
                    id: replyText

                    // Changed since the core had it.
                    property bool dirty: false

                    objectName: "replyEditor"
                    name: page.replies.textNames.length > 1
                          ? "Automatic reply, " + (page.replies.textNames[page.replies.text] ?? "") : "Automatic reply"
                    width: editorFlick.width
                    height: Math.max(editorFlick.height, implicitHeight)
                    topPadding: Theme.space12
                    bottomPadding: Theme.space12
                    leftPadding: Theme.space14
                    rightPadding: Theme.space14
                    font.pixelSize: Theme.textBase
                    minimumLineHeight: Theme.paragraphLine
                    readOnly: page.fixed || page.replies.saving
                    onPastedInPart: page.replies.pastedInPart()
                    Component.onCompleted: page.load()
                    onEdited: {
                        dirty = true
                        settle.restart()
                    }
                    onActiveFocusChanged: if (!activeFocus) page.keep()
                    onCursorRectangleChanged: {
                        const end = cursorRectangle.y + cursorRectangle.height
                        if (end > editorFlick.contentY + editorFlick.height)
                            editorFlick.contentY = end - editorFlick.height
                        else if (cursorRectangle.y < editorFlick.contentY)
                            editorFlick.contentY = cursorRectangle.y
                    }
                    onLinkRequested: linkPanel.openFor(replyText, formatBar.linkButton)
                }
            }
        }

        ComposeLinkPanel {
            id: linkPanel
        }
    }

    // Fewer than all get it, by a setting at Google that my-mail leaves as it is.
    Label {
        id: narrowed

        readonly property real space: visible ? height + Theme.space6 : 0

        objectName: "replyNarrowed"
        visible: page.speaking && text.length > 0
        width: parent.width
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: page.replies.narrowedText
    }

    // --- The foot --------------------------------------------------------------------------------------

    // At the bottom of the dialog, or after the text when that is lower.
    Item {
        id: foot

        readonly property real least: (wide ? Math.max(actions.height, footWords.height)
                                            : actions.height + (actions.height > 0 ? Theme.space8 : 0) + footWords.height)
                                      + Theme.space12
        readonly property bool wide: actions.width + Theme.space20 + footWords.implicitWidth <= width || actions.width === 0

        visible: page.formShown
        width: parent.width
        height: Math.max(least, page.room - y)

        Row {
            id: actions

            y: parent.height - height - (foot.wide ? Math.max(0, (footWords.height - height) / 2)
                                                   : footWords.height + Theme.space8)
            spacing: Theme.space8

            Button {
                objectName: "replySave"
                visible: page.replies.saveText.length > 0
                variant: enabled ? Button.Primary : Button.Secondary
                enabled: page.replies.canSave
                text: page.replies.saveText
                onClicked: {
                    page.keep()
                    page.replies.save()
                }
            }

            Button {
                objectName: "replyDiscard"
                visible: page.replies.canDiscard
                text: "Discard changes"
                onClicked: {
                    settle.stop()
                    replyText.dirty = false
                    page.replies.discard()
                }
            }
        }

        Item {
            id: footWords

            readonly property bool pictured: page.replies.footKind.length > 0

            implicitWidth: footText.implicitWidth + footText.x
            width: Math.min(implicitWidth, foot.wide && actions.width > 0 ? parent.width - actions.width - Theme.space20
                                                                          : parent.width)
            height: footText.height
            x: foot.wide ? parent.width - width : 0
            y: parent.height - height - (foot.wide ? Math.max(0, (actions.height - height) / 2) : 0)

            Icon {
                visible: footWords.pictured
                y: Math.round((Theme.noteLine - height) / 2)
                glyph: page.replies.footKind === "on" ? "check" : footWords.pictured ? "info" : ""
                size: Theme.iconRow
                color: page.replies.footKind === "on" ? Theme.positive : Theme.muted
            }

            Label {
                id: footText

                objectName: "replyFoot"
                x: footWords.pictured ? Theme.iconRow + Theme.space6 : 0
                width: parent.width - x
                textStyle: Label.Note
                tone: Label.Muted
                wrapMode: Text.Wrap
                text: page.replies.footText
            }
        }
    }

    function choose(index: int) {
        if (index === replies.text)
            return
        keep()
        replies.selectText(index)
    }
}
