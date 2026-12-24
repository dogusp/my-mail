pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A name with the letters that were typed in 600 (DESIGN §3.13): "Q4 **rep**orts". `marks` names
// the found parts as the core gives them, `start+length` pairs in order ("3+3 9+2"). It is drawn as
// plain runs beside each other, never as markup, and ends in "…" when there is no room.
//
// Cutting a word breaks scripts whose letters join or change with their neighbours (Arabic,
// Devanagari, Thai…): such a name is drawn whole, without the weight.
Item {
    id: control

    property string text
    property string marks
    property color color: Theme.text
    property int pixelSize: Theme.textBase
    // On a chosen message a 1 px line in the words' colour stands under the found parts.
    property bool underlined: false
    // The rest of a line that is 600 anyway: only the line tells the found parts then.
    property bool heavy: false

    // Latin, Greek, Cyrillic, punctuation, and the East Asian scripts: letters that stand alone.
    readonly property bool separable: /^[\u0000-\u0589\u1E00-\u20CF\u2100-\u27BF\u2E80-\uA4CF\uAC00-\uD7AF\uF900-\uFAFF\uFF00-\uFFEF]*$/.test(text)
    readonly property var runs: {
        const found = []
        let at = 0
        if (separable && marks.length > 0) {
            for (const pair of marks.split(" ")) {
                const [start, length] = pair.split("+").map(Number)
                if (!(start >= at && length > 0 && start + length <= text.length))
                    continue
                if (start > at)
                    found.push({ words: text.slice(at, start), strong: false })
                found.push({ words: text.slice(start, start + length), strong: true })
                at = start + length
            }
        }
        if (at < text.length)
            found.push({ words: text.slice(at), strong: false })
        return found
    }

    // Counts the runs' items as they come and go, so that the sum below is taken again.
    property int revision: 0

    implicitWidth: {
        let sum = 0
        for (let index = 0; revision >= 0 && index < items.count; ++index)
            sum += items.itemAt(index)?.implicitWidth ?? 0
        return Math.ceil(sum)
    }
    implicitHeight: metrics.height

    FontMetrics {
        id: metrics

        font.family: Theme.fontFamily
        font.pixelSize: control.pixelSize
    }

    // Each run gets what the ones before it have left; the one that does not fit is elided and
    // nothing after it shows.
    Repeater {
        id: items

        model: control.runs
        onItemAdded: ++control.revision
        onItemRemoved: ++control.revision

        Text {
            id: run

            required property int index
            required property var modelData
            readonly property Item before: index > 0 ? items.itemAt(index - 1) : null
            // The run before was cut short: this one has no place.
            readonly property bool cut: before !== null && before.width < before.implicitWidth

            objectName: modelData.strong ? "matchedRun" : "plainRun"
            x: before ? before.x + before.implicitWidth : 0
            width: Math.max(0, Math.min(implicitWidth, control.width - x))
            visible: !cut && width > 0
            text: modelData.words
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: control.pixelSize
            font.weight: modelData.strong || control.heavy ? Theme.weightSemiBold : Theme.weightRegular
            color: control.color
            elide: Text.ElideRight
            horizontalAlignment: Text.AlignLeft
            maximumLineCount: 1

            Rectangle {
                objectName: "matchLine"
                visible: control.underlined && run.modelData.strong
                y: Math.min(run.height - height, Math.round(run.baselineOffset) + Theme.space2)
                width: Math.min(run.width, run.contentWidth)
                height: Theme.borderWidth
                color: control.color
            }
        }
    }

    Accessible.ignored: true
}
