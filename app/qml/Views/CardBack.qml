import QtQuick
import MyMail

// Back on a card (DESIGN §3.3): a muted text button pulled 8 px left and 12 px up (4 px less below), so its
// chevron lines up with the content edge (as drawn).
Item {
    id: backItem

    // The button's name for tests; each Back has its own.
    property string buttonName: "back"
    readonly property alias button: backButton

    signal clicked()

    implicitWidth: backButton.implicitWidth - Theme.textButtonPadding
    implicitHeight: backButton.implicitHeight - Theme.space12 - Theme.space4

    TextButton {
        id: backButton

        objectName: backItem.buttonName
        x: -Theme.textButtonPadding
        y: -Theme.space12
        tone: TextButton.Muted
        iconName: "chevron-left"
        iconSize: Theme.iconBack
        text: "Back"
        onClicked: backItem.clicked()
    }
}
