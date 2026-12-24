import QtQuick
import MyMail

// The formatting bar (DESIGN §3.2): one Tab stop, 44 tall. It shows what is on at the cursor of
// `area` and changes the text there; the text keeps the focus. Where the bar does not fit, the rarer
// buttons are in its More menu.
Toolbar {
    id: bar

    // The text it works on; null while there is none.
    required property RichTextArea area
    // Whether this text can have pictures; an automatic reply can not.
    property bool pictures: true
    readonly property bool complete: width >= fullWidth
    // All buttons, their gaps, the two lines and the bar's own padding.
    readonly property int fullWidth: (pictures ? 10 : 9) * Theme.control + 2 * (2 * Theme.space6 + Theme.borderWidth)
                                     + 12 * Theme.space2 + 2 * Theme.space12

    signal linkRequested()
    signal pictureRequested()

    readonly property alias linkButton: linkItem

    // Keys and panels that want the colours, wherever the button is now.
    function openColours() {
        colours.open()
    }

    name: "Formatting"
    enabled: area !== null
    // Large text in a narrow place gives it a second line.
    height: Math.max(Theme.headerHeight, lines * Theme.control + (lines - 1) * Theme.space2 + 2 * Theme.space6)

    component Line: Item {
        implicitWidth: Theme.borderWidth + 2 * Theme.space6
        implicitHeight: Theme.control

        Rectangle {
            anchors.centerIn: parent
            width: Theme.borderWidth
            height: Theme.toolbarSeparator
            color: Theme.border
        }
    }

    FormatButton {
        objectName: "formatBold"
        text: "Bold"
        shortcut: "Ctrl+B"
        iconName: "bold"
        on: bar.area?.bold ?? false
        onClicked: bar.area.toggle("bold")
    }
    FormatButton {
        objectName: "formatItalic"
        text: "Italic"
        shortcut: "Ctrl+I"
        iconName: "italic"
        on: bar.area?.italic ?? false
        onClicked: bar.area.toggle("italic")
    }
    FormatButton {
        objectName: "formatUnderline"
        text: "Underline"
        shortcut: "Ctrl+U"
        iconName: "underline"
        on: bar.area?.underline ?? false
        onClicked: bar.area.toggle("underline")
    }

    Line {}

    FormatButton {
        objectName: "formatBulleted"
        text: "Bulleted list"
        shortcut: "Ctrl+Shift+8"
        iconName: "list-bulleted"
        on: bar.area?.bulleted ?? false
        onClicked: bar.area.toggle("bulleted")
    }
    FormatButton {
        objectName: "formatNumbered"
        visible: bar.complete
        text: "Numbered list"
        shortcut: "Ctrl+Shift+7"
        iconName: "list-numbered"
        on: bar.area?.numbered ?? false
        onClicked: bar.area.toggle("numbered")
    }
    FormatButton {
        objectName: "formatQuote"
        visible: bar.complete
        text: "Quote"
        shortcut: "Ctrl+Shift+9"
        iconName: "quote"
        on: bar.area?.quoted ?? false
        onClicked: bar.area.toggle("quote")
    }

    Line {
        visible: bar.complete
    }

    FormatButton {
        id: linkItem

        objectName: "formatLink"
        text: "Link"
        shortcut: "Ctrl+K"
        iconName: "link"
        onClicked: bar.linkRequested()
        switches: false
    }
    FormatButton {
        objectName: "formatPicture"
        visible: bar.complete && bar.pictures
        text: "Picture"
        iconName: "picture"
        onClicked: bar.pictureRequested()
        switches: false
    }
    FormatButton {
        id: colourButton

        objectName: "formatColour"
        visible: bar.complete
        text: "Text colour"
        open: colours.visible
        onClicked: colours.visible ? colours.close() : colours.open()
        switches: false

        // An “A” over the colour of the text.
        Column {
            anchors.centerIn: parent
            spacing: Theme.space2

            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                text: "A"
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textMd
                font.weight: Theme.weightSemiBold
                lineHeightMode: Text.FixedHeight
                lineHeight: Theme.textMd
                color: !colourButton.enabled ? Theme.faint
                     : colourButton.hovered || colourButton.visualFocus || colourButton.open ? Theme.text : Theme.muted
                Accessible.ignored: true
            }

            Rectangle {
                readonly property string own: bar.area?.colour ?? ""

                objectName: "colourSwatch"
                width: Theme.formatSwatchWidth
                height: Theme.formatSwatchHeight
                radius: Theme.formatSwatchRadius
                color: !colourButton.enabled ? Theme.faint
                     : own.length === 0 ? Theme.text : own === "mixed" ? Theme.muted : Theme.inkShown(own)
            }
        }
    }
    FormatButton {
        objectName: "formatClear"
        visible: bar.complete
        text: "Clear formatting"
        shortcut: "Ctrl+\\"
        iconName: "clear-format"
        onClicked: bar.area.clearFormat()
        switches: false
    }

    FormatButton {
        id: moreButton

        objectName: "formatMore"
        visible: !bar.complete
        text: "More formatting"
        iconName: "more"
        open: more.visible
        onClicked: visualFocus ? more.openFromKeyboard() : more.open()
        switches: false
    }

    Menu {
        id: more

        objectName: "formatMoreMenu"
        name: moreButton.text
        parent: moreButton
        y: moreButton.height

        MenuItem {
            text: "Numbered list"
            shortcut: "Ctrl+Shift+7"
            markable: true
            marked: bar.area?.numbered ?? false
            onTriggered: bar.area.toggle("numbered")
        }
        MenuItem {
            text: "Quote"
            shortcut: "Ctrl+Shift+9"
            markable: true
            marked: bar.area?.quoted ?? false
            onTriggered: bar.area.toggle("quote")
        }
        MenuItem {
            text: "Picture…"
            markable: true
            chooses: false
            onTriggered: bar.pictureRequested()
        }
        MenuItem {
            text: "Text colour…"
            markable: true
            chooses: false
            onTriggered: Qt.callLater(colours.open)
        }
        MenuItem {
            text: "Clear formatting"
            shortcut: "Ctrl+\\"
            markable: true
            chooses: false
            onTriggered: bar.area.clearFormat()
        }
    }

    ColourPicker {
        id: colours

        objectName: "colourPicker"
        parent: bar.complete ? colourButton : moreButton
        y: parent.height
        x: Math.round((parent.width - width) / 2)
        current: bar.area?.colour ?? ""
        onChosen: (colour) => bar.area.setColour(colour)
    }
}
