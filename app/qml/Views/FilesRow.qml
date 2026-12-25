pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A row of "Now and before" (DESIGN §3.43): its sign, which file to which account, how it stands, a thin bar while it runs, and its buttons at the
// far edge, or under the words where they would be left too little room. What needs a decision stands in a box.
Item {
    id: row

    required property int index
    required property string key
    required property string name
    required property string note
    required property string sign
    required property bool boxed
    required property real progress
    required property var buttons
    property bool last: false

    signal acted(string id)
    // The button with the keyboard is gone, and there is none in its place.
    signal focusLost()

    // The button with the keyboard, -1 for none.
    property int held: -1

    readonly property int inset: boxed ? Theme.space12 : 0
    readonly property real room: width - 2 * inset - glyph.width - Theme.space10
    readonly property bool stacked: boxed || actions.lineWidth > 0
        && room - actions.lineWidth - Theme.space20 < Math.min(Theme.scaled(Theme.settingWordsLeast), words.widest)

    onButtonsChanged: Qt.callLater(row.keepFocus)
    function keepFocus() {
        if (held < 0 || held < buttons.length)
            return
        held = -1
        if (buttons.length > 0)
            // A quick second press was meant for the button that went.
            (shown.itemAt(0) as Button)?.takeKeys(Qt.TabFocusReason)
        else
            focusLost()
    }

    implicitHeight: frame.y + frame.height + (boxed ? Theme.space10 : last ? Theme.borderWidth : 0)

    Rectangle {
        visible: !row.boxed
        width: parent.width
        height: Theme.borderWidth
        color: Theme.border
    }
    Rectangle {
        visible: row.last && !row.boxed
        anchors.bottom: parent.bottom
        width: parent.width
        height: Theme.borderWidth
        color: Theme.border
    }

    Rectangle {
        id: frame

        objectName: "filesFrame" + row.index
        y: row.boxed ? Theme.space10 : Theme.borderWidth
        width: parent.width
        height: (row.stacked && actions.lineWidth > 0 ? words.height + Theme.space8 + actions.height
                                                      : Math.max(words.height, actions.height)) + 2 * Theme.space10
        radius: Theme.radiusCard
        color: row.boxed ? Theme.window : Theme.none
        border.width: row.boxed ? Theme.borderWidth : 0
        border.color: Theme.border

        Icon {
            id: glyph

            objectName: "filesRowSign" + row.index
            x: row.inset
            y: row.boxed ? words.y + Math.round((Theme.textBaseLine - height) / 2) : Math.round((parent.height - height) / 2)
            glyph: row.sign
            color: row.sign === "warning" ? Theme.warning : Theme.muted
        }

        Column {
            id: words

            readonly property real widest: Math.max(title.implicitWidth, noteText.implicitWidth)

            x: glyph.x + glyph.width + Theme.space10
            y: row.stacked ? Theme.space10 : Math.round((parent.height - height) / 2)
            width: row.stacked || actions.lineWidth === 0 ? row.room : row.room - actions.lineWidth - Theme.space20
            spacing: Theme.space2

            AnyScriptLabel {
                id: title

                objectName: "filesRowName" + row.index
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                weight: row.boxed ? Theme.weightSemiBold : Theme.weightRegular
                wrapMode: Text.Wrap
                text: row.name
                Accessible.ignored: true
            }
            AnyScriptLabel {
                id: noteText

                objectName: "filesRowNote" + row.index
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: row.boxed ? Label.Note : Label.Sm
                tone: row.boxed ? Label.Soft : Label.Muted
                wrapMode: Text.Wrap
                text: row.note
            }
            Item {
                visible: bar.visible
                width: parent.width
                implicitHeight: Theme.space4 + bar.height

                ProgressBar {
                    id: bar

                    objectName: "filesProgress" + row.index
                    y: Theme.space4
                    visible: row.progress >= 0
                    width: parent.width
                    value: row.progress
                    name: row.name
                }
            }
        }

        Flow {
            id: actions

            // On one line where there is room for all of them.
            readonly property real lineWidth: {
                let all = 0
                for (let at = 0; at < Math.min(shown.count, row.buttons.length); ++at)
                    all += (shown.itemAt(at)?.implicitWidth ?? 0) + (at > 0 ? spacing : 0)
                return Math.ceil(all)
            }

            x: row.stacked ? words.x : parent.width - row.inset - width
            y: row.stacked ? words.y + words.height + Theme.space8 : Math.round((parent.height - height) / 2)
            width: Math.min(lineWidth, row.room)
            spacing: Theme.space8

            Repeater {
                id: shown

                // No state has more than three. They are all there from the start: a button that takes the place of another ("Go on" for
                // "Pause") keeps the keyboard.
                model: Math.max(3, row.buttons.length)

                delegate: Button {
                    required property int index
                    readonly property var modelData: row.buttons[index] ?? ({ id: "", text: "", link: false, enabled: false })

                    objectName: "filesAct-" + modelData.id
                    visible: index < row.buttons.length
                    size: Button.Small
                    variant: modelData.link ? Button.Link : Button.Secondary
                    text: modelData.text
                    enabled: modelData.enabled
                    Accessible.name: modelData.text + ", " + row.name
                    onClicked: row.acted(modelData.id)
                    onActiveFocusChanged: {
                        if (activeFocus)
                            row.held = index
                        else if (index < row.buttons.length && row.held === index)
                            row.held = -1
                    }
                }
            }
        }
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: name
}
