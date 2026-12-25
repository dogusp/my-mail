pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A rule in Settings → Rules (DESIGN §3.42): the grip, or a lock for one that can be changed only where it was
// made; its name over what it does; what is wrong with it; More and its switch, or "On" and nothing to press. It
// speaks as one sentence of the core's. Its buttons are Tab stops only while it is the current row.
Item {
    id: row

    required property int index
    required property string title
    required property string line
    required property string problem
    required property string spokenText
    required property bool isOn
    required property bool isLocked
    required property bool canSwitch
    required property bool canMove
    required property bool canMoveUp
    required property bool canMoveDown
    required property bool canEdit
    required property bool canRun
    required property bool canDelete

    signal menuRequested(var point)
    signal menuKeyed()
    signal editRequested()
    signal switchRequested(bool on)
    signal pressed()
    signal dragStarted()
    signal dragMoved(int index)
    signal dragFinished()
    property bool listFocused: false
    property bool focusShown: false

    readonly property bool current: ListView.isCurrentItem
    readonly property alias moreButton: moreButton
    readonly property alias taps: taps

    implicitHeight: Math.max(Theme.ruleRow, words.implicitHeight + 2 * Theme.space10) + Theme.borderWidth

    Rectangle {
        anchors.fill: parent
        color: drag.active ? Theme.press : hover.hovered ? Theme.hover : Theme.none
    }

    FocusRing {
        shown: row.current && row.focusShown
        inside: true
        targetRadius: 0
    }

    HoverHandler {
        id: hover
    }

    TapHandler {
        id: taps

        acceptedButtons: Qt.LeftButton
        onTapped: row.pressed()
        onDoubleTapped: row.editRequested()
    }

    TapHandler {
        acceptedButtons: Qt.RightButton
        onTapped: (eventPoint) => row.menuRequested(eventPoint.position)
    }

    DragHandler {
        id: drag

        enabled: row.canMove
        target: null
        xAxis.enabled: false
        onActiveChanged: {
            if (active)
                row.dragStarted()
            else
                row.dragFinished()
        }
        onTranslationChanged: {
            if (!active)
                return
            const view = row.ListView.view
            const y = row.y + row.height / 2 + translation.y
            const at = view.indexAt(row.width / 2, Math.max(0, Math.min(view.contentHeight - 1, y)))
            if (at >= 0)
                row.dragMoved(at)
        }
    }

    // The grip, or the lock; where there is no order, nothing stands there.
    Icon {
        id: lead

        objectName: row.isLocked ? "ruleLock" : "ruleGrip"
        visible: row.isLocked || row.canMove
        x: Theme.space8 + Math.round((Theme.icon - width) / 2)
        anchors.verticalCenter: parent.verticalCenter
        glyph: row.isLocked ? "lock" : "grip"
        glyphWidth: row.isLocked ? Theme.icon : Theme.gripWidth
        glyphHeight: row.isLocked ? Theme.icon : Theme.gripHeight
        color: row.isLocked ? Theme.muted : Theme.faint
        Accessible.ignored: true
    }

    Column {
        id: words

        x: lead.visible ? Theme.space8 + Theme.icon + Theme.space12 : Theme.space8
        width: side.x - x - Theme.space12
        anchors.verticalCenter: parent.verticalCenter

        AnyScriptLabel {
            objectName: "ruleTitle"
            width: parent.width
            textStyle: Label.Base
            weight: Theme.weightMedium
            text: row.title
            elide: Text.ElideRight
            Accessible.ignored: true
        }

        AnyScriptLabel {
            objectName: "ruleLine"
            visible: text.length > 0
            width: parent.width
            textStyle: Label.Sm
            tone: Label.Muted
            text: row.line
            // The sentence is the rule: it goes on under itself where there is no room beside.
            wrapMode: Text.Wrap
            maximumLineCount: 6
            elide: Text.ElideRight
            Accessible.ignored: true
        }

        Item {
            objectName: "ruleProblem"
            visible: row.problem.length > 0
            width: parent.width
            implicitHeight: problemText.height

            Icon {
                y: Math.round((Theme.scaled(Theme.space16) - height) / 2)
                glyph: "warning"
                size: Theme.iconInline
                color: Theme.warning
            }

            Label {
                id: problemText

                x: Theme.iconInline + Theme.space6
                width: parent.width - x
                textStyle: Label.Sm
                tone: Label.Warning
                wrapMode: Text.Wrap
                text: row.problem
                Accessible.ignored: true
            }
        }
    }

    Row {
        id: side

        anchors.right: parent.right
        anchors.rightMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter
        spacing: Theme.space8

        IconButton {
            id: moreButton

            objectName: "ruleMore"
            iconName: "more"
            text: "More"
            focusPolicy: row.current ? Qt.TabFocus : Qt.NoFocus
            onClicked: row.menuRequested(null)
            Keys.onSpacePressed: (event) => { row.menuKeyed(); event.accepted = true }
            Keys.onReturnPressed: (event) => { row.menuKeyed(); event.accepted = true }
            Keys.onEnterPressed: (event) => { row.menuKeyed(); event.accepted = true }
        }

        Label {
            objectName: "ruleOnText"
            visible: row.isLocked
            width: Theme.switchWidth
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignHCenter
            textStyle: Label.Sm
            tone: Label.Muted
            text: row.isOn ? "On" : "Off"
            Accessible.ignored: true
        }

        Switch {
            objectName: "ruleSwitch"
            visible: !row.isLocked
            anchors.verticalCenter: parent.verticalCenter
            enabled: row.canSwitch
            on: row.isOn
            text: row.title
            focusPolicy: row.current ? Qt.TabFocus : Qt.NoFocus
            onToggleRequested: (on) => row.switchRequested(on)
        }
    }

    Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: Theme.borderWidth
        color: Theme.border
    }

    Accessible.role: Accessible.ListItem
    Accessible.name: row.spokenText
    Accessible.selected: row.current
    Accessible.focusable: true
    Accessible.focused: row.current && row.listFocused
}
