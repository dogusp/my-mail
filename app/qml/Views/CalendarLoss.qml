pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Something that goes by a change (DESIGN §3.29, "This one and all later ones"): an icon, what it is, and a row for each day or
// person. Three of them show, "Show all 14" the rest. A screen reader hears the line as one. After a series was cut the days lead to
// their meetings, a line can have a button of its own, and what is said before it and all after it stands over it (`above`).
Item {
    id: line

    // `{ icon, warning, title, words, code, days: [{ day, words, muted }], people: [{ initials, name, answer, words }], more, spoken,
    // opens, act, above }`
    required property var loss
    property bool open: false

    // A press on a day, where that leads to its meeting (`opens`).
    signal opened(int day)
    // Its button (`act`).
    signal acted()

    readonly property var days: loss.days ?? []
    readonly property var people: loss.people ?? []

    function part(all: var): var {
        return open || (loss.more ?? "").length === 0 ? all : all.slice(0, 3)
    }

    // The rows stay when what they say changes, and the keyboard with them.
    readonly property var shownDays: part(days)
    readonly property var shownPeople: part(people)

    // "Show all 14" goes when it was pressed: the first of the rest has the keyboard then, where a day leads anywhere.
    function showAll(reason: int) {
        const next = shownDays.length
        const goesOn = more.activeFocus && (loss.opens ?? false)
        open = true
        if (goesOn)
            (dayRows.itemAt(next) as Day)?.link.forceActiveFocus(reason)
    }

    readonly property real begins: heading.visible ? heading.y + heading.height + Theme.space10 : 0

    implicitHeight: begins + column.height + 2 * Theme.space10

    Label {
        id: heading

        objectName: "lossAbove"
        visible: text.length > 0
        y: Theme.space10
        width: parent.width
        textStyle: Label.Base
        tone: Label.Soft
        text: line.loss.above ?? ""
        wrapMode: Text.Wrap
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }
    Rectangle {
        y: line.begins
        width: parent.width
        height: Theme.borderWidth
        color: Theme.border
    }
    Icon {
        id: picture

        y: line.begins + Theme.space10 + Math.round((Theme.textBaseLine - height) / 2)
        glyph: line.loss.icon
        color: line.loss.warning ? Theme.warning : Theme.muted
    }

    Column {
        id: column

        x: picture.width + Theme.space10
        y: line.begins + Theme.space10
        width: parent.width - x
        spacing: Theme.space2

        AnyScriptLabel {
            objectName: "lossTitle"
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            weight: Theme.weightMedium
            text: line.loss.title
            wrapMode: Text.Wrap
            Accessible.role: Accessible.StaticText
            Accessible.name: line.loss.spoken ?? [text, line.loss.words ?? ""].concat(line.days.map(one => [one.day, one.words].filter(part => part.length > 0).join(": ")),
                             line.people.map(one => one.name + ", " + one.answer)).filter(one => one.length > 0).join(". ")
        }
        AnyScriptLabel {
            visible: text.length > 0
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Md
            tone: Label.Soft
            text: line.loss.words ?? ""
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
        Label {
            visible: text.length > 0
            width: parent.width
            textStyle: Label.Mono
            tone: Label.Muted
            text: line.loss.code ?? ""
            wrapMode: Text.Wrap
        }

        Repeater {
            id: dayRows

            model: line.shownDays.length
            delegate: Day {}
        }

        Repeater {
            model: line.shownPeople.length
            delegate: Person {}
        }

        LinkButton {
            id: more

            objectName: "lossMore"
            visible: text.length > 0 && !line.open
            small: true
            text: line.loss.more ?? ""
            onClicked: line.showAll(focusReason)
        }
        Button {
            objectName: "lossAct"
            visible: text.length > 0
            size: Button.Compact
            text: line.loss.act ?? ""
            onClicked: line.acted()
        }
    }

    component Day: Item {
        id: day

        required property int index
        readonly property var modelData: line.shownDays[index] ?? ({ day: "", words: "", muted: false })
        readonly property alias link: dayLink

        objectName: "lossDay" + index
        width: column.width
        implicitHeight: Math.max(name.height, what.height)

        Label {
            id: name

            visible: !dayLink.visible
            width: Theme.scaled(Theme.questionDayWidth)
            textStyle: Label.Md
            tone: day.modelData.muted ? Label.Muted : Label.Normal
            text: day.modelData.day
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
        LinkButton {
            id: dayLink

            objectName: "lossDayLink" + day.index
            visible: line.loss.opens ?? false
            small: true
            text: day.modelData.day
            Accessible.description: day.modelData.words
            onClicked: line.opened(day.index)
        }
        AnyScriptLabel {
            id: what

            x: name.width + Theme.space8
            width: parent.width - x
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Md
            tone: Label.Muted
            text: day.modelData.words
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
    }

    component Person: Item {
        id: person

        required property int index
        readonly property var modelData: line.shownPeople[index] ?? ({ initials: "", name: "", answer: "" })

        objectName: "lossPerson" + index
        width: column.width
        implicitHeight: Math.max(face.height, words.height) + Theme.space4

        Avatar {
            id: face

            size: Theme.avatarQuestion
            textSize: Theme.textXs
            textColor: Theme.muted
            initials: person.modelData.initials
        }
        AnyScriptLabel {
            id: words

            x: face.width + Theme.space8
            width: parent.width - x
            anchors.verticalCenter: face.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Md
            tone: Label.Soft
            text: [person.modelData.name, person.modelData.answer, person.modelData.words ?? ""]
                  .filter(part => part.length > 0).join(" · ")
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
    }
}
