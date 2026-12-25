pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What each way to connect Gmail brings (DESIGN §3.33): rows of 30, 13 px, a check or "–" under "App password"
// and "Own client". Where the words would have too little room beside the two (large text), the ways stand below
// each other, each with its own rows (§3.44).
Column {
    id: table

    required property var lines
    readonly property real columnWidth: Theme.scaled(Theme.settingWordsLeast / 2.2)
    readonly property bool stacked: width > 0 && width - 2 * columnWidth < Theme.scaled(Theme.settingWordsLeast * 0.6)
    readonly property var rows: {
        const all = lines.map(line => ({ line: line, password: line.state === "both" }))
        if (!stacked)
            return all
        return [{ head: "App password" }, ...all,
                { head: "Own client" }, ...all.map(one => ({ line: one.line, password: true }))]
    }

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
        visible: !table.stacked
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
        model: table.rows

        delegate: Item {
            id: row

            required property int index
            required property var modelData
            readonly property string head: modelData.head ?? ""

            objectName: "way" + index
            width: table.width
            height: Theme.controlMd

            Rectangle {
                width: parent.width
                height: Theme.borderWidth
                visible: row.head.length === 0
                color: Theme.border
            }
            Label {
                anchors.left: parent.left
                anchors.right: password.left
                anchors.verticalCenter: parent.verticalCenter
                textStyle: row.head.length > 0 ? Label.Sm : Label.Md
                tone: row.head.length > 0 ? Label.Muted : Label.Soft
                elide: Text.ElideRight
                text: row.head || row.modelData.line.label
                Accessible.ignored: true
            }
            Cell {
                id: password

                anchors.right: client.left
                visible: row.head.length === 0
                works: row.modelData.password ?? false
            }
            Cell {
                id: client

                anchors.right: parent.right
                width: table.stacked ? 0 : table.columnWidth
                visible: !table.stacked
                works: true
            }

            Accessible.role: head.length > 0 ? Accessible.Heading : Accessible.ListItem
            Accessible.name: head.length > 0 ? head
                : table.stacked ? modelData.line.label + ", " + (modelData.password ? "yes" : "no")
                                : modelData.line.label + ". " + modelData.line.word
        }
    }

    Accessible.role: Accessible.List
}
