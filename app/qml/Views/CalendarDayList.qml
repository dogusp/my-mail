pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Everything one day has (DESIGN §3.27, "+3 more"): a small panel over the month or at "+2". Up and Down go through it, Enter opens
// the event, and Esc closes it and gives the keyboard back.
PickerPopup {
    id: list

    // The core's `CalendarDay`.
    required property var day

    name: day.title
    padding: Theme.space12
    width: Math.min(Theme.viewMenuWidth, parent?.Window.width ?? Theme.viewMenuWidth)
    initialFocusItem: rows

    onAboutToHide: day.close()

    contentItem: Column {
        spacing: Theme.space6

        Item {
            width: parent.width
            height: Math.max(heading.implicitHeight, closeButton.height)

            Label {
                id: heading

                objectName: "dayListTitle"
                anchors.verticalCenter: parent.verticalCenter
                width: closeButton.x - Theme.space4
                textStyle: Label.Heading
                text: list.day.title
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
            }
            IconButton {
                id: closeButton

                objectName: "dayListClose"
                anchors.right: parent.right
                iconName: "window-close"
                iconSize: Theme.iconSm
                text: "Close"
                shortcut: "Esc"
                onClicked: list.close()
            }
        }

        T.Control {
            id: rows

            objectName: "dayListRows"
            // A day with very many scrolls.
            readonly property real most: Theme.windowHeight / 2

            width: parent.width
            implicitHeight: Math.min(view.contentHeight, most)
            padding: 0
            focusPolicy: Qt.StrongFocus

            contentItem: ListView {
                id: view

                objectName: "dayListView"
                model: list.day
                clip: true
                spacing: Theme.space2
                acceptedButtons: Qt.NoButton
                boundsBehavior: Flickable.StopAtBounds
                keyNavigationEnabled: false
                highlightFollowsCurrentItem: false
                currentIndex: -1

                T.ScrollBar.vertical: ScrollBar {}

                delegate: CalendarPiece {
                    id: row

                    width: ListView.view.width
                    height: Theme.allDayRow - Theme.space2
                    sourceComponent: CalendarEvent {
                        objectName: "dayListRow" + row.index
                        piece: row
                        form: row.piece === "bar" ? CalendarEvent.Bar : CalendarEvent.Line
                        listFocused: rows.activeFocus
                        onPressed: list.day.open(row.index)
                    }
                }
            }

            Connections {
                target: list.day

                function onCurrentRowChanged() {
                    if (list.day.currentRow >= 0)
                        view.positionViewAtIndex(list.day.currentRow, ListView.Contain)
                }
            }

            Keys.onPressed: (event) => {
                if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
                    return
                if (event.key === Qt.Key_Up)
                    list.day.move(-1)
                else if (event.key === Qt.Key_Down)
                    list.day.move(1)
                else if (event.key === Qt.Key_Home)
                    list.day.move(-view.count)
                else if (event.key === Qt.Key_End)
                    list.day.move(view.count)
                else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                    list.day.open(list.day.currentRow)
                else
                    return
                event.accepted = true
                rows.focusReason = Qt.TabFocusReason
            }

            Accessible.role: Accessible.List
            Accessible.name: list.day.title
        }

        LinkButton {
            objectName: "dayListOpen"
            text: "Open the day"
            onClicked: list.day.openDay()
        }
    }
}
