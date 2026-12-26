pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What has to be said about a whole account or a series, under the view bar (DESIGN §3.28 to §3.30): "Sign in again to keep the
// calendars of Work up to date. …", with its buttons at the right, or under the words where these would be a narrow column. The
// core writes each (`{ id, icon, text, actions }`) and takes it away; there is no height without one.
Column {
    id: bars

    // `CalendarView`.
    required property var calendar

    signal menuRequested(Item button, bool byKeyboard)

    // The bars that stand there and were said: each is made anew when one of them comes or goes, and is heard once.
    property var heard: ({})
    readonly property var standing: calendar.bars
    onStandingChanged: heard = Object.assign({}, ...standing.filter(one => heard[one.id] === one.text).map(one => ({ [one.id]: one.text })))
    function say(bar: var) {
        if (heard[bar.id] === bar.text)
            return
        heard = Object.assign({}, heard, { [bar.id]: bar.text })
        Accessible.announce(bar.text)
    }

    visible: calendar.bars.length > 0

    Repeater {
        // By their number: the list is a new one with each change, and a button with the keyboard would go with its bar.
        model: bars.calendar.bars.length

        Rectangle {
            id: bar

            required property int index
            readonly property var modelData: bars.calendar.bars[index] ?? ({ id: "", icon: "", text: "", actions: [] })
            readonly property real wordsLeft: icon.x + icon.width + Theme.space10
            readonly property real wordsBeside: width - wordsLeft - Theme.space12 - buttons.implicitWidth - Theme.space12
            readonly property bool stacked: wordsBeside < Math.min(words.implicitWidth, 2 * Theme.noticeWordsLeast)

            objectName: "calendarBar-" + modelData.id
            width: bars.width
            height: stacked ? words.height + buttons.height + Theme.space8 + 2 * Theme.space10
                            : Math.max(Theme.controlXl, words.height + 2 * Theme.space10)
            color: Theme.pane

            Component.onCompleted: bars.say(modelData)
            onModelDataChanged: if (modelData.text.length > 0) bars.say(modelData)

            Icon {
                id: icon

                x: Theme.space16
                y: words.y + Math.round((Theme.textMdLine - height) / 2)
                glyph: bar.modelData.icon
                color: bar.modelData.icon === "warning" ? Theme.warning : Theme.muted
            }
            AnyScriptLabel {
                id: words

                objectName: "calendarBarWords"
                x: bar.wordsLeft
                y: bar.stacked ? Theme.space10 : Math.round((bar.height - height) / 2)
                width: bar.stacked ? bar.width - x - Theme.space12 : bar.wordsBeside
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Md
                tone: Label.Soft
                text: bar.modelData.text
                wrapMode: Text.Wrap
                Accessible.ignored: true
            }
            CalendarActions {
                id: buttons

                x: bar.stacked ? bar.wordsLeft : bar.width - width - Theme.space12
                y: bar.stacked ? words.y + words.height + Theme.space8 : Math.round((bar.height - height) / 2)
                size: Button.Compact
                actions: bar.modelData.actions
                // "Show which" has a menu, which the core fills.
                onChosen: (id, button, byKeyboard) => {
                    const opens = bar.modelData.actions.some(one => one.id === id && one.opens === true)
                    bars.calendar.barActed(bar.modelData.id, id)
                    if (opens)
                        bars.menuRequested(button, byKeyboard)
                }
            }
            Rectangle {
                anchors.bottom: parent.bottom
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }

            Accessible.role: Accessible.StaticText
            Accessible.name: modelData.text
        }
    }
}
