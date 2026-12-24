pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import MyMail

// One account in Settings → Accounts (DESIGN §3.10): grip, avatar, name and address, the kind
// line, the "needs you to sign in again" line, Sign in again and More. Padding 12 10 12 8, gap
// 12, a 1 px `border` line under it and the `hover` overlay over the whole row. It speaks as one
// sentence the core builds (`spokenName`). Its buttons are Tab stops only while it is the
// current row, so the list stays one Tab stop.
Item {
    id: row

    required property int index
    required property string accountId
    required property string displayName
    required property string address
    required property string initials
    required property string kindLine
    required property bool needsSignIn
    required property string spokenName
    // The words of the button that signs in: "Enter password" for an account with one.
    property string signInWord: "Sign in again"
    // What the row reports; the page acts on it.
    signal menuRequested(var point)
    signal menuKeyed()
    signal signInAgainClicked()
    signal pressed()
    signal dragStarted()
    signal dragMoved(int index)
    signal dragFinished()
    // Whether the list has the keyboard focus, and whether that focus is shown (it came from the
    // keyboard): the current row then draws the ring.
    property bool listFocused: false
    property bool focusShown: false

    readonly property bool current: ListView.isCurrentItem
    readonly property alias moreButton: moreButton
    readonly property alias signInButton: signInButton

    implicitHeight: layout.implicitHeight + Theme.accountRowPaddingTop + Theme.accountRowPaddingBottom
                    + Theme.borderWidth

    Rectangle {
        objectName: "rowOverlay"
        anchors.fill: parent
        color: drag.active ? Theme.press : hover.hovered ? Theme.hover : Theme.none
    }

    // The keyboard focus on the list shows as a ring inside the current row.
    FocusRing {
        shown: row.current && row.focusShown
        inside: true
        targetRadius: 0
    }

    HoverHandler {
        id: hover
    }

    TapHandler {
        acceptedButtons: Qt.LeftButton
        onTapped: {
            row.pressed()
        }
    }

    TapHandler {
        acceptedButtons: Qt.RightButton
        onTapped: (eventPoint) => row.menuRequested(eventPoint.position)
    }

    // Dragging the row reorders it; the page draws where it will land.
    DragHandler {
        id: drag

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

    RowLayout {
        id: layout

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.topMargin: Theme.accountRowPaddingTop
        anchors.leftMargin: Theme.accountRowPaddingLeft
        anchors.rightMargin: Theme.accountRowPaddingRight
        spacing: Theme.space12

        Icon {
            objectName: "grip"
            glyph: "grip"
            glyphWidth: Theme.gripWidth
            glyphHeight: Theme.gripHeight
            color: Theme.faint
            Accessible.ignored: true
        }

        Avatar {
            initials: row.initials
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: Theme.space2

            Text {
                objectName: "nameLine"
                Layout.fillWidth: true
                textFormat: Text.PlainText
                elide: Text.ElideRight
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textBase
                font.weight: Theme.weightMedium
                color: Theme.text
                // The name, then the address in 400 `muted`: two runs of one line, so it elides
                // as one. An account without a name shows its address alone, in the name's place.
                readonly property bool named: row.displayName.length > 0
                text: named ? row.displayName : row.address
                Accessible.ignored: true

                Text {
                    objectName: "addressText"
                    visible: parent.named
                    x: Math.min(parent.implicitWidth, parent.width) + spacer.width
                    width: Math.max(0, parent.width - x)
                    anchors.baseline: parent.baseline
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.textBase
                    font.weight: Theme.weightRegular
                    color: Theme.muted
                    text: "<" + row.address + ">"
                    Accessible.ignored: true

                    Text {
                        id: spacer

                        visible: false
                        textFormat: Text.PlainText
                        font: parent.font
                        text: " "
                    }
                }
            }

            Label {
                objectName: "kindLine"
                Layout.fillWidth: true
                textStyle: Label.Sm
                tone: Label.Muted
                text: row.kindLine
                elide: Text.ElideRight
                Accessible.ignored: true
            }

            RowLayout {
                objectName: "needsSignInLine"
                Layout.fillWidth: true
                Layout.topMargin: Theme.space2
                visible: row.needsSignIn
                spacing: Theme.space6

                Icon {
                    glyph: "warning"
                    size: Theme.iconInline
                    color: Theme.warning
                }

                Label {
                    Layout.fillWidth: true
                    textStyle: Label.Sm
                    tone: Label.Warning
                    text: "Needs you to sign in again: its mail is not updating"
                    elide: Text.ElideRight
                    Accessible.ignored: true
                }
            }
        }

        Button {
            id: signInButton

            objectName: "rowSignInAgain"
            visible: row.needsSignIn
            size: Button.Small
            text: row.signInWord
            focusPolicy: row.current ? Qt.TabFocus : Qt.NoFocus
            onClicked: row.signInAgainClicked()
        }

        IconButton {
            id: moreButton

            objectName: "rowMore"
            iconName: "more"
            text: "More for this account"
            focusPolicy: row.current ? Qt.TabFocus : Qt.NoFocus
            onClicked: row.menuRequested(null)
            // Space or Enter on the focused More button opens the menu from the keyboard.
            Keys.onSpacePressed: (event) => { row.menuKeyed(); event.accepted = true }
            Keys.onReturnPressed: (event) => { row.menuKeyed(); event.accepted = true }
            Keys.onEnterPressed: (event) => { row.menuKeyed(); event.accepted = true }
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
    Accessible.name: row.spokenName
    Accessible.selected: row.current
    Accessible.focusable: true
    Accessible.focused: row.current && row.listFocused
}
