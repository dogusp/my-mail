pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A row of the contacts (DESIGN §3.37): the letter over the names that begin with it, a person or a group with their second line and
// their star, or what has to be said at the end. A row the core has not read yet is a bar of the same height.
Item {
    id: row

    required property int index
    required property string piece
    required property bool isHere
    required property string letter
    required property string initials
    required property string name
    required property string secondLine
    required property bool favourite
    required property string starNote
    // `offline` (it waits), `question` (it asks something), `error` (it wasn't saved), or nothing.
    required property string sign
    required property bool marked
    required property string nameMarks
    required property string secondMarks
    required property string spokenName
    required property string noticeText
    required property string noticeIcon

    property bool current: false
    property bool selecting: false
    property bool windowActive: true
    property bool focusShown: false
    property bool listFocused: false

    signal pressed(int modifiers)
    signal toggleRequested()
    signal menuRequested(var at)

    readonly property alias body: rowBody
    readonly property bool someone: piece === "person" || piece === "group"
    readonly property bool chosen: someone && (selecting ? marked : current)
    // Everything on `accentFill` is `accentOn` (DESIGN §2.1, "Two selections").
    readonly property bool lit: chosen && windowActive
    readonly property color ink: lit ? Theme.accentOn : Theme.text
    readonly property color secondary: lit ? Theme.accentOn : chosen ? Theme.textSoft : Theme.muted

    implicitHeight: piece === "letter" ? Theme.groupHeaderHeight
                  : piece === "notice" ? notice.height + 2 * Theme.space12 : Theme.contactRow

    Label {
        objectName: "contactLetter"
        visible: row.piece === "letter"
        x: Theme.space18
        width: parent.width - 2 * x
        height: Theme.groupHeaderHeight
        verticalAlignment: Text.AlignVCenter
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Sm
        weight: Theme.weightMedium
        tone: Label.Muted
        text: row.letter
        // The row says it.
        Accessible.ignored: true
    }

    CalendarNotice {
        id: notice

        objectName: "contactNotice"
        x: Theme.space18
        y: Theme.space12
        width: parent.width - 2 * x
        onPane: true
        notice: row.piece === "notice" ? ({ icon: row.noticeIcon, text: row.noticeText }) : ({})
    }

    Item {
        id: rowBody

        objectName: "contactBody"
        visible: row.someone
        x: Theme.space6
        width: parent.width - 2 * x
        height: Theme.contactRow

        SelectionFill {
            objectName: "contactSelection"
            anchors.fill: parent
            visible: row.chosen
            content: true
            windowActive: row.windowActive
        }
        Rectangle {
            objectName: "contactOverlay"
            anchors.fill: parent
            radius: Theme.radiusControl
            color: press.pressed ? Theme.press : Theme.hover
            visible: hover.hovered && !row.chosen && row.isHere
        }

        ContactFace {
            id: face

            objectName: "contactFace"
            visible: row.isHere && !row.selecting
            x: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            size: Theme.avatarSm
            textSize: Theme.textSm
            group: row.piece === "group"
            initials: group ? "" : row.initials
            textColor: row.lit ? Theme.text : Theme.textSoft
        }
        CheckMark {
            objectName: "contactBox"
            visible: row.isHere && row.selecting
            x: face.x + Math.round((face.width - width) / 2)
            anchors.verticalCenter: parent.verticalCenter
            value: row.marked ? CheckMark.On : CheckMark.Off
            reversed: row.lit
        }

        Column {
            visible: row.isHere
            anchors.left: face.right
            anchors.leftMargin: Theme.space10
            anchors.right: signs.left
            anchors.rightMargin: signs.width > 0 ? Theme.space10 : 0
            anchors.verticalCenter: parent.verticalCenter

            MatchText {
                objectName: "contactName"
                width: parent.width
                height: Theme.textBaseLine
                text: row.name
                marks: row.nameMarks
                underlined: row.lit
                color: row.ink
            }
            MatchText {
                objectName: "contactSecond"
                width: parent.width
                height: Theme.textSmLine
                text: row.secondLine
                marks: row.secondMarks
                underlined: row.lit
                pixelSize: Theme.textSm
                color: row.secondary
            }
        }

        Row {
            id: signs

            anchors.right: parent.right
            anchors.rightMargin: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.space8

            Icon {
                objectName: "contactSign"
                glyph: ({ "offline": "offline", "question": "info", "error": "error" })[row.isHere ? row.sign : ""] ?? ""
                size: Theme.iconRow
                color: row.lit ? Theme.accentOn : row.sign === "error" ? Theme.negative : row.chosen ? Theme.textSoft : Theme.muted
            }
            Icon {
                objectName: "contactStar"
                glyph: row.isHere && row.favourite ? "star-on" : ""
                size: Theme.iconRow
                color: row.lit ? Theme.accentOn : Theme.warning

                HoverHandler {
                    id: starHover
                }
                ToolTip {
                    objectName: "starToolTip"
                    visible: (starHover.hovered || row.focusShown) && text.length > 0 && row.isHere && row.favourite
                    text: row.starNote
                }
            }
        }

        // Not read yet.
        Loader {
            objectName: "contactPlaceholder"
            anchors.fill: parent
            active: row.someone && !row.isHere
            sourceComponent: Item {
                Rectangle {
                    id: round

                    x: Theme.space12
                    anchors.verticalCenter: parent.verticalCenter
                    width: Theme.avatarSm
                    height: Theme.avatarSm
                    radius: width / 2
                    color: Theme.selectionInactive
                }
                PlaceholderBar {
                    x: round.x + round.width + Theme.space10
                    anchors.verticalCenter: parent.verticalCenter
                    height: Theme.placeholderBar
                    part: Theme.placeholderSender
                    space: parent.width - x - Theme.space12
                }
            }
        }

        FocusRing {
            shown: row.focusShown
            inside: true
            onAccent: row.lit
        }

        HoverHandler {
            id: hover
        }
        TapHandler {
            id: press

            onTapped: (eventPoint) => row.pressed(point.modifiers)
        }
        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: (eventPoint) => row.menuRequested(eventPoint.position)
        }
    }

    Accessible.role: piece === "letter" ? Accessible.Heading : piece === "notice" ? Accessible.StaticText : Accessible.ListItem
    Accessible.name: piece === "letter" ? letter : piece === "notice" ? noticeText : spokenName
    Accessible.selectable: someone
    Accessible.selected: chosen
    Accessible.checkable: someone && selecting
    Accessible.checked: marked
    Accessible.focusable: someone
    Accessible.focused: focusShown || (listFocused && current)
    Accessible.onPressAction: if (someone) pressed(Qt.NoModifier)
    Accessible.onToggleAction: if (someone) toggleRequested()
}
