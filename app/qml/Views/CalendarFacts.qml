pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What there is to know of an event, a line each with its icon (DESIGN §3.28): when, how often, where, who. The core says which
// lines there are and in which order; `tone` is `warning`, `positive`, `muted` or empty.
Column {
    id: list

    // `[{ icon, text, tone }]`
    required property var facts

    spacing: Theme.space6

    Repeater {
        model: list.facts

        Item {
            id: fact

            required property int index
            required property var modelData
            readonly property string tone: modelData.tone ?? ""

            objectName: "fact" + index
            width: list.width
            implicitHeight: words.height

            Icon {
                id: picture

                y: Math.round((Theme.textBaseLine - height) / 2)
                glyph: fact.modelData.icon
                color: fact.tone === "warning" ? Theme.warning : fact.tone === "positive" ? Theme.positive : Theme.muted
            }
            AnyScriptLabel {
                id: words

                objectName: "factWords"
                x: picture.width + Theme.space10
                width: parent.width - x
                horizontalAlignment: Text.AlignLeft
                wrapMode: Text.Wrap
                textStyle: Label.Base
                tone: fact.tone === "positive" ? Label.Positive : fact.tone === "muted" ? Label.Muted : Label.Soft
                text: fact.modelData.text
            }
        }
    }
}
