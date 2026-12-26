import QtQuick
import MyMail

// A message that waits to go out (DESIGN §3.8): whom it is for, its subject, and what it waits for or
// what is wrong. The rows that need the user come first, each group under its heading.
Item {
    id: row

    required property int index
    required property string section
    required property string person
    required property string initials
    required property string subject
    required property string time
    required property string kind
    required property string stateText
    required property string spokenName

    property bool selected: false
    property bool windowActive: true
    property bool focusShown: false
    // The heading of the group it starts; empty for none.
    property string heading

    // Everything on `accentFill` is `accentOn` (DESIGN §2.1, "Two selections").
    readonly property bool lit: selected && windowActive
    readonly property color ink: lit ? Theme.accentOn : Theme.text
    readonly property color secondary: lit ? Theme.accentOn : selected ? Theme.textSoft : Theme.muted
    readonly property bool failed: kind === "failed" || kind === "sign-in"

    signal pressed()
    signal clicked(point at)
    signal editRequested()

    implicitHeight: body.y + body.height

    Label {
        id: headingLabel

        objectName: "outboxHeading"
        visible: row.heading.length > 0
        x: Theme.space18
        y: row.index > 0 ? Theme.groupHeaderGap : 0
        width: parent.width - 2 * x
        height: visible ? Theme.groupHeaderHeight : 0
        textStyle: Label.Sm
        weight: Theme.weightMedium
        tone: Label.Muted
        text: row.heading
        elide: Text.ElideRight
        Accessible.role: Accessible.Heading
    }

    Item {
        id: body

        x: Theme.space6
        y: headingLabel.visible ? headingLabel.y + headingLabel.height : 0
        width: parent.width - 2 * x
        height: Math.max(Theme.scaled(Theme.outboxRowHeight), lines.height + 2 * Theme.space10)

        SelectionFill {
            objectName: "outboxSelection"
            anchors.fill: parent
            visible: row.selected
            content: true
            windowActive: row.windowActive
        }

        Rectangle {
            anchors.fill: parent
            radius: Theme.radiusControl
            color: Theme.hover
            visible: hover.hovered && !row.selected
        }

        Avatar {
            x: Theme.space12
            y: Theme.space10
            size: Theme.avatarSm
            textSize: Theme.textSm
            initials: row.initials
            textColor: row.lit ? Theme.text : row.selected ? Theme.textSoft : Theme.muted
        }

        Column {
            id: lines

            x: Theme.space12 + Theme.avatarSm + Theme.space10
            y: Theme.space10
            width: parent.width - x - Theme.space12

            Item {
                width: parent.width
                height: person.height

                AnyScriptLabel {
                    id: person

                    objectName: "outboxPerson"
                    width: parent.width - time.width - Theme.space6
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Base
                    color: row.ink
                    text: "To: " + row.person
                    elide: Text.ElideRight
                }

                Label {
                    id: time

                    anchors.right: parent.right
                    height: parent.height
                    textStyle: Label.Sm
                    color: row.secondary
                    text: row.time
                }
            }

            AnyScriptLabel {
                objectName: "outboxSubject"
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Md
                color: row.ink
                text: row.subject
                elide: Text.ElideRight
            }

            Row {
                width: parent.width
                spacing: Theme.space6

                Icon {
                    objectName: "outboxIcon"
                    anchors.verticalCenter: parent.verticalCenter
                    glyph: row.kind === "unsure" ? "warning" : row.failed ? "error"
                         : row.kind === "offline" ? "offline" : "clock"
                    size: Theme.iconRow
                    color: stateLabel.color
                }

                Label {
                    id: stateLabel

                    objectName: "outboxState"
                    width: parent.width - Theme.iconRow - parent.spacing
                    textStyle: Label.Sm
                    // On the selection's fill the tones do not reach 4.5:1; the icon still tells.
                    color: row.selected ? row.secondary : row.failed ? Theme.negative
                         : row.kind === "unsure" ? Theme.warning : Theme.muted
                    text: row.stateText
                    elide: Text.ElideRight
                }
            }
        }

        FocusRing {
            shown: row.focusShown
            inside: true
            onAccent: row.lit
            targetRadius: Theme.radiusControl
        }

        HoverHandler {
            id: hover
        }

        MouseArea {
            anchors.fill: parent
            onPressed: row.pressed()
            onClicked: (mouse) => row.clicked(mapToItem(null, mouse.x, mouse.y))
            onDoubleClicked: row.editRequested()
        }
    }

    Accessible.role: Accessible.ListItem
    Accessible.name: spokenName
    Accessible.selectable: true
    Accessible.selected: selected
    Accessible.focusable: true
    Accessible.focused: focusShown
    Accessible.onPressAction: {
        pressed()
        clicked(mapToItem(null, 0, 0))
    }
}
