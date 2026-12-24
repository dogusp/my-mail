import QtQuick
import MyMail

// One setting (DESIGN §3.9): its name (14/500) with a line that says what it does (13 `muted`), and its
// control at the far edge, between 1 px lines. The control goes under the words when they would be
// left too little room (a narrow window, large text).
//
// `settingId` is how the palette finds it: SettingsPage.reveal() brings it on screen, puts the
// keyboard on its control and shows the ring round the row for a moment.
Item {
    id: row

    property string settingId
    property string name
    // More about which one it is, after the name in the lighter ink ("Work · alex@example.com").
    property string nameNote
    property string note
    // Something the user should know, over the note, with the `warning` triangle.
    property string warning
    // The last of its group closes it with a line.
    property bool last: false
    property bool marked: false
    // The 1 px line over it; none inside a box.
    property bool ruled: true
    property int noteStyle: Label.Note
    default property alias control: controlSlot.data

    readonly property Item controlItem: controlSlot.children.length > 0 ? controlSlot.children[0] : null
    // Never wider than the row: a control that wraps does so then.
    onControlItemChanged: if (controlItem) controlItem.width = Qt.binding(() => controlSlot.width)
    readonly property real leastWords: Theme.scaled(Theme.settingWordsLeast)
    readonly property bool stacked: controlSlot.width > 0
        && width - controlSlot.width - Theme.space20 < Math.min(leastWords, words.widest)

    implicitWidth: Theme.settingWordsLeast
    implicitHeight: (stacked ? words.height + Theme.space8 + controlSlot.height
                             : Math.max(words.height, controlSlot.height, Theme.control))
                    + 2 * Theme.space10 + Theme.borderWidth + (last ? Theme.borderWidth : 0)

    component Sign: Item {
        id: sign

        required property string glyph
        required property color inkColor
        required property int tone
        required property string text

        visible: text.length > 0
        implicitHeight: signText.implicitHeight

        Icon {
            y: Math.round((Theme.noteLine - height) / 2)
            glyph: sign.glyph
            size: Theme.iconInline
            color: sign.inkColor
        }

        Label {
            id: signText

            x: Theme.iconInline + Theme.space6
            width: parent.width - x
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Note
            tone: sign.tone
            wrapMode: Text.Wrap
            text: sign.text
        }
    }

    Rectangle {
        visible: row.ruled
        width: parent.width
        height: Theme.borderWidth
        color: Theme.border
    }

    Rectangle {
        visible: row.last
        anchors.bottom: parent.bottom
        width: parent.width
        height: Theme.borderWidth
        color: Theme.border
    }

    // What the row has inside its lines.
    Item {
        id: inside

        y: Theme.borderWidth + Theme.space10
        width: parent.width
        height: parent.height - y - Theme.space10 - (row.last ? Theme.borderWidth : 0)

        Column {
            id: words

            readonly property real widest: Math.max(title.implicitWidth, noteText.implicitWidth)

            y: row.stacked ? 0 : Math.round((parent.height - height) / 2)
            width: row.stacked || controlSlot.width === 0 ? parent.width
                                                          : parent.width - controlSlot.width - Theme.space20

            Item {
                width: parent.width
                implicitHeight: title.implicitHeight

                Label {
                    id: title

                    objectName: "settingName"
                    width: Math.min(implicitWidth, parent.width)
                    textStyle: Label.Base
                    weight: Theme.weightMedium
                    wrapMode: row.nameNote.length > 0 ? Text.NoWrap : Text.Wrap
                    elide: row.nameNote.length > 0 ? Text.ElideRight : Text.ElideNone
                    text: row.name
                    Accessible.ignored: true
                }

                Label {
                    objectName: "settingNameNote"
                    visible: text.length > 0
                    anchors.left: title.right
                    anchors.leftMargin: Theme.space4
                    anchors.right: parent.right
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Base
                    tone: Label.Muted
                    elide: Text.ElideMiddle
                    text: row.nameNote.length > 0 ? "· " + row.nameNote : ""
                    Accessible.ignored: true
                }
            }

            Sign {
                objectName: "settingWarning"
                width: parent.width
                glyph: "warning"
                inkColor: Theme.warning
                tone: Label.Warning
                text: row.warning
            }

            Label {
                id: noteText

                objectName: "settingNote"
                visible: text.length > 0
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: row.noteStyle
                tone: Label.Muted
                wrapMode: Text.Wrap
                text: row.note
            }
        }

        Item {
            id: controlSlot

            x: row.stacked ? 0 : parent.width - width
            y: row.stacked ? words.height + Theme.space8 : Math.round((parent.height - height) / 2)
            width: Math.min(row.width, row.controlItem?.implicitWidth ?? 0)
            height: row.controlItem?.height ?? 0
        }
    }

    FocusRing {
        objectName: "settingMark"
        anchors.leftMargin: -Theme.space10
        anchors.rightMargin: -Theme.space10
        shown: row.marked
        targetRadius: Theme.radiusControl
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: name
}
