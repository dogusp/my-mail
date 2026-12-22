import QtQuick
import MyMail

// The main window's header (DESIGN §3.1): the folder list's button, "my-mail", the search field
// centred in what is left, and the window buttons, over a 1 px line. Its empty space drags the
// window.
FocusScope {
    id: header

    required property var hostWindow
    required property var commands
    // Whether the folder list shows, for the button's name.
    required property bool foldersShown
    required property var search
    // Where Tab goes from the search box while the results are shown.
    property Item resultsStart: null

    signal foldersToggled()
    // The keyboard goes from the search box to the results, or back to where it came from.
    signal resultsRequested()
    signal backRequested()

    function focusSearch(reason: int) {
        searchBox.focusField(reason)
    }

    // The first control the keyboard reaches here.
    function focusFirst(reason: int) {
        toggleButton.forceActiveFocus(reason)
    }

    implicitHeight: Theme.headerHeight

    WindowDragArea {
        anchors.fill: parent
        hostWindow: header.hostWindow
        onDoubleTapped: windowButtons.toggleMaximized()
    }

    IconButton {
        id: toggleButton

        objectName: "folderToggle"
        anchors.left: parent.left
        anchors.leftMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter
        iconName: "sidebar"
        text: header.foldersShown ? "Hide the folder list" : "Show the folder list"
        shortcut: header.commands.keysOf("toggle-folders")
        onClicked: header.foldersToggled()
    }

    Label {
        id: appName

        objectName: "headerTitle"
        visible: Session.ownTitleBar
        anchors.left: toggleButton.right
        anchors.leftMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter
        width: Theme.headerTitleWidth
        textStyle: Label.Md
        tone: Label.Muted
        text: Session.appName
        elide: Text.ElideRight
        Accessible.role: Accessible.TitleBar
    }

    Item {
        id: searchZone

        anchors.left: appName.right
        anchors.leftMargin: Theme.space8
        anchors.right: buttonsZone.left
        anchors.rightMargin: Theme.space8
        anchors.top: parent.top
        anchors.bottom: parent.bottom

        SearchBox {
            id: searchBox

            objectName: "searchField"
            anchors.centerIn: parent
            width: Math.max(Theme.searchMinWidth, Math.min(Theme.searchWidth, parent.width))
            search: header.search
            keys: header.commands.keysOf("search").replace("+", " ")
            resultsStart: header.resultsStart
            onResultsRequested: header.resultsRequested()
            onBackRequested: header.backRequested()
        }
    }

    Item {
        id: buttonsZone

        anchors.right: parent.right
        anchors.rightMargin: Theme.space6
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        width: Theme.windowButtonsZone

        WindowButtons {
            id: windowButtons

            visible: Session.ownTitleBar
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            hostWindow: header.hostWindow
        }
    }

    Rectangle {
        objectName: "headerLine"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: Theme.borderWidth
        color: Theme.border
    }

    Accessible.role: Accessible.ToolBar
    Accessible.name: "Header"
}
