pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The people suggested under a field while one types (DESIGN §3.2, §3.27). The focus stays in the field, whose keys move the mark
// (`mark`) and take a line (`take`); `people` is the core's `Suggestions`.
T.Popup {
    id: completion

    // Whose keys choose here.
    required property Item input
    required property var people
    // Below the people: another way to look for what was typed, one more line for the keys.
    property string moreText
    readonly property int lineCount: found.count + (moreText.length > 0 ? 1 : 0)
    property int marked: 0

    signal taken(int row)
    signal moreRequested()

    function take(row: int) {
        if (row < found.count)
            taken(row)
        else
            moreRequested()
    }

    function mark(row: int) {
        marked = Math.max(0, Math.min(lineCount - 1, row))
        const line = marked < found.count ? found.itemAt(marked) : moreLine
        if (line)
            input.Accessible.announce(line.Accessible.name)
    }

    objectName: "completion"

    readonly property PopupName spokenName: PopupName {
        popup: completion
        name: "Suggestions"
    }

    parent: input
    y: input.height + Theme.space6
    margins: Theme.space6
    padding: Theme.menuPadding
    width: Theme.suggestionsWidth
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    focus: false
    closePolicy: T.Popup.NoAutoClose
    visible: input.activeFocus && lineCount > 0

    background: FloatingSurface {}

    contentItem: Column {
        spacing: Theme.menuGap

        Repeater {
            id: found

            model: completion.people

            delegate: Item {
                id: person

                required property int index
                required property string name
                required property string nameMarks
                required property string address
                required property string addressMarks
                required property string initials
                readonly property bool marked: index === completion.marked

                objectName: "suggestion" + index
                width: completion.availableWidth
                height: Math.max(Theme.controlXl, words.height + Theme.space8)

                Rectangle {
                    anchors.fill: parent
                    radius: Theme.radiusControl
                    color: person.marked ? Theme.selection : pointer.hovered ? Theme.hover : Theme.none
                    border.width: Theme.contrast && person.marked ? Theme.contrastFrame : 0
                    border.color: Theme.accent
                }

                Avatar {
                    id: avatar

                    x: Theme.space8
                    anchors.verticalCenter: parent.verticalCenter
                    size: Theme.avatarMd
                    textSize: Theme.textSm
                    initials: person.initials
                }

                Column {
                    id: words

                    anchors.left: avatar.right
                    anchors.leftMargin: Theme.space10
                    anchors.right: enterHint.left
                    anchors.rightMargin: Theme.space8
                    anchors.verticalCenter: parent.verticalCenter

                    MatchText {
                        width: parent.width
                        text: person.name
                        marks: person.nameMarks
                    }
                    MatchText {
                        width: parent.width
                        text: person.address
                        marks: person.addressMarks
                        pixelSize: Theme.textSm
                        color: person.marked ? Theme.textSoft : Theme.muted
                    }
                }

                Kbd {
                    id: enterHint

                    anchors.right: parent.right
                    anchors.rightMargin: Theme.space8
                    anchors.verticalCenter: parent.verticalCenter
                    width: visible ? implicitWidth : 0
                    keys: person.marked ? "Enter" : ""
                    soft: true
                }

                HoverHandler {
                    id: pointer
                }

                // On press: a click must not take the focus out of the field first.
                TapHandler {
                    gesturePolicy: TapHandler.ReleaseWithinBounds
                    onTapped: completion.take(person.index)
                }

                Accessible.role: Accessible.ListItem
                Accessible.name: name + ", " + address
                Accessible.selectable: true
                Accessible.selected: marked
                Accessible.onPressAction: completion.take(index)
            }
        }
        Rectangle {
            visible: moreLine.visible && found.count > 0
            width: completion.availableWidth
            height: Theme.borderWidth
            color: Theme.border
        }
        Item {
            id: moreLine

            readonly property bool marked: completion.marked === found.count

            objectName: "suggestionMore"
            visible: completion.moreText.length > 0
            width: completion.availableWidth
            height: Theme.menuRowHeight

            Rectangle {
                anchors.fill: parent
                radius: Theme.radiusControl
                color: moreLine.marked ? Theme.selection : morePointer.hovered ? Theme.hover : Theme.none
                border.width: Theme.contrast && moreLine.marked ? Theme.contrastFrame : 0
                border.color: Theme.accent
            }
            Icon {
                id: moreIcon

                x: Theme.space10
                anchors.verticalCenter: parent.verticalCenter
                glyph: "search"
            }
            AnyScriptLabel {
                anchors.left: moreIcon.right
                anchors.leftMargin: Theme.space10
                anchors.right: parent.right
                anchors.rightMargin: Theme.space10
                anchors.verticalCenter: parent.verticalCenter
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                text: completion.moreText
                elide: Text.ElideRight
                maximumLineCount: 1
                Accessible.ignored: true
            }
            HoverHandler {
                id: morePointer
            }
            TapHandler {
                gesturePolicy: TapHandler.ReleaseWithinBounds
                onTapped: completion.moreRequested()
            }

            Accessible.role: Accessible.ListItem
            Accessible.name: completion.moreText
            Accessible.selectable: true
            Accessible.selected: marked
            Accessible.onPressAction: completion.moreRequested()
        }
    }
}
