pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Files dragged over a mail being written (DESIGN §3.2). Pictures can go into the text or beside it:
// two places say so. Everything else is attached. What the files are is only read from their names
// here; the core reads the files.
DropArea {
    id: area

    // How far down the two places start: under the formatting bar.
    property real placesTop: 0
    property var held: []
    readonly property bool pictures: held.length > 0
        && held.every(url => /\.(png|jpe?g|gif|webp|bmp)$/i.test(url.toString()))

    signal filesDropped(var urls, bool inText)

    // The place under the pointer, for a picture.
    readonly property bool inText: pictures && drag.x < width / 2

    function begin(urls: var) {
        held = urls
    }

    keys: ["text/uri-list"]
    onEntered: (drag) => {
        const files = drag.urls.filter(url => url.toString().startsWith("file:"))
        drag.accepted = files.length > 0
        begin(files)
    }
    onExited: held = []
    onDropped: (drop) => {
        filesDropped(held, inText)
        held = []
        drop.acceptProposedAction()
    }

    Item {
        anchors.fill: parent
        visible: area.held.length > 0

        Rectangle {
            objectName: "dropVeil"
            visible: !area.pictures
            anchors.fill: parent
            color: Theme.scrimTint
            border.width: Theme.dropOutline
            border.color: Theme.accent
        }

        Rectangle {
            objectName: "dropFiles"
            visible: !area.pictures
            anchors.fill: parent
            anchors.topMargin: area.placesTop + Theme.space12
            anchors.leftMargin: Theme.space16
            anchors.rightMargin: Theme.space16
            anchors.bottomMargin: Theme.space16
            radius: Theme.radiusCard
            color: Theme.selection

            Label {
                anchors.centerIn: parent
                textStyle: Label.Lg
                weight: Theme.weightMedium
                text: area.held.length === 1 ? "Drop to attach 1 file" : "Drop to attach " + area.held.length + " files"
            }
        }

        Row {
            id: places

            visible: area.pictures
            anchors.fill: parent
            anchors.topMargin: area.placesTop + Theme.space12
            anchors.leftMargin: Theme.space16
            anchors.rightMargin: Theme.space16
            anchors.bottomMargin: Theme.space16
            spacing: Theme.space12

            Repeater {
                model: [{ title: "Put it in the text", note: "Shown between the lines", inText: true },
                        { title: "Attach it", note: "A file below the text", inText: false }]

                delegate: Rectangle {
                    id: place

                    required property var modelData
                    readonly property bool current: modelData.inText === area.inText

                    objectName: modelData.inText ? "dropInText" : "dropBeside"
                    width: (places.width - places.spacing) / 2
                    height: places.height
                    radius: Theme.radiusCard
                    color: current ? Theme.selection : Theme.pane
                    border.width: current ? Theme.dropOutline : 0
                    border.color: Theme.accent

                    DashedFrame {
                        anchors.fill: parent
                        visible: !place.current
                    }

                    Column {
                        anchors.centerIn: parent
                        width: parent.width - 2 * Theme.space16

                        Label {
                            width: parent.width
                            horizontalAlignment: Text.AlignHCenter
                            textStyle: Label.Lg
                            weight: Theme.weightMedium
                            text: place.modelData.title
                            wrapMode: Text.Wrap
                        }
                        Label {
                            width: parent.width
                            horizontalAlignment: Text.AlignHCenter
                            textStyle: Label.Md
                            tone: Label.Soft
                            text: place.modelData.note
                            wrapMode: Text.Wrap
                        }
                    }
                }
            }
        }
    }
}
