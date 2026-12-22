pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Settings → About → Licences (DESIGN §3.21): everything my-mail is made with, on the left, and the text of
// the chosen one's licence. The list is the build's own (`licences`, ARCHITECTURE §9.13). In a narrow
// dialog or with large text the list is above the text.
SettingsPage {
    id: page

    required property var licences
    readonly property alias list: list
    readonly property bool narrow: column.width < Theme.scaled(Theme.licenceListWidth) + Theme.scaled(Theme.settingWordsLeast)
    readonly property real boxHeight: Math.max(Theme.scaled(Theme.settingWordsLeast), room - body.y)

    title: "Licences"
    backText: "About"

    Label {
        width: parent.width
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: "The software my-mail is made with. Each keeps its own licence."
    }

    Item {
        id: body

        width: parent.width
        implicitHeight: page.narrow ? names.height + Theme.space12 + textBox.height : page.boxHeight

        T.Control {
            id: names

            objectName: "licenceNames"
            width: page.narrow ? parent.width : Theme.scaled(Theme.licenceListWidth)
            height: page.narrow ? 5 * Theme.control : page.boxHeight
            topPadding: Theme.space6
            focusPolicy: Qt.StrongFocus

            contentItem: ListView {
                id: list

                model: page.licences
                currentIndex: page.licences.currentRow
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                acceptedButtons: Qt.NoButton
                keyNavigationEnabled: false
                highlightMoveDuration: 0
                T.ScrollBar.vertical: ScrollBar {}

                delegate: Rectangle {
                    id: entry

                    required property int index
                    required property string name
                    required property string licence
                    readonly property bool current: index === page.licences.currentRow

                    objectName: "licence" + index
                    width: ListView.view.width
                    height: Theme.control
                    radius: Theme.radiusControl
                    color: current ? Theme.selection : hover.hovered ? Theme.hover : Theme.none

                    Rectangle {
                        visible: entry.current
                        width: Theme.selectionBar
                        height: parent.height
                        radius: width / 2
                        color: Theme.accent
                    }

                    Label {
                        x: Theme.space10
                        anchors.right: kind.left
                        anchors.rightMargin: Theme.space8
                        anchors.left: parent.left
                        anchors.leftMargin: Theme.space10
                        anchors.verticalCenter: parent.verticalCenter
                        textStyle: Label.Base
                        tone: entry.current ? Label.Normal : Label.Soft
                        elide: Text.ElideRight
                        text: entry.name
                        Accessible.ignored: true
                    }

                    Label {
                        id: kind

                        anchors.right: parent.right
                        anchors.rightMargin: Theme.space10
                        anchors.verticalCenter: parent.verticalCenter
                        width: Math.min(implicitWidth, parent.width / 2)
                        horizontalAlignment: Text.AlignRight
                        textStyle: Label.Sm
                        tone: entry.current ? Label.Soft : Label.Muted
                        elide: Text.ElideRight
                        text: entry.licence
                        Accessible.ignored: true
                    }

                    FocusRing {
                        shown: entry.current && names.visualFocus
                        inside: true
                    }
                    HoverHandler {
                        id: hover
                    }
                    TapHandler {
                        onTapped: {
                            page.licences.selectRow(entry.index)
                            names.forceActiveFocus(Qt.MouseFocusReason)
                            names.focusReason = Qt.MouseFocusReason
                        }
                    }

                    Accessible.role: Accessible.ListItem
                    Accessible.name: name + ", " + licence
                    Accessible.selectable: true
                    Accessible.selected: current
                }
            }

            Keys.onPressed: (event) => {
                const pageStep = Math.max(1, Math.floor(list.height / Theme.control) - 1)
                const last = list.count - 1
                const row = page.licences.currentRow
                const to = event.key === Qt.Key_Down ? row + 1 : event.key === Qt.Key_Up ? row - 1
                         : event.key === Qt.Key_PageDown ? row + pageStep : event.key === Qt.Key_PageUp ? row - pageStep
                         : event.key === Qt.Key_Home ? 0 : event.key === Qt.Key_End ? last : -2
                if (to === -2)
                    return
                event.accepted = true
                page.licences.selectRow(Math.max(0, Math.min(last, to)))
            }

            Accessible.role: Accessible.List
            Accessible.name: "Licences"
        }

        Rectangle {
            id: textBox

            x: page.narrow ? 0 : names.width + Theme.space18
            y: page.narrow ? names.height + Theme.space12 : 0
            width: parent.width - x
            height: page.boxHeight
            radius: Theme.radiusCard
            color: Theme.window
            border.width: Theme.borderWidth
            border.color: Theme.border

            Flickable {
                id: textFlick

                anchors.fill: parent
                anchors.margins: Theme.borderWidth
                contentWidth: width
                contentHeight: licenceText.implicitHeight
                boundsBehavior: Flickable.StopAtBounds
                acceptedButtons: Qt.NoButton
                clip: true

                T.ScrollBar.vertical: ScrollBar {}

                T.TextArea {
                    id: licenceText

                    objectName: "licenceText"
                    width: textFlick.width
                    height: Math.max(textFlick.height, implicitHeight)
                    implicitHeight: contentHeight + topPadding + bottomPadding
                    topPadding: Theme.space14
                    bottomPadding: Theme.space14
                    leftPadding: Theme.space16
                    rightPadding: Theme.space16
                    readOnly: true
                    selectByMouse: true
                    textFormat: Text.PlainText
                    wrapMode: TextEdit.Wrap
                    font.family: Theme.monoFontFamily
                    font.pixelSize: Theme.note
                    color: Theme.textSoft
                    selectionColor: Theme.selection
                    selectedTextColor: Theme.text
                    text: page.licences.text
                    onTextChanged: textFlick.contentY = 0

                    // Read only: the keys scroll, and Tab goes on.
                    Keys.onPressed: (event) => {
                        const line = Theme.shortcutRowHeight
                        const step = event.key === Qt.Key_Down ? line : event.key === Qt.Key_Up ? -line
                                   : event.key === Qt.Key_PageDown || event.key === Qt.Key_Space ? textFlick.height - line
                                   : event.key === Qt.Key_PageUp ? line - textFlick.height
                                   : event.key === Qt.Key_Home ? -textFlick.contentHeight
                                   : event.key === Qt.Key_End ? textFlick.contentHeight : 0
                        if (step === 0 || event.modifiers & (Qt.ShiftModifier | Qt.ControlModifier))
                            return
                        textFlick.contentY = Math.max(0, Math.min(textFlick.contentHeight - textFlick.height,
                                                                  textFlick.contentY + step))
                        event.accepted = true
                    }

                    background: Item {
                        FocusRing {
                            shown: licenceText.activeFocus
                            inside: true
                            targetRadius: Theme.radiusCard
                        }
                    }

                    Accessible.role: Accessible.EditableText
                    Accessible.readOnly: true
                    Accessible.name: "Text of the licence"
                }
            }
        }
    }
}
