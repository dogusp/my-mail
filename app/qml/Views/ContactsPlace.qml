pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A row of the contacts' left pane (DESIGN §3.37): everybody, the favourites, those one wrote to, an account with its chevron, and under it
// its contacts, its groups and the company's directory.
Item {
    id: row

    required property int index
    required property string kind
    required property string name
    required property string provider
    required property string count
    required property string icon
    // What the list shows now.
    required property bool current
    required property bool expandable
    required property bool expanded
    // `offline` (it waits), `question`, `error`, or nothing.
    required property string sign
    required property bool isLoading
    required property bool readOnly
    required property bool needsSignIn
    required property string spokenName

    property bool cursor: false
    property bool focusShown: false
    property bool windowActive: true
    property string signInWord: "Sign in again"
    // The name of a group is being typed.
    property bool naming: false
    property string nameText
    property string nameProblem
    readonly property ActionsRename rename: field.item as ActionsRename

    signal pressed()
    signal menuRequested(var point)
    signal signInRequested()
    signal named(string name)
    signal namingCancelled()

    readonly property bool account: kind === "account"
    readonly property bool inside: ["contacts", "group", "directory"].includes(kind)
    readonly property real gapAbove: account && index > 0 ? Theme.accountGap : 0
    readonly property alias body: rowBody

    implicitHeight: gapAbove + Theme.folderRowHeight + (rename ? Math.max(0, rename.implicitHeight - Theme.folderRowHeight) : 0)

    Item {
        id: rowBody

        objectName: "placeBody"
        y: row.gapAbove
        width: parent.width
        height: Theme.folderRowHeight

        SelectionFill {
            objectName: "placeSelection"
            anchors.fill: parent
            visible: row.current
            windowActive: row.windowActive
        }
        Rectangle {
            objectName: "placeOverlay"
            anchors.fill: parent
            radius: Theme.radiusControl
            visible: hover.hovered && !row.current
            color: press.pressed ? Theme.press : Theme.hover
        }

        Icon {
            id: chevron

            objectName: "placeChevron"
            x: Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            glyph: !row.expandable ? "" : row.expanded ? "chevron-down" : "chevron-right"
            size: Theme.iconSm
            color: Theme.text
        }
        Icon {
            id: picture

            objectName: "placeIcon"
            x: row.account ? chevron.x + Theme.iconSm + Theme.space10 : row.inside ? Theme.folderIndent : Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            glyph: row.needsSignIn ? "warning" : row.icon
            size: Theme.iconRow
            color: row.needsSignIn ? Theme.warning : row.current ? Theme.text : Theme.muted
        }
        AnyScriptLabel {
            id: nameLabel

            objectName: "placeName"
            visible: !row.naming
            x: picture.x + (picture.visible ? picture.width + Theme.space10 : 0)
            width: Math.max(0, trailing.x - x - (trailing.width > 0 ? Theme.space10 : 0))
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            weight: row.account ? Theme.weightSemiBold : Theme.weightRegular
            tone: row.account || row.current ? Label.Normal : Label.Soft
            text: row.name
            elide: Text.ElideRight
            maximumLineCount: 1
            Accessible.ignored: true
        }

        Row {
            id: trailing

            anchors.right: parent.right
            anchors.rightMargin: Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.space6

            Icon {
                objectName: "placeSign"
                anchors.verticalCenter: parent.verticalCenter
                glyph: ({ "offline": "offline", "question": "info", "error": "error" })[row.sign] ?? ""
                size: Theme.iconSm
                color: row.sign === "error" ? Theme.negative : row.current ? Theme.textSoft : Theme.muted
            }
            Icon {
                objectName: "placeLock"
                anchors.verticalCenter: parent.verticalCenter
                glyph: row.readOnly ? "lock" : ""
                size: Theme.iconSm
                color: row.current ? Theme.textSoft : Theme.muted

                HoverHandler {
                    id: lockHover
                }
                ToolTip {
                    objectName: "lockToolTip"
                    visible: (lockHover.hovered || row.focusShown) && row.readOnly
                    text: "Only your company can change it"
                }
            }
            Text {
                objectName: "placeCount"
                visible: text.length > 0
                text: row.count
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textSm
                color: row.current ? Theme.textSoft : Theme.muted
                Accessible.ignored: true
            }
            // How many isn't known yet.
            Rectangle {
                objectName: "placeLoading"
                anchors.verticalCenter: parent.verticalCenter
                visible: row.isLoading && row.count.length === 0 && !row.account
                width: Theme.space20
                height: Theme.placeholderBar
                radius: height / 2
                color: Theme.selectionInactive
            }
            Text {
                objectName: "placeProvider"
                visible: text.length > 0
                text: row.needsSignIn || row.count.length > 0 ? "" : row.provider
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textXs
                color: Theme.muted
                Accessible.ignored: true
            }
            LinkButton {
                objectName: "placeSignIn"
                visible: row.needsSignIn
                small: true
                strong: true
                text: row.signInWord
                // A Tab stop only while the keys are on its row, so the list stays one stop.
                focusPolicy: row.cursor ? Qt.TabFocus : Qt.NoFocus
                onClicked: row.signInRequested()
                Accessible.ignored: !row.needsSignIn
            }
        }

        Loader {
            id: field

            width: parent.width
            active: row.naming
            sourceComponent: ActionsRename {
                fieldName: "Name of the group"
                fieldHeight: Theme.folderRowHeight
                initialText: row.nameText
                problem: row.nameProblem
                nameStart: nameLabel.x
                onAccepted: (name) => row.named(name)
                onCancelled: row.namingCancelled()
                Component.onCompleted: start()
            }
        }

        FocusRing {
            shown: row.focusShown && !row.naming
            inside: true
        }
        HoverHandler {
            id: hover
        }
        TapHandler {
            id: press

            onTapped: row.pressed()
        }
        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: (eventPoint) => row.menuRequested(eventPoint.position)
        }
    }

    Accessible.role: Accessible.TreeItem
    Accessible.name: spokenName
    Accessible.selectable: !account
    Accessible.selected: current
    Accessible.expandable: expandable
    Accessible.expanded: expandable && expanded
    Accessible.focusable: true
    Accessible.focused: cursor && focusShown
    Accessible.onPressAction: pressed()
}
