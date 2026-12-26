pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// One row of the folder pane (DESIGN §3.1, §3.36): a favourite, an account's heading, one of its folders,
// the heading over its labels, a label, or the three placeholder bars of an account whose folders are not here yet. The core decides
// the order, what is open, which count shows and in which weight, and writes the sentence screen
// readers hear.
Item {
    id: row

    required property int index
    // "favourite", "account", "folder", "heading", "label" or "loading".
    required property string kind
    required property string name
    required property string provider
    required property int depth
    required property string count
    required property bool countUnread
    required property bool expandable
    required property bool expanded
    required property bool needsSignIn
    required property bool current
    required property string spokenName
    // Of a label's dot, as `CategoryDot` takes it.
    required property string colour
    // "Enter password" for an account with one.
    property string signInWord: "Sign in again"

    property bool windowActive: true
    // Whether the tree's keys are on this row, and whether that shows (the tree has the focus).
    property bool cursor: false
    property bool focusShown: false
    // Its name is being typed: what stands in the field first, and what is wrong with the last try.
    property bool naming: false
    readonly property ActionsRename rename: field.item as ActionsRename
    property string nameText
    property string nameProblem
    // Messages dragged over it would go here.
    property bool dropMarked: false

    signal pressed()
    signal toggled()
    signal menuRequested(var point)
    signal signInRequested()
    signal named(string name)
    signal namingCancelled()

    readonly property bool account: kind === "account"
    readonly property bool loading: kind === "loading"
    readonly property bool heading: kind === "heading"
    readonly property bool label: kind === "label"
    readonly property real gapAbove: account ? Theme.accountGap : 0
    // In a contrast theme a folder has the whole fill, as every selected row there (§3.45).
    readonly property bool lit: Theme.contrast && current && windowActive
    readonly property color inkColor: lit ? Theme.accentOn : account || current ? Theme.text : Theme.textSoft
    // Beside a folder's chevron there is just the room that puts its name in line with its siblings' names.
    readonly property real chevronGap: kind === "folder"
        ? Theme.folderIndent - Theme.folderChevronIndent - Theme.iconSm : Theme.space10
    // Where the chevron, or the name of a row without one, starts.
    readonly property real indent: kind === "folder"
        ? (expandable ? Theme.folderChevronIndent : Theme.folderIndent) + depth * Theme.folderIndentStep
        // Nested labels stay readable: the names keep at least half the row.
        : label ? Math.min(Theme.folderIndent + depth * Theme.folderIndentStep, width / 2)
        : Theme.space10
    readonly property alias body: rowBody

    implicitHeight: gapAbove + (loading ? bars.implicitHeight : heading ? headingText.implicitHeight : Theme.folderRowHeight)
                    + (rename ? Math.max(0, rename.implicitHeight - Theme.folderRowHeight) : 0)

    Item {
        id: rowBody

        objectName: "folderBody"
        anchors.left: parent.left
        anchors.right: parent.right
        y: row.gapAbove
        height: Theme.folderRowHeight
        visible: !row.loading && !row.heading

        SelectionFill {
            objectName: "folderSelection"
            anchors.fill: parent
            visible: row.current
            windowActive: row.windowActive
            content: row.lit
        }

        Rectangle {
            objectName: "folderOverlay"
            anchors.fill: parent
            radius: Theme.radiusControl
            color: press.pressed ? Theme.press : Theme.hover
            visible: hover.hovered && !row.current
        }

        ActionsDropMark {
            anchors.fill: parent
            visible: row.dropMarked
        }

        Icon {
            id: chevron

            objectName: "folderChevron"
            x: row.indent
            anchors.verticalCenter: parent.verticalCenter
            glyph: !row.expandable ? "" : row.expanded ? "chevron-down" : "chevron-right"
            size: Theme.iconSm
            color: row.inkColor
        }

        Icon {
            id: warning

            objectName: "folderWarning"
            x: chevron.x + (chevron.visible ? chevron.width + row.chevronGap : 0)
            anchors.verticalCenter: parent.verticalCenter
            glyph: row.needsSignIn ? "warning" : ""
            size: Theme.iconRow
            color: row.lit ? Theme.accentOn : Theme.warning
        }

        CategoryDot {
            id: dot

            objectName: "labelDot"
            x: row.indent
            anchors.verticalCenter: parent.verticalCenter
            visible: row.label
            colour: row.colour
            onAccent: row.lit
        }

        Text {
            id: nameText

            objectName: "folderName"
            visible: !row.naming
            // The row says it; a screen reader that reads what is in a row would say it twice, or
            // the old name while a new one is typed.
            Accessible.ignored: true
            anchors.left: parent.left
            anchors.leftMargin: row.indent
                                + (chevron.visible ? chevron.width + row.chevronGap : 0)
                                + (warning.visible ? warning.width + Theme.space10 : 0)
                                + (row.label ? dot.width + Theme.space10 : 0)
            anchors.right: trailing.left
            anchors.rightMargin: trailing.width > 0 ? Theme.space10 : 0
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            text: row.name
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textBase
            font.weight: row.account ? Theme.weightSemiBold : Theme.weightRegular
            color: row.inkColor
            elide: Text.ElideRight
        }

        Row {
            id: trailing

            anchors.right: parent.right
            anchors.rightMargin: Theme.space10
            anchors.verticalCenter: parent.verticalCenter

            Text {
                objectName: "folderCount"
                visible: text.length > 0
                text: row.count
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                font.weight: row.countUnread ? Theme.weightSemiBold : Theme.weightRegular
                color: row.lit ? Theme.accentOn
                     : row.countUnread ? (row.current ? Theme.text : Theme.accent)
                                       : (row.current ? Theme.textSoft : Theme.muted)
            }

            Text {
                objectName: "folderProvider"
                visible: text.length > 0
                // The count takes its place on a collapsed account, and so does "Sign in again".
                text: row.needsSignIn || row.count.length > 0 ? "" : row.provider
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textXs
                color: row.lit ? Theme.accentOn : Theme.muted
            }

            LinkButton {
                id: signInLink

                objectName: "folderSignIn"
                visible: row.needsSignIn
                small: true
                strong: true
                text: row.signInWord
                // A Tab stop only while the keys are on its row, so the tree stays one stop.
                focusPolicy: row.cursor ? Qt.TabFocus : Qt.NoFocus
                onClicked: row.signInRequested()
                // A hidden link still lends its words to the row: Orca puts a tree's row together
                // from everything in it.
                Accessible.ignored: !row.needsSignIn
            }
        }

        Loader {
            id: field

            width: parent.width
            active: row.naming
            sourceComponent: ActionsRename {
                initialText: row.nameText
                problem: row.nameProblem
                nameStart: nameText.x
                onAccepted: (name) => row.named(name)
                onCancelled: row.namingCancelled()
                Component.onCompleted: start()
            }
        }

        FocusRing {
            shown: row.focusShown && !row.naming
            inside: true
            targetRadius: Theme.radiusControl
        }

        HoverHandler {
            id: hover
        }

        // One handler: a press on the chevron (24 px around it) opens or closes the row,
        // anywhere else it opens the folder, or opens and closes an account.
        TapHandler {
            id: press

            acceptedButtons: Qt.LeftButton
            onTapped: (eventPoint) => {
                const middle = chevron.x + chevron.width / 2
                const onChevron = row.expandable
                                  && Math.abs(eventPoint.position.x - middle) <= Theme.space24 / 2
                if (row.account || onChevron)
                    row.toggled()
                else
                    row.pressed()
            }
        }

        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: (eventPoint) => row.menuRequested(eventPoint.position)
        }
    }

    Label {
        id: headingText

        objectName: "folderHeading"
        visible: row.heading
        width: parent.width
        leftPadding: Theme.space10
        rightPadding: Theme.space10
        topPadding: Theme.space4
        bottomPadding: Theme.space4
        textStyle: Label.Sm
        weight: Theme.weightMedium
        tone: Label.Muted
        text: row.heading ? row.name : ""
        elide: Text.ElideRight
        // The row says it.
        Accessible.ignored: true
    }

    Column {
        id: bars

        objectName: "folderPlaceholders"
        visible: row.loading
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.folderIndent
        spacing: Theme.space2

        Repeater {
            model: row.loading ? [Theme.placeholderFolderFirst, Theme.placeholderFolderSecond,
                                  Theme.placeholderFolderThird] : []

            Item {
                id: bar

                required property real modelData

                width: bars.width
                height: Theme.folderRowHeight

                PlaceholderBar {
                    anchors.verticalCenter: parent.verticalCenter
                    height: Theme.placeholderBar
                    part: bar.modelData
                    space: bar.width
                }
            }
        }
    }

    Accessible.role: heading ? Accessible.Heading : Accessible.TreeItem
    Accessible.name: spokenName
    Accessible.selectable: kind === "favourite" || kind === "folder" || label
    Accessible.selected: current
    Accessible.expandable: expandable
    Accessible.expanded: expandable && expanded
    Accessible.focusable: !loading && !heading
    Accessible.focused: cursor && focusShown
    Accessible.onPressAction: {
        if (row.account)
            row.toggled()
        else if (!row.loading && !row.heading)
            row.pressed()
    }
    Accessible.onToggleAction: if (expandable) toggled()
}
