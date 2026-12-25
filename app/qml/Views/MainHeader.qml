import QtQuick
import MyMail

// The main window's header (DESIGN §3.1): the folder list's button, "my-mail", the search field centred in
// what is left, the reading pane's button, the main menu's and the window buttons, over a 1 px line. Its
// empty space drags the window.
//
// Below `onePaneBelow` there is one pane anyway: "my-mail" and the reading pane's button go. Where the search
// field has no room to be read, a button stands in its place; pressed, the field covers the whole header.
FocusScope {
    id: header

    required property var hostWindow
    required property var commands
    // Whether the folder list shows, for the button's name.
    required property bool foldersShown
    required property var search
    property string searchPlaceholder: "Search mail and people"
    // Whether there is a reading pane that can be hidden, and whether it shows.
    property bool hasReadingPane: true
    property bool readingShown: true
    // The main menu is open under its button.
    property bool menuOpen: false
    // Where Tab goes from the search box while the results are shown.
    property Item resultsStart: null

    readonly property bool narrow: hostWindow.width < Theme.onePaneBelow
    // The Mac's menu bar has it all.
    readonly property bool hasMainMenu: Session.system !== "macos"
    // Where the window's own buttons begin, or the edge without them.
    readonly property real buttonsStart: width - (!Session.ownTitleBar || Session.system === "macos" ? Theme.titleCircleInset
        : Session.system === "windows" ? 3 * Theme.captionButtonWidth + Theme.headerButtonsGap
        : Theme.titleCircleInset + 3 * Theme.titleCircle + 2 * Theme.titleCircleGap + Theme.headerButtonsGap)
    // Where the Mac's end; nowhere in full screen, where they leave.
    readonly property real buttonsBefore: Session.system !== "macos" || hostWindow.visibility === Window.FullScreen ? 0
        : (hostWindow.chrome?.buttonsEnd || Theme.macButtonsInset + Theme.macButtonsWidth) + Theme.space4
    // Where the main menu opens.
    readonly property alias menuButton: mainMenuButton

    signal foldersToggled()
    signal readingToggled()
    signal menuRequested(bool byKeyboard)
    // The keyboard goes from the search box to the results, or back to where it came from.
    signal resultsRequested()
    signal backRequested()

    // --- The search field, or its button ---------------------------------------------------------------

    // From the header's edges to the field's zone. In a wide window both ends are as wide as each other, which
    // keeps the field in the middle.
    readonly property real zoneLeft: narrow ? toggleButton.x + toggleButton.width + Theme.space20
                                            : Theme.windowButtonsZone + Theme.space8
    readonly property real zoneRight: narrow ? mainMenuButton.x - Theme.space16
                                             : width - Theme.windowButtonsZone - Theme.space8
    readonly property real searchRoom: zoneRight - zoneLeft
    // In a narrow window large text needs more of it.
    readonly property bool cramped: searchRoom < (narrow ? Theme.scaled(Theme.searchMinWidth) : Theme.searchMinWidth)
    // The button was pressed: the field covers the header until it is left with nothing in it.
    property bool searchOpened: false
    readonly property bool covered: cramped && (searchOpened || search.active)

    onCoveredChanged: if (hostWindow.chrome) hostWindow.chrome.covered = covered
    onCrampedChanged: searchOpened = cramped && searchBox.activeFocus
    // It can also be ended from the results.
    readonly property bool searching: search.active
    onSearchingChanged: Qt.callLater(leaveEmptySearch)

    function focusSearch(reason: int) {
        searchOpened = cramped
        searchBox.focusField(reason)
    }

    // The first control the keyboard reaches here.
    function focusFirst(reason: int) {
        (covered ? closeSearch : toggleButton).forceActiveFocus(reason)
    }

    implicitHeight: Theme.titleArea

    WindowDragArea {
        anchors.fill: parent
        hostWindow: header.hostWindow
        onDoubleTapped: windowButtons.toggleMaximized()
    }

    IconButton {
        id: toggleButton

        objectName: "folderToggle"
        visible: !header.covered
        anchors.left: parent.left
        anchors.leftMargin: header.buttonsBefore + Theme.space8
        anchors.verticalCenter: parent.verticalCenter
        iconName: "sidebar"
        text: header.foldersShown ? "Hide the folder list" : "Show the folder list"
        shortcut: header.commands.keysOf("toggle-folders")
        onClicked: header.foldersToggled()
    }

    Label {
        objectName: "headerTitle"
        visible: Session.ownTitleBar && header.hasMainMenu && !header.narrow && !header.covered
        anchors.left: toggleButton.right
        anchors.leftMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(Theme.headerTitleWidth, Theme.windowButtonsZone - x)
        textStyle: Label.Md
        tone: Label.Muted
        text: Session.appName
        elide: Text.ElideRight
        Accessible.role: Accessible.TitleBar
    }

    IconButton {
        id: closeSearch

        objectName: "closeSearch"
        visible: header.covered
        anchors.left: parent.left
        anchors.leftMargin: header.buttonsBefore + Theme.space6
        anchors.verticalCenter: parent.verticalCenter
        iconName: "chevron-left"
        text: "Close the search"
        shortcut: "Esc"
        onClicked: searchBox.close()
    }

    SearchBox {
        id: searchBox

        readonly property real wanted: Math.max(Theme.searchMinWidth,
            Math.min(header.narrow ? Theme.searchWidthNarrow : Theme.searchWidth, header.searchRoom))

        // Over the whole header, beside the arrow.
        readonly property real coveredX: closeSearch.x + closeSearch.width + Theme.space6

        objectName: "searchField"
        visible: !header.cramped || header.covered
        anchors.verticalCenter: parent.verticalCenter
        x: header.covered ? coveredX
                          : Math.round(header.zoneLeft + (header.searchRoom - wanted) / 2)
        width: header.covered ? header.width - coveredX - Theme.space6 : wanted
        // Large text makes it no higher than its place.
        height: Math.min(implicitHeight, header.height - 2 * Theme.space4)
        search: header.search
        placeholder: header.searchPlaceholder
        keys: Session.system === "macos" ? header.commands.keysOf("search") : header.commands.keysOf("search").replace("+", " ")
        resultsStart: header.resultsStart
        onResultsRequested: header.resultsRequested()
        onBackRequested: {
            header.searchOpened = false
            header.backRequested()
        }
        onActiveFocusChanged: if (!activeFocus && !closeSearch.activeFocus) Qt.callLater(header.leaveEmptySearch)
    }

    onMenuOpenChanged: Qt.callLater(leaveEmptySearch)

    // The keyboard went elsewhere, and nothing is searched for: the header is back. Not while only another
    // window is in front.
    function leaveEmptySearch() {
        if (searchOpened && Window.active && !menuOpen && !searchBox.activeFocus && !closeSearch.activeFocus && !search.active)
            searchOpened = false
    }

    IconButton {
        id: searchButton

        objectName: "searchButton"
        visible: header.cramped && !header.covered
        anchors.right: mainMenuButton.left
        anchors.rightMargin: header.hasMainMenu ? Theme.space2 : 0
        anchors.verticalCenter: parent.verticalCenter
        iconName: "search"
        text: "Search"
        shortcut: header.commands.keysOf("search")
        onClicked: header.focusSearch(visualFocus ? Qt.TabFocusReason : Qt.MouseFocusReason)
    }

    IconButton {
        objectName: "readingToggle"
        visible: header.hasReadingPane && !header.narrow && !header.covered
        anchors.right: mainMenuButton.left
        anchors.rightMargin: header.hasMainMenu ? Theme.space2 : 0
        anchors.verticalCenter: parent.verticalCenter
        iconName: "panes"
        text: header.readingShown ? "Hide the reading pane" : "Show the reading pane"
        shortcut: header.commands.keysOf("toggle-reading-pane")
        onClicked: header.readingToggled()
    }

    IconButton {
        id: mainMenuButton

        objectName: "mainMenuButton"
        visible: header.hasMainMenu && !header.covered
        // Beside the circles, whose own room to be pressed begins right after the gap; without them at the edge.
        x: header.buttonsStart - (header.hasMainMenu ? width : 0)
        anchors.verticalCenter: parent.verticalCenter
        down: pressed || header.menuOpen
        iconName: "lines"
        text: "Main menu"
        shortcut: header.commands.keysOf("main-menu")
        onClicked: header.menuRequested(visualFocus)
        Accessible.role: Accessible.ButtonMenu
    }

    WindowButtons {
        id: windowButtons

        objectName: "windowButtons"
        visible: Session.ownTitleBar && !header.covered
        hostWindow: header.hostWindow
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
