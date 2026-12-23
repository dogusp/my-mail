pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Light, dark or the desktop's, each with a small picture of itself (DESIGN §3.9): 132 × 54, outlined, the
// current one with 2 px `accent`, and a round mark with its name under it. The pictures are the two
// themes' own colours, whichever is on. See ChoiceGroup for the keys.
ChoiceGroup {
    id: cards

    // Which theme each half of each picture is in: "dark light" for the desktop's own.
    required property list<string> halves

    spacing: Theme.space16

    component Bar: Rectangle {
        property real place

        x: place
        radius: height / 2
    }

    component Half: Item {
        id: half

        required property bool night
        required property bool first

        x: first ? 0 : parent.width / 2
        width: parent.width / 2
        height: parent.height
        clip: true

        // Rounded at the picture's outer edge only: its other corners are outside the half.
        Rectangle {
            x: half.first ? 0 : -radius
            width: parent.width + radius
            height: parent.height
            radius: Theme.radiusControl
            color: half.night ? Theme.previewDarkWindow : Theme.previewLightWindow
        }

        Bar {
            x: half.first ? Theme.space10 : half.width - width - Theme.space10
            y: Theme.space12
            width: half.first ? Theme.previewBarShort : Theme.previewBarLong
            height: Theme.previewBarTop
            color: half.first ? (half.night ? Theme.previewDarkAccent : Theme.previewLightAccent)
                              : half.night ? Theme.previewDarkText : Theme.previewLightText
        }
        Bar {
            x: half.first ? Theme.space10 : half.width - width - Theme.space10
            y: Theme.previewBarSecond
            width: half.first ? Theme.previewBarMiddle : Theme.previewBarLong
            height: Theme.previewBar
            color: half.night ? Theme.previewDarkLine : Theme.previewLightLine
        }
        Bar {
            x: half.first ? Theme.space10 : half.width - Theme.previewBarLong - Theme.space10
            y: Theme.previewBarThird
            width: half.first ? Theme.previewBarLast : Theme.previewBarMiddle
            height: Theme.previewBar
            color: half.night ? Theme.previewDarkLine : Theme.previewLightLine
        }
    }

    choice: Item {
        id: card

        required property int index
        required property string modelData
        readonly property bool current: index === cards.currentIndex
        readonly property list<string> sides: cards.halves[index].split(" ")

        implicitWidth: Math.max(Theme.themeCardWidth, words.implicitWidth)
        implicitHeight: picture.height + Theme.space8 + words.implicitHeight

        Item {
            id: picture

            objectName: "themePicture"
            width: Theme.themeCardWidth
            height: Theme.themeCardHeight

            Half {
                night: card.sides[0] === "dark"
                first: true
            }
            Half {
                night: card.sides[card.sides.length - 1] === "dark"
                first: false
            }

            Rectangle {
                objectName: "themeOutline"
                anchors.fill: parent
                anchors.margins: -border.width
                radius: Theme.radiusControl + border.width
                color: hover.hovered && !card.current ? Theme.hover : Theme.none
                border.width: card.current ? Theme.pictureOutline : Theme.borderWidth
                border.color: card.current ? Theme.accent : Theme.borderStrong
            }

            FocusRing {
                anchors.margins: -Theme.pictureOutline - Theme.focusRingWidth
                shown: card.current && cards.visualFocus
                targetRadius: Theme.radiusCard
            }
        }

        Row {
            id: words

            anchors.top: picture.bottom
            anchors.topMargin: Theme.space8
            spacing: Theme.space8

            RadioMark {
                anchors.verticalCenter: parent.verticalCenter
                current: card.current
            }

            Label {
                textStyle: Label.Md
                tone: card.current ? Label.Normal : Label.Soft
                text: card.modelData
                Accessible.ignored: true
            }
        }

        HoverHandler {
            id: hover
        }
        TapHandler {
            onTapped: cards.clicked(card.index)
        }

        Accessible.role: Accessible.RadioButton
        Accessible.name: modelData
        Accessible.checkable: true
        Accessible.checked: current
        Accessible.focusable: true
        Accessible.focused: current && cards.activeFocus
        Accessible.onPressAction: cards.choose(index)
    }

    Accessible.role: Accessible.Grouping
}
