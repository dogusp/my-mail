pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// One row of the results (DESIGN §3.16), with the heading that stands over it, if one does: a person
// with "Mail from Mara", or a message as in the list with the folder it is in after its time. The
// found words are 600 (`…Marks`, positions in the text); a row the core has not read yet is a
// placeholder of the same height.
Item {
    id: row

    required property int index
    required property string kind
    required property bool loaded
    required property string heading
    required property string sender
    required property string senderMarks
    required property string initials
    required property string address
    required property string addressMarks
    required property string action
    required property string when
    required property string subject
    required property string subjectMarks
    required property string preview
    required property string previewMarks
    required property bool unread
    required property bool selected
    required property bool draft
    // As in the list: "On this computer".
    required property string hereText
    required property int conversationCount
    required property bool importance
    required property bool invitation
    required property bool attachments
    required property bool flagged
    // Something of it is signed or encrypted; and what it is about is not known before it is opened (DESIGN §3.39).
    required property bool locked
    required property bool sealed
    required property string spokenName

    property bool previews: true
    property bool windowActive: true
    property bool focusShown: false
    property bool listFocused: false

    signal pressed(point at)
    signal actionRequested()
    // A right-click, at a point of `body`.
    signal menuRequested(var at)

    readonly property alias body: rowBody

    readonly property bool person: kind === "person"
    readonly property bool previewShown: previews && Theme.messageRowLines > 2
    readonly property bool avatarShown: person || Theme.messageRowAvatar > 0
    // Everything on `accentFill` is `accentOn` (DESIGN §2.1, "Two selections").
    readonly property bool lit: selected && windowActive
    readonly property color ink: lit ? Theme.accentOn : Theme.text
    readonly property color secondary: lit ? Theme.accentOn : selected ? Theme.textSoft : Theme.muted
    readonly property real headingHeight: heading.length > 0
        ? Theme.groupHeaderHeight + (index > 0 ? Theme.groupHeaderGap : 0) : 0

    implicitHeight: headingHeight + rowBody.height

    Text {
        objectName: "resultHeading"
        visible: row.heading.length > 0
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space18
        anchors.rightMargin: Theme.space18
        y: row.headingHeight - Theme.groupHeaderHeight
        height: Theme.groupHeaderHeight
        verticalAlignment: Text.AlignVCenter
        text: row.heading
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

        objectName: "resultBody"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space6
        anchors.rightMargin: Theme.space6
        y: row.headingHeight
        height: row.person ? Theme.personRowHeight
              : Theme.messageRowLines > 2 && !row.previews ? Theme.messageRowShortHeight : Theme.messageRowHeight

        SelectionFill {
            objectName: "resultSelection"
            anchors.fill: parent
            visible: row.selected
            content: true
            windowActive: row.windowActive
        }
        Rectangle {
            objectName: "resultOverlay"
            anchors.fill: parent
            radius: Theme.radiusControl
            color: Theme.hover
            visible: hover.hovered && !row.selected && row.loaded
        }

        HoverHandler {
            id: hover
        }
        TapHandler {
            onTapped: (eventPoint) => row.pressed(eventPoint.scenePosition)
        }
        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: (eventPoint) => row.menuRequested(eventPoint.position)
        }

        Avatar {
            objectName: "resultAvatar"
            visible: row.avatarShown
            x: Theme.space12
            y: row.person ? Math.round((parent.height - height) / 2) : Theme.messageRowPadding
            size: Theme.avatarSm
            textSize: Theme.textSm
            initials: row.initials
            textColor: row.lit ? Theme.text : row.selected ? Theme.textSoft : row.unread ? Theme.accent : Theme.muted
        }

        Item {
            id: lines

            visible: row.loaded
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.leftMargin: Theme.space12 + (row.avatarShown ? Theme.avatarSm + Theme.space10 : 0)
            anchors.rightMargin: Theme.space12
            y: row.person ? Math.round((rowBody.height - Theme.textBaseLine - Theme.textSmLine) / 2)
                          : Theme.messageRowPadding

            Rectangle {
                id: dot

                objectName: "resultDot"
                visible: row.unread
                width: Theme.unreadDot
                height: Theme.unreadDot
                radius: width / 2
                y: Math.round((Theme.textBaseLine - height) / 2)
                color: row.lit ? Theme.accentOn : Theme.accent
            }

            Found {
                id: sender

                objectName: "resultSender"
                anchors.left: parent.left
                anchors.leftMargin: row.unread ? dot.width + Theme.space6 : 0
                anchors.right: actionButton.visible ? actionButton.left : badge.visible ? badge.left : whenLabel.left
                anchors.rightMargin: Theme.space6
                height: Theme.textBaseLine
                text: row.sender
                marks: row.senderMarks
                pixelSize: Theme.textBase
                color: row.ink
            }

            Rectangle {
                id: badge

                objectName: "resultCount"
                visible: row.conversationCount > 1
                anchors.right: whenLabel.left
                anchors.rightMargin: Theme.space6
                anchors.verticalCenter: sender.verticalCenter
                width: Math.max(height, countLabel.implicitWidth + 2 * (Theme.space6 + Theme.borderWidth))
                height: Theme.textXsLine + 2 * Theme.borderWidth
                radius: Math.min(Theme.radiusBadge, height / 2)
                color: Theme.none
                border.width: Theme.borderWidth
                border.color: row.lit ? Theme.accentOn : row.selected ? Theme.borderStrong : Theme.border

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

            // The time and the folder. A long folder name leaves the sender half of the line.
            Text {
                id: whenLabel

                objectName: "resultWhen"
                anchors.right: parent.right
                width: Math.min(Math.ceil(implicitWidth), parent.width / 2)
                height: Theme.textBaseLine
                verticalAlignment: Text.AlignVCenter
                horizontalAlignment: Text.AlignLeft
                text: row.when
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                color: row.secondary
                elide: Text.ElideRight
            }

            // --- A person ---
            Found {
                objectName: "resultAddress"
                visible: row.person
                anchors.left: parent.left
                anchors.right: actionButton.left
                anchors.rightMargin: Theme.space6
                y: Theme.textBaseLine
                height: Theme.textSmLine
                text: row.person ? row.address : ""
                marks: row.addressMarks
                pixelSize: Theme.textSm
                color: row.secondary
            }

            TextButton {
                id: actionButton

                objectName: "resultAction"
                visible: row.person && text.length > 0
                anchors.right: parent.right
                y: Math.round((Theme.textBaseLine + Theme.textSmLine - height) / 2)
                width: Math.min(implicitWidth, parent.width / 2)
                clip: true
                small: true
                implicitHeight: Theme.control
                // The list is the Tab stop; Enter on the row does the same.
                focusPolicy: Qt.NoFocus
                tone: row.lit ? TextButton.AccentOn : row.selected ? TextButton.Soft : TextButton.Accent
                text: row.action
                onClicked: row.actionRequested()
            }

            // --- A message ---
            Text {
                id: draftLabel

                objectName: "resultDraft"
                visible: row.draft
                y: subject.y
                height: subject.height
                verticalAlignment: Text.AlignVCenter
                text: "Draft"
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                font.weight: Theme.weightMedium
                color: row.selected ? row.ink : Theme.negative
            }

            Found {
                id: subject

                objectName: "resultSubject"
                visible: !row.person
                anchors.left: parent.left
                anchors.leftMargin: draftLabel.visible ? draftLabel.width + Theme.space6 : 0
                anchors.right: hereWords.visible ? hereWords.left : symbols.left
                anchors.rightMargin: hereWords.visible || symbols.width > 0 ? Theme.space6 : 0
                y: Theme.textBaseLine + (Theme.messageRowLines > 2 ? Theme.rowLineGap : 0)
                height: Theme.textMdLine
                text: row.subject
                marks: row.subjectMarks
                pixelSize: Theme.textMd
                color: row.ink
            }

            Text {
                id: hereWords

                objectName: "resultHere"
                visible: text.length > 0
                anchors.right: symbols.left
                anchors.rightMargin: symbols.width > 0 ? Theme.space6 : 0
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
                id: symbols

                objectName: "resultMarks"
                visible: !row.person
                anchors.right: parent.right
                y: subject.y + Math.round((subject.height - Theme.iconRow) / 2)
                spacing: Theme.space6

                Icon {
                    glyph: row.importance ? "importance" : ""
                    size: Theme.iconRow
                    color: row.lit ? Theme.accentOn : Theme.negative
                }
                Icon {
                    glyph: row.invitation ? "calendar" : ""
                    size: Theme.iconRow
                    color: row.secondary
                }
                Icon {
                    objectName: "resultFiles"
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
                    glyph: row.flagged ? "flag" : ""
                    size: Theme.iconRow
                    color: row.lit ? Theme.accentOn : Theme.warning
                }
            }

            Found {
                objectName: "resultPreview"
                visible: !row.person && row.previewShown
                anchors.left: parent.left
                anchors.right: parent.right
                y: subject.y + subject.height + Theme.rowLineGap
                height: Theme.textMdLine
                text: row.previewShown ? row.preview : ""
                marks: row.previewMarks
                pixelSize: Theme.textMd
                color: row.sealed && !row.lit ? Theme.textSoft : row.secondary
                // Only the sender and the subject are heavier in mail that was not read.
                heavy: false
            }
        }

        Loader {
            anchors.fill: parent
            active: !row.loaded
            sourceComponent: Column {
                objectName: "resultPlaceholder"
                readonly property real lead: Theme.space12 + (row.avatarShown ? Theme.avatarSm + Theme.space10 : 0)

                leftPadding: lead
                topPadding: Theme.messageRowPadding + Theme.space4
                spacing: Theme.space8

                PlaceholderBar {
                    height: Theme.placeholderBar
                    part: Theme.placeholderSender
                    space: rowBody.width - parent.lead - Theme.space12
                }
                PlaceholderBar {
                    part: Theme.placeholderSubject
                    space: rowBody.width - parent.lead - Theme.space12
                }
            }
        }

        FocusRing {
            shown: row.focusShown
            inside: true
            onAccent: row.lit
        }
    }

    // A line with the found words in 600, and on a chosen row with a line under them. In mail that was
    // not read the whole line is 600 already.
    component Found: Item {
        id: found

        property string text
        property string marks
        property int pixelSize
        property color color
        property bool heavy: row.unread

        readonly property bool marked: (!heavy || row.lit) && marks.length > 0

        Text {
            objectName: "plainLine"
            visible: !found.marked
            anchors.fill: parent
            verticalAlignment: Text.AlignVCenter
            horizontalAlignment: Text.AlignLeft
            text: found.marked ? "" : found.text
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: found.pixelSize
            font.weight: found.heavy ? Theme.weightSemiBold : Theme.weightRegular
            color: found.color
            elide: Text.ElideRight
        }
        MatchText {
            objectName: "markedLine"
            visible: found.marked
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            text: found.marked ? found.text : ""
            marks: found.marked ? found.marks : ""
            pixelSize: found.pixelSize
            color: found.color
            heavy: found.heavy
            underlined: row.lit
        }
    }

    Accessible.role: Accessible.ListItem
    Accessible.name: loaded ? spokenName : "Getting this message…"
    Accessible.description: !loaded ? "" : person ? action : preview
    Accessible.selectable: true
    Accessible.selected: selected
    Accessible.focusable: true
    Accessible.focused: focusShown || (listFocused && selected)
    Accessible.onPressAction: person ? actionRequested() : pressed(mapToItem(null, 0, 0))
}
