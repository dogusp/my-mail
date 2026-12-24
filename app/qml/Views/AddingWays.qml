pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What each way to connect Gmail brings (DESIGN §3.33): rows of 30, 13 px, a check or "–" under "App password"
// and "Own client".
Column {
    id: table

    required property var lines
    readonly property real columnWidth: Theme.scaled(Theme.settingWordsLeast / 2.2)

    component Cell: Item {
        id: cell

        property bool works

        width: table.columnWidth
        height: parent.height

        Icon {
            anchors.centerIn: parent
            glyph: cell.works ? "check" : ""
            color: Theme.positive
        }
        Label {
            anchors.centerIn: parent
            visible: !cell.works
            tone: Label.Muted
            text: "–"
            Accessible.ignored: true
        }
    }

    Item {
        width: parent.width
        height: Theme.controlMd

        Label {
            anchors.right: own.left
            width: table.columnWidth
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignHCenter
            textStyle: Label.Sm
            tone: Label.Muted
            text: "App password"
            Accessible.ignored: true
        }
        Label {
            id: own

            anchors.right: parent.right
            width: table.columnWidth
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignHCenter
            textStyle: Label.Sm
            tone: Label.Muted
            text: "Own client"
            Accessible.ignored: true
        }
    }

    Repeater {
        model: table.lines

        delegate: Item {
            id: row

            required property int index
            required property var modelData

            objectName: "way" + index
            width: table.width
            height: Theme.controlMd

            Rectangle {
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }
            Label {
                anchors.left: parent.left
                anchors.right: password.left
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Md
                tone: Label.Soft
                elide: Text.ElideRight
                text: row.modelData.label
                Accessible.ignored: true
            }
            Cell {
                id: password

                anchors.right: client.left
                works: row.modelData.state === "both"
            }
            Cell {
                id: client

                anchors.right: parent.right
                works: true
            }

            Accessible.role: Accessible.ListItem
            Accessible.name: modelData.label + ". " + modelData.word
        }
    }

    Accessible.role: Accessible.List
}
