pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// One row of the message list (DESIGN §3.1, "Row anatomy"): the heading of its date section when
// it starts one, then the message: avatar, sender, conversation count and time, subject with its
// icons, preview. A message inside an expanded conversation (`child`) is indented and shows its
// sender, time and preview. A row the core has not read yet (`loaded` false) is a static
// placeholder of the same height, so nothing moves when it arrives.
//
// The list reuses its rows, so everything here is a plain binding on the row's roles: nothing is
// kept in the row but the pointer over it. The row speaks as the one sentence the core wrote.
Item {
    id: row

    required property int index
    required property bool loaded
    required property string section
    required property bool sectionStart
    required property bool child
    required property bool unread
    required property bool selected
    required property string sender
    required property string initials
    required property string time
    required property string subject
    required property string preview
    required property bool draft
    // "On this computer" for a draft that the server does not have yet.
    required property string hereText
    required property int conversationCount
    required property bool expanded
    required property bool importance
    required property bool invitation
    required property bool attachments
    required property bool flagged
    // Something of it is signed or encrypted; and what it is about is not known before it is opened (DESIGN §3.39).
    required property bool locked
    required property bool sealed
    required property string spokenName
    required property bool checked
    required property string category
    required property string categoryColour
    required property int categoryOthers
    required property string dueText
    required property bool overdue
    // The rest of a long conversation is brought from under this row (DESIGN §3.25): "Show 29 more".
    required property string moreText

    // Whether previews are shown (the list's setting), whether the window is the active one, and
    // whether this row has the list's keyboard focus and shows it.
    property bool previews: true
    property bool windowActive: true
    property bool focusShown: false
    property bool listFocused: false
    // The list's keys are on the line under the row, not on the row.
    property bool moreCurrent: false
    // Several messages are being selected: a box stands where the avatar was, and the selected rows
    // are the checked ones.
    property bool selecting: false
    // Its message is being dragged.
    property bool dragged: false
    // function(): var, what the pointer finds on the row (ARCHITECTURE §9.6, `quickActions`).
    property var quickActions: null

    signal pressed(point at)
    // A double click.
    signal openRequested()
    // A click with Ctrl or on the box, and one with Shift.
    signal toggleRequested()
    signal extendRequested()
    signal actionChosen(string command)
    // The menu, at a point of `item`.
    signal menuRequested(Item item, var at)
    // The messages are dragged: where the pointer is, in the window's own coordinates.
    signal dragStarted(point at)
    signal dragMoved(point at)
    signal dragEnded()
    signal expandRequested()
    signal moreRequested()

    readonly property bool conversation: conversationCount > 1

    // How many rows the list has.
    property int rowCount: 0
    // "3 of 159". Qt has no way to tell a screen reader the place in a list of which only the rows
    // on screen exist: it would count those. It stays as it is while the keys are here, because a
    // description that changes under them is read out again, with every message that comes.
    property string place
    readonly property bool here: focusShown || (listFocused && selected)

    Binding {
        target: row
        property: "place"
        value: (row.index + 1) + " of " + row.rowCount
        when: !row.here && row.rowCount > 0
        restoreMode: Binding.RestoreNone
    }

    // The keys have come to the line under the row.
    function announceMore() {
        row.Accessible.announce(moreText)
    }

    // The preview is the second line of a message inside a conversation, where there is no
    // subject to tell the messages apart, whatever the density and the setting.
    readonly property bool previewShown: child || (previews && Theme.messageRowLines > 2)
    readonly property bool avatarShown: !child && Theme.messageRowAvatar > 0
    readonly property bool filled: selecting ? checked : selected
    readonly property bool pointed: hover.hovered && loaded && !dragged
    // The box takes the avatar's place; where there is none, the words make room while selecting.
    readonly property bool boxShown: loaded && (selecting || (avatarShown && pointed))
    readonly property bool leading: avatarShown || selecting
    readonly property bool quickShown: quick.item !== null
    readonly property alias body: rowBody
    // Everything on `accentFill` is `accentOn` (DESIGN §2.1, "Two selections").
    readonly property bool lit: filled && windowActive
    readonly property color ink: lit ? Theme.accentOn : Theme.text
    readonly property color secondary: lit ? Theme.accentOn : filled ? Theme.textSoft : Theme.muted
    readonly property int lineWeight: unread ? Theme.weightSemiBold : Theme.weightRegular
    readonly property real headingHeight: sectionStart
        ? Theme.groupHeaderHeight + (index > 0 ? Theme.groupHeaderGap : 0) : 0

    implicitHeight: headingHeight + rowBody.height + (more.active ? more.height : 0)

    Loader {
        id: more

        objectName: "rowMore"
        anchors.left: parent.left
        anchors.right: parent.right
        y: row.headingHeight + rowBody.height
        active: row.moreText.length > 0
        sourceComponent: ConversationListMore {
            text: row.moreText
            current: row.moreCurrent && row.listFocused
            windowActive: row.windowActive
            focusShown: row.moreCurrent && row.focusShown
            onUnfoldRequested: row.moreRequested()
        }
    }

    Text {
        objectName: "sectionHeading"
        visible: row.sectionStart
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space18
        anchors.rightMargin: Theme.space18
        y: row.headingHeight - Theme.groupHeaderHeight
        height: Theme.groupHeaderHeight
        verticalAlignment: Text.AlignVCenter
        text: row.section
        textFormat: Text.PlainText
        font.family: Theme.fontFamily
        font.pixelSize: Theme.textSm
        font.weight: Theme.weightMedium
        color: Theme.muted
        elide: Text.ElideRight
        Accessible.role: Accessible.Heading
        Accessible.name: text
    }

    Item {
        id: rowBody

        objectName: "rowBody"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space6 + (row.child ? Theme.space16 : 0)
        anchors.rightMargin: Theme.space6
        y: row.headingHeight
        height: row.child || (Theme.messageRowLines > 2 && !row.previews)
                ? Theme.messageRowShortHeight : Theme.messageRowHeight

        SelectionFill {
            objectName: "rowSelection"
            anchors.fill: parent
            visible: row.filled
            content: true
            windowActive: row.windowActive
        }

        Rectangle {
            objectName: "rowOverlay"
            anchors.fill: parent
            radius: Theme.radiusControl
            color: Theme.hover
            visible: row.pointed && !row.filled
        }

        Loader {
            anchors.fill: parent
            active: !row.loaded
            sourceComponent: placeholder
        }

        Avatar {
            objectName: "rowAvatar"
            visible: row.avatarShown && row.loaded && !row.boxShown
            opacity: row.dragged ? Theme.draggedOpacity : 1
            x: Theme.space12
            y: Theme.messageRowPadding
            size: Theme.avatarSm
            textSize: Theme.textSm
            initials: row.initials
            textColor: row.lit ? Theme.text : row.filled ? Theme.textSoft : row.unread ? Theme.accent : Theme.muted
        }

        Loader {
            id: box

            active: row.boxShown
            x: Theme.space12 - (row.avatarShown ? 0 : Theme.space8)
            y: row.avatarShown ? Theme.messageRowPadding : Math.round((parent.height - height) / 2)
            sourceComponent: CheckBox {
                objectName: "rowBox"
                implicitWidth: Theme.avatarSm
                implicitHeight: Theme.avatarSm
                targetSize: Theme.avatarSm
                // The row is what the keys and screen readers know; the box is the pointer's.
                focusPolicy: Qt.NoFocus
                value: row.checked ? CheckMark.On : CheckMark.Off
                reversed: row.lit
                text: "Select"
                onToggleRequested: row.toggleRequested()
                Accessible.ignored: true
            }
        }

        Item {
            id: lines

            objectName: "rowLines"
            visible: row.loaded
            opacity: row.dragged ? Theme.draggedOpacity : 1
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.leftMargin: Theme.space12 + (row.leading ? Theme.avatarSm + Theme.space10 : 0)
            anchors.rightMargin: Theme.space12
            y: Theme.messageRowPadding

            // Line 1: the unread dot, the sender, the conversation's count, the time.
            Rectangle {
                id: dot

                objectName: "unreadDot"
                visible: row.unread
                width: Theme.unreadDot
                height: Theme.unreadDot
                radius: width / 2
                y: Math.round((Theme.textBaseLine - height) / 2)
                color: row.lit ? Theme.accentOn : Theme.accent
            }

            Text {
                id: sender

                objectName: "rowSender"
                anchors.left: parent.left
                anchors.leftMargin: row.unread ? dot.width + Theme.space6 : 0
                anchors.right: badge.visible ? badge.left : row.quickShown ? quick.left : timeLabel.left
                anchors.rightMargin: Theme.space6
                height: Theme.textBaseLine
                verticalAlignment: Text.AlignVCenter
                horizontalAlignment: Text.AlignLeft
                text: row.sender
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textBase
                font.weight: row.lineWeight
                color: row.ink
                elide: Text.ElideRight
            }

            Rectangle {
                id: badge

                objectName: "conversationCount"
                visible: row.conversation
                anchors.right: row.quickShown ? quick.left : timeLabel.left
                anchors.rightMargin: Theme.space6
                anchors.verticalCenter: sender.verticalCenter
                width: Math.max(height, countLabel.implicitWidth + 2 * (Theme.space6 + Theme.borderWidth))
                height: Theme.textXsLine + 2 * Theme.borderWidth
                radius: Math.min(Theme.radiusBadge, height / 2)
                color: Theme.none
                border.width: Theme.borderWidth
                border.color: row.lit ? Theme.accentOn : row.filled ? Theme.borderStrong : Theme.border

                Text {
                    id: countLabel

                    anchors.centerIn: parent
                    text: row.conversationCount
                    textFormat: Text.PlainText
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.textXs
                    color: row.secondary
                }
            }

            Text {
                id: timeLabel

                objectName: "rowTime"
                visible: !row.quickShown
                anchors.right: parent.right
                height: Theme.textBaseLine
                verticalAlignment: Text.AlignVCenter
                text: row.time
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                color: row.secondary
            }

            // Line 2: the subject and what marks the message.
            Text {
                id: draftLabel

                objectName: "rowDraft"
                visible: row.draft && !row.child
                y: subject.y
                height: subject.height
                verticalAlignment: Text.AlignVCenter
                text: "Draft"
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                font.weight: Theme.weightMedium
                color: row.filled ? row.ink : Theme.negative
            }

            Text {
                id: subject

                objectName: "rowSubject"
                visible: !row.child
                anchors.left: parent.left
                anchors.leftMargin: draftLabel.visible ? draftLabel.width + Theme.space6 : 0
                anchors.right: row.quickShown ? quick.left : hereWords.visible ? hereWords.left : marks.left
                anchors.rightMargin: row.quickShown || hereWords.visible || marks.width > 0 ? Theme.space6 : 0
                y: Theme.textBaseLine + (Theme.messageRowLines > 2 ? Theme.rowLineGap : 0)
                height: Theme.textMdLine
                verticalAlignment: Text.AlignVCenter
                horizontalAlignment: Text.AlignLeft
                text: row.subject
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textMd
                font.weight: row.lineWeight
                color: row.ink
                elide: Text.ElideRight
            }

            // Where a draft is until the server has it; the message inside a conversation has one line.
            Text {
                id: hereWords

                objectName: "rowHere"
                visible: text.length > 0 && !row.quickShown
                anchors.right: row.child ? parent.right : marks.left
                anchors.rightMargin: !row.child && marks.width > 0 ? Theme.space6 : 0
                width: Math.min(implicitWidth, parent.width / 2)
                y: subject.y
                height: subject.height
                verticalAlignment: Text.AlignVCenter
                text: row.hereText
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                color: row.secondary
                elide: Text.ElideRight
            }

            Row {
                id: marks

                objectName: "rowMarks"
                visible: !row.child && !row.quickShown
                anchors.right: parent.right
                y: subject.y + Math.round((subject.height - Theme.iconRow) / 2)
                spacing: Theme.space6

                Icon {
                    objectName: "importanceMark"
                    glyph: row.importance ? "importance" : ""
                    size: Theme.iconRow
                    color: row.lit ? Theme.accentOn : Theme.negative
                }
                Icon {
                    objectName: "invitationMark"
                    glyph: row.invitation ? "calendar" : ""
                    size: Theme.iconRow
                    color: row.secondary
                }
                Icon {
                    objectName: "attachmentMark"
                    glyph: row.attachments ? "attachment" : ""
                    size: Theme.iconRow
                    color: row.secondary
                }
                Icon {
                    objectName: "lockMark"
                    glyph: row.locked ? "lock" : ""
                    size: Theme.iconRow
                    color: row.secondary
                }
                Icon {
                    objectName: "flagMark"
                    glyph: row.flagged ? "flag" : ""
                    size: Theme.iconRow
                    color: row.lit ? Theme.accentOn : Theme.warning
                }
            }

            Loader {
                id: quick

                anchors.right: parent.right
                // Over the two lines the time and the marks are on.
                y: Math.round((subject.y + subject.height - height) / 2)
                active: row.pointed && row.quickActions !== null
                sourceComponent: ActionsRow {
                    objectName: "rowActions"
                    actions: row.quickActions()
                    onAccent: row.lit
                    onChosen: (command) => row.actionChosen(command)
                }
            }

            // Line 3, or line 2 inside a conversation: when it is due, its category, the preview.
            Text {
                id: dueLabel

                objectName: "rowDue"
                visible: row.previewShown && text.length > 0
                y: previewLabel.y
                height: previewLabel.height
                verticalAlignment: Text.AlignVCenter
                text: row.dueText
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                font.weight: Theme.weightMedium
                // On a selected row only the words say it, as with a draft.
                color: row.lit ? Theme.accentOn : row.overdue && !row.filled ? Theme.negative : Theme.textSoft
            }

            ActionsRowCategory {
                id: categoryMark

                objectName: "rowCategory"
                visible: row.previewShown && name.length > 0
                x: dueLabel.visible ? dueLabel.width + Theme.space8 : 0
                y: previewLabel.y + Math.round((previewLabel.height - height) / 2)
                name: row.category
                colour: row.categoryColour
                others: row.categoryOthers
                onAccent: row.lit
                filled: row.filled
            }

            Text {
                id: previewLabel

                objectName: "rowPreview"
                visible: row.previewShown
                anchors.left: parent.left
                anchors.leftMargin: categoryMark.visible ? categoryMark.x + categoryMark.width + Theme.space8
                                                     : categoryMark.x
                anchors.right: row.child && hereWords.visible ? hereWords.left : parent.right
                anchors.rightMargin: row.child && hereWords.visible ? Theme.space6 : 0
                y: row.child ? subject.y : subject.y + subject.height + Theme.rowLineGap
                height: Theme.textMdLine
                verticalAlignment: Text.AlignVCenter
                horizontalAlignment: Text.AlignLeft
                text: row.preview
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textMd
                color: row.sealed && !row.lit ? Theme.textSoft : row.secondary
                elide: Text.ElideRight
            }
        }

        FocusRing {
            shown: row.focusShown && !row.moreCurrent
            inside: true
            onAccent: row.lit
            targetRadius: Theme.radiusControl
        }

        HoverHandler {
            id: hover
        }

        // One handler for the whole row: a click on the count (24 px around it) opens or closes
        // the conversation, anywhere else it selects the message.
        TapHandler {
            acceptedButtons: Qt.LeftButton
            acceptedModifiers: Qt.NoModifier

            // Whether the count of a conversation is meant, with some room around it.
            function onBadge(point: point): bool {
                const at = badge.mapFromItem(rowBody, point)
                const reach = Math.max(0, (Theme.space24 - badge.height) / 2)
                return badge.visible && lines.visible && at.x >= -reach && at.x <= badge.width + reach
                    && at.y >= -reach && at.y <= badge.height + reach
            }

            onDoubleTapped: (eventPoint) => {
                if (!onBadge(eventPoint.position))
                    row.openRequested()
            }
            onTapped: (eventPoint) => {
                if (onBadge(eventPoint.position))
                    row.expandRequested()
                else
                    row.pressed(eventPoint.scenePosition)
            }
        }

        TapHandler {
            acceptedButtons: Qt.LeftButton
            acceptedModifiers: Qt.ControlModifier
            onTapped: row.toggleRequested()
        }

        TapHandler {
            acceptedButtons: Qt.LeftButton
            acceptedModifiers: Qt.ShiftModifier
            onTapped: row.extendRequested()
        }

        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: (eventPoint) => row.menuRequested(rowBody, eventPoint.position)
        }

        // Dragging is the mouse's: a finger scrolls the list.
        DragHandler {
            target: null
            enabled: row.loaded
            acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad | PointerDevice.Stylus
            onActiveChanged: active ? row.dragStarted(centroid.scenePosition) : row.dragEnded()
            onCentroidChanged: if (active) row.dragMoved(centroid.scenePosition)
        }
    }

    Component {
        id: placeholder

        Item {
            id: ghost

            objectName: "rowPlaceholder"
            readonly property real lead: Theme.space12 + (row.avatarShown ? Theme.avatarSm + Theme.space10 : 0)
            readonly property real space: width - lead - Theme.space12

            Rectangle {
                visible: row.avatarShown
                x: Theme.space12
                y: Theme.messageRowPadding
                width: Theme.avatarSm
                height: Theme.avatarSm
                radius: width / 2
                color: Theme.selectionInactive
            }

            Column {
                x: ghost.lead
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.space8

                PlaceholderBar {
                    height: Theme.placeholderBar
                    part: Theme.placeholderSender
                    space: ghost.space
                }
                PlaceholderBar {
                    part: Theme.placeholderSubject
                    space: ghost.space
                }
                PlaceholderBar {
                    visible: !row.child && row.previewShown
                    part: Theme.placeholderPreview
                    space: ghost.space
                }
            }
        }
    }

    Accessible.role: Accessible.ListItem
    Accessible.name: loaded ? spokenName : "Getting this message…"
    Accessible.description: !loaded ? place : preview.length > 0 ? place + ". " + preview : place
    Accessible.expandable: conversation
    Accessible.expanded: conversation && expanded
    Accessible.selectable: true
    Accessible.selected: filled
    Accessible.checkable: selecting
    Accessible.checked: selecting && checked
    Accessible.focusable: true
    Accessible.focused: here
    Accessible.onPressAction: pressed(mapToItem(null, 0, 0))
    Accessible.onToggleAction: {
        if (selecting)
            toggleRequested()
        else if (conversation)
            expandRequested()
    }
}
