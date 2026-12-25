pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The kinds of accounts under the address (DESIGN §3.3): outlined buttons `kindHeight` high, three in a row,
// two where there is less room, 8 px apart; words, no logos.
Grid {
    id: grid

    required property var kinds
    property bool narrow: false

    signal chosen(string kind)

    columns: narrow || width < Theme.scaled(Theme.settingWordsLeast) * 2 ? 2 : 3
    spacing: Theme.space8

    Repeater {
        model: grid.kinds

        delegate: Button {
            id: kind

            required property var modelData

            objectName: "kind-" + modelData.kind
            width: Math.floor((grid.width - (grid.columns - 1) * grid.spacing) / grid.columns)
            implicitHeight: Math.max(Theme.kindHeight, words.implicitHeight + 2 * Theme.space6)
            text: modelData.name
            Accessible.description: modelData.line
            onClicked: grid.chosen(modelData.kind)

            contentItem: Item {
                Column {
                    id: words

                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width

                    Label {
                        width: parent.width
                        textStyle: Label.Base
                        weight: Theme.weightMedium
                        elide: Text.ElideRight
                        text: kind.modelData.name
                        Accessible.ignored: true
                    }
                    Label {
                        width: parent.width
                        visible: text.length > 0
                        textStyle: Label.Sm
                        tone: Label.Muted
                        elide: Text.ElideRight
                        text: kind.modelData.line
                        Accessible.ignored: true
                    }
                }
            }
        }
    }
}
