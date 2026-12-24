import QtQuick
import MyMail

// Details on a card (DESIGN §3.3, state 8): closed at first; open, the technical lines in a box with "Copy
// details".
Column {
    id: details

    required property string text
    property bool open: false

    signal copyRequested()

    spacing: Theme.space8
    onTextChanged: open = false

    TextButton {
        objectName: "detailsButton"
        x: -Theme.textButtonPadding
        tone: TextButton.Soft
        iconName: details.open ? "chevron-down" : "chevron-right"
        iconSize: Theme.iconSm
        text: "Details"
        Accessible.role: Accessible.ButtonDropDown
        Accessible.expandable: true
        Accessible.expanded: details.open
        onClicked: details.open = !details.open
    }

    CopyBox {
        objectName: "detailsBox"
        width: parent.width
        visible: details.open
        wrapping: true
        text: details.text
        buttonText: "Copy details"
        onCopyRequested: details.copyRequested()
    }
}
