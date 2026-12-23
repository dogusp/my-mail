import QtQuick
import MyMail

// What can be done with the chosen picture (DESIGN §3.2): three sizes, words for those who do not see
// it, and sending it as a file instead.
Item {
    id: root

    property RichTextArea area: null
    // A signature has no files to send it with.
    property bool attachable: true
    // Its own width and height, and those shown.
    property list<int> sizes: [0, 0, 0, 0]
    readonly property int fitting: area ? Math.min(sizes[2], area.pictureRoom) : 0
    readonly property int small: Math.min(fitting, Math.round((area?.pictureRoom ?? 0) / 3))
    readonly property alias menu: choicesMenu
    readonly property alias wordsPanel: describePanel

    signal attachRequested(string name)

    function openAt(target: RichTextArea) {
        area = target
        sizes = Editor.pictureSize(target.textDocument, target.picture)
        choicesMenu.parent = target
        choicesMenu.x = Math.min(target.pictureRect.x, target.width - choicesMenu.width)
        choicesMenu.y = target.pictureRect.y + target.pictureRect.height + Theme.space8
        choicesMenu.openFromKeyboard()
    }

    Menu {
        id: choicesMenu

        objectName: "pictureMenuItems"
        name: "Picture"

        MenuItem {
            text: "Fit to the text"
            markable: true
            marked: root.sizes[0] === root.fitting
            onTriggered: root.area.resizePicture(root.fitting)
        }
        MenuItem {
            text: "Small"
            markable: true
            marked: root.sizes[0] === root.small && root.small !== root.fitting
            onTriggered: root.area.resizePicture(root.small)
        }
        MenuItem {
            text: "Original size"
            markable: true
            // Where the text is narrower it cannot be shown so.
            enabled: root.area !== null && root.sizes[2] <= root.area.pictureRoom
            marked: root.sizes[0] === root.sizes[2] && root.fitting !== root.sizes[2]
            onTriggered: root.area.resizePicture(root.sizes[2])
        }
        MenuSeparator {}
        MenuItem {
            text: "Describe the picture…"
            markable: true
            onTriggered: Qt.callLater(describePanel.openForPicture)
        }
        MenuItem {
            visible: root.attachable
            height: visible ? implicitHeight : 0
            text: "Send as an attachment"
            markable: true
            onTriggered: {
                const at = root.area.picture
                const name = Editor.pictureName(root.area.textDocument, at)
                root.area.remove(at, at + 1)
                root.attachRequested(name)
            }
        }
    }

    PickerPopup {
        id: describePanel

        objectName: "pictureWordsPanel"
        property int at: -1

        function openForPicture() {
            at = root.area.picture
            words.text = Editor.pictureDescription(root.area.textDocument, at)
            openUnder(root.area, true)
            x = choicesMenu.x
            y = choicesMenu.y
        }

        function keep() {
            Editor.setPictureDescription(root.area.textDocument, at, words.text)
            close()
        }

        width: Theme.linkPanelWidth
        padding: Theme.space14
        initialFocusItem: words.input
        name: "Describe the picture"

        contentItem: Column {
            spacing: Theme.space12

            TextField {
                id: words

                objectName: "pictureWords"
                width: parent.width
                label: "What the picture shows, for people who can't see it"
                onAccepted: describePanel.keep()
            }

            Row {
                anchors.right: parent.right
                spacing: Theme.space8

                Button {
                    size: Button.Small
                    text: "Cancel"
                    onClicked: describePanel.close()
                }
                Button {
                    objectName: "pictureWordsKeep"
                    size: Button.Small
                    variant: Button.Primary
                    text: "Done"
                    onClicked: describePanel.keep()
                }
            }
        }
    }
}
