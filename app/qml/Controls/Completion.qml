pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The people suggested under a field while one types (DESIGN §3.2, §3.27). The focus stays in the field, whose keys move the mark
// (`mark`) and take a line (`taken`); `people` is the core's `Suggestions`, or another list with their roles.
T.Popup {
    id: completion

    // Whose keys choose here.
    required property Item input
    required property var people
    readonly property int lineCount: found.count
    property int marked: 0
    // Someone went to a line. The one that asks the company's directory is never taken without that: what is typed goes nowhere by itself,
    // and Enter after a whole address makes a chip of it.
    property bool chosen: false
    readonly property Suggested current: found.count > marked ? found.itemAt(marked) as Suggested : null
    readonly property bool takes: visible && current !== null && !current.restful && (current.kind !== "ask-directory" || chosen)
    readonly property bool waits: visible && chosen && current?.kind === "searching"

    signal taken(int row)

    function kindOf(row: int): string {
        return (found.itemAt(row) as Suggested)?.kind ?? ""
    }
    // Something else was typed.
    function restart() {
        marked = 0
        chosen = false
    }
    function goTo(row: int) {
        marked = row
        chosen = true
    }
    // The list got shorter under the mark; one that only changes a line has it back by now.
    function keepInside() {
        if (lineCount > 0 && marked >= lineCount)
            restart()
    }

    function mark(row: int) {
        const wanted = Math.max(0, Math.min(lineCount - 1, row))
        const line = found.itemAt(wanted) as Suggested
        // "Searching…" and "Nobody…" are only read.
        if (!line || line.restful)
            return
        goTo(wanted)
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

            onCountChanged: Qt.callLater(completion.keepInside)

            delegate: Suggested {}
        }
    }

    // One of those it could be, or what the company's directory has to say.
    component Suggested: Item {
        id: person

        required property int index
        required property string name
        required property string nameMarks
        required property string address
        required property string addressMarks
        required property string initials
        // `kind` and `trailing` are only there with contacts.
        required property var model
        readonly property string kind: model.kind ?? "person"
        readonly property string trailing: model.trailing ?? ""
        // No person and no group, but a line about the directory.
        readonly property bool line: ["ask-directory", "searching", "nobody"].includes(kind)
        readonly property bool restful: kind === "searching" || kind === "nobody"
        readonly property bool marked: index === completion.marked && completion.takes
        readonly property real lineGap: line && index > 0 ? Theme.borderWidth + 2 * Theme.menuSeparatorMargin : 0

        objectName: "suggestion" + index
        width: completion.availableWidth
        height: line ? lineGap + Math.max(Theme.controlLg, words.height + Theme.space8)
                     : Math.max(Theme.controlXl, words.height + Theme.space8)

        Rectangle {
            objectName: "suggestionLine"
            visible: person.lineGap > 0
            y: Theme.menuSeparatorMargin
            width: parent.width
            height: Theme.borderWidth
            color: Theme.border
        }

        Item {
            id: inside

            y: person.lineGap
            width: parent.width
            height: parent.height - y

            Rectangle {
                anchors.fill: parent
                radius: Theme.radiusControl
                color: person.marked ? Theme.selection : pointer.hovered && !person.restful ? Theme.hover : Theme.none
                border.width: Theme.contrast && person.marked ? Theme.contrastFrame : 0
                border.color: Theme.accent
            }

            Avatar {
                id: avatar

                visible: !person.line
                x: Theme.space8
                anchors.verticalCenter: parent.verticalCenter
                size: Theme.avatarMd
                textSize: Theme.textSm
                initials: person.kind === "group" ? "" : person.initials

                Icon {
                    objectName: "suggestionGroup"
                    anchors.centerIn: parent
                    glyph: person.kind === "group" ? "people" : ""
                    size: Theme.iconRow
                    color: Theme.textSoft
                }
            }
            Icon {
                id: sign

                objectName: "suggestionSign"
                x: Theme.space8 + Math.round((Theme.avatarMd - width) / 2)
                anchors.verticalCenter: parent.verticalCenter
                glyph: person.line ? "search" : ""
                color: person.marked ? Theme.textSoft : Theme.muted
            }

            Column {
                id: words

                x: person.line ? sign.x + Theme.icon + Theme.space10 : avatar.x + avatar.width + Theme.space10
                width: Math.max(0, far.x - Theme.space8 - x)
                anchors.verticalCenter: parent.verticalCenter

                MatchText {
                    width: parent.width
                    text: person.name
                    marks: person.nameMarks
                    color: person.restful ? Theme.muted : Theme.text
                }
                MatchText {
                    width: parent.width
                    visible: !person.line
                    text: person.address
                    marks: person.addressMarks
                    pixelSize: Theme.textSm
                    color: person.marked ? Theme.textSoft : Theme.muted
                }
            }

            Row {
                id: far

                anchors.right: parent.right
                anchors.rightMargin: Theme.space8
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.space8

                Label {
                    objectName: "suggestionTrailing"
                    visible: text.length > 0
                    anchors.verticalCenter: parent.verticalCenter
                    textStyle: Label.Sm
                    tone: person.marked ? Label.Soft : Label.Muted
                    text: person.trailing
                }
                Kbd {
                    anchors.verticalCenter: parent.verticalCenter
                    width: visible ? implicitWidth : 0
                    keys: person.marked ? "Enter" : ""
                    soft: true
                }
            }

            HoverHandler {
                id: pointer
            }

            // On press: a click must not take the focus out of the field first.
            TapHandler {
                gesturePolicy: TapHandler.ReleaseWithinBounds
                onTapped: completion.taken(person.index)
            }
        }

        Accessible.role: restful ? Accessible.StaticText : Accessible.ListItem
        Accessible.name: [name, address, trailing].filter(part => part.length > 0).join(", ")
        Accessible.selectable: !restful
        Accessible.selected: marked
        Accessible.onPressAction: completion.taken(index)
    }
}
