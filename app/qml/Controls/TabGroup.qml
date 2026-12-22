pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Text tabs (DESIGN §3.6, Focused and Other): 30 tall, 13/500 `muted`; the current one is `text`
// 600 with a 2 px `accent` underline, over a 1 px `border` line as wide as the group. Moving to a
// tab shows it at once. See ChoiceGroup for the keys.
ChoiceGroup {
    id: tabs

    // A dot behind a tab that has something on, and what it means for screen readers.
    property list<bool> dots: []
    property string dotMeaning

    spacing: Theme.space18
    leftPadding: Theme.space18
    rightPadding: Theme.space18
    bottomPadding: Theme.borderWidth

    background: Item {
        Rectangle {
            objectName: "tabLine"
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            height: Theme.borderWidth
            color: Theme.border
        }
    }

    choice: Item {
        id: tab

        required property int index
        required property string modelData
        readonly property bool current: index === tabs.currentIndex
        readonly property bool dotted: tabs.dots[index] ?? false
        readonly property int dotRoom: dotted ? Theme.statusDot + Theme.space6 : 0

        // Room for the 600 weight in both states, so choosing a tab never moves the others.
        implicitWidth: strong.implicitWidth + 2 * Theme.space2 + dotRoom
        implicitHeight: Theme.tabHeight

        Text {
            id: strong

            visible: false
            text: tab.modelData
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textMd
            font.weight: Theme.weightSemiBold
        }

        Rectangle {
            objectName: "tabOverlay"
            anchors.fill: parent
            radius: Theme.radiusSmall
            color: tabs.enabled && press.pressed ? Theme.press
                 : tabs.enabled && hover.hovered && !tab.current ? Theme.hover
                 : Theme.none
        }

        Text {
            objectName: "tabLabel"
            anchors.centerIn: parent
            anchors.horizontalCenterOffset: -tab.dotRoom / 2
            text: tab.modelData
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textMd
            font.weight: tab.current ? Theme.weightSemiBold : Theme.weightMedium
            color: !tabs.enabled ? Theme.faint : tab.current ? Theme.text : Theme.muted
        }

        Rectangle {
            objectName: "tabDot"
            visible: tab.dotted
            anchors.right: parent.right
            anchors.rightMargin: Theme.space2
            anchors.verticalCenter: parent.verticalCenter
            width: Theme.statusDot
            height: Theme.statusDot
            radius: width / 2
            color: Theme.positive
        }

        Rectangle {
            objectName: "tabUnderline"
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            height: Theme.tabUnderline
            color: tabs.enabled ? Theme.accent : Theme.faint
            visible: tab.current
        }

        FocusRing {
            shown: tab.current && tabs.visualFocus
            inside: true
            targetRadius: Theme.radiusSmall
        }

        HoverHandler {
            id: hover
        }

        TapHandler {
            id: press

            onTapped: tabs.clicked(tab.index)
        }

        Accessible.role: Accessible.PageTab
        Accessible.name: dotted && tabs.dotMeaning.length > 0 ? modelData + ", " + tabs.dotMeaning : modelData
        Accessible.selectable: true
        Accessible.selected: current
        Accessible.focusable: true
        Accessible.focused: current && tabs.activeFocus
        Accessible.onPressAction: tabs.choose(index)
    }

    Accessible.role: Accessible.PageTabList
}
