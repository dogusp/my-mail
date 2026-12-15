pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The main window. It draws its own title bar on every desktop (client-side decorations,
// docs/DESIGN.md §3.1): the header ("my-mail" and the window buttons, §3.3's first-start header)
// on the `window` surface. Under it, what `Session.screen` says (ARCHITECTURE §9.2):
// - "first-start": the sign-in card (§3.3), centred;
// - "accounts": until the main window's panes exist (M2), the empty surface with Settings →
//   Accounts open over it (Ctrl+, opens it again);
// - "" while the core starts: nothing.
// The toast (§3.8) floats over all of it.
T.ApplicationWindow {
    id: window

    // Floating windows have a frame line, and rounded corners where a compositor can draw them
    // (DESIGN §3.1); maximised and full-screen ones touch the screen edges and have neither.
    readonly property bool floating: visibility !== Window.Maximized
                                     && visibility !== Window.FullScreen
    readonly property bool rounded: floating && Session.compositing
    readonly property int frameWidth: floating ? Theme.borderWidth : 0

    // Where the keyboard focus goes, for the debug log (Session.focusMoved): names, no text.
    onActiveFocusItemChanged: {
        const item = window.activeFocusItem
        Session.focusMoved(item ? item.objectName : "",
                           item ? item.toString().replace(/[_(].*$/, "") : "")
    }

    function toggleMaximized() {
        if (visibility === Window.Maximized)
            showNormal()
        else
            showMaximized()
    }

    width: Theme.windowWidth
    height: Theme.windowHeight
    minimumWidth: Theme.windowMinWidth
    minimumHeight: Theme.windowMinHeight
    visible: true
    title: Session.appName
    flags: Qt.Window | Qt.FramelessWindowHint
    // The window always has an alpha channel (a window cannot gain one after it was created, and
    // an X11 compositor may start at any time); the frame below fills it and draws its shape.
    // With a compositor the corners outside the frame are see-through. Without one (X11) they
    // would show black, so the frame is square and covers every pixel.
    color: Theme.none

    font.family: Theme.fontFamily
    font.pixelSize: Theme.textMd

    // The core's objects; tests hand in stand-ins.
    property var signIn: SignIn
    property var accounts: Accounts
    property var toasts: Toasts
    property var settings: Settings

    readonly property string shownScreen: Session.screen
    readonly property alias settingsDialog: settingsPopup
    readonly property alias signInCard: firstStartCard

    function openSettings() {
        if (window.shownScreen === "accounts" && !settingsPopup.visible)
            settingsPopup.openFromKeyboard()
    }

    onShownScreenChanged: {
        if (window.shownScreen === "accounts") {
            openSettings()
        } else {
            settingsPopup.close()
            if (window.shownScreen === "first-start")
                Qt.callLater(firstStartCard.focusFirstAction)
        }
    }
    Component.onCompleted: {
        if (window.shownScreen === "accounts")
            Qt.callLater(openSettings)
        else if (window.shownScreen === "first-start")
            Qt.callLater(firstStartCard.focusFirstAction)
    }

    Connections {
        target: Session

        function onQuitRequested() {
            window.close()
        }
    }

    // A sign-in that ended with an account shows it: in Settings → Accounts until M2.
    Connections {
        target: window.signIn

        function onFinished(accountId: string) {
            if (accountId.length === 0 || window.shownScreen !== "accounts")
                return
            window.openSettings()
            settingsPopup.showAccount(accountId)
        }
    }

    Shortcut {
        sequence: "Ctrl+,"
        enabled: window.shownScreen === "accounts" && !settingsPopup.visible
        onActivated: window.openSettings()
    }

    Rectangle {
        id: frame

        objectName: "frame"
        anchors.fill: parent
        color: Theme.window
        radius: window.rounded ? Theme.radiusCard : 0
        border.width: window.frameWidth
        border.color: Theme.border

        // --- Header (44, no border on the first-start screen) ------------------------------
        Item {
            id: header

            objectName: "header"
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: window.frameWidth
            height: Theme.headerHeight

            // Empty header space: dragging moves the window, a double click maximises or
            // restores. The drag starts only after the system's drag distance, so taps and
            // double clicks still arrive.
            Item {
                id: dragArea

                objectName: "dragArea"
                anchors.fill: parent

                DragHandler {
                    id: moveHandler

                    target: null
                    onActiveChanged: if (active) window.startSystemMove()
                }

                TapHandler {
                    id: titleTapHandler

                    objectName: "titleTapHandler"
                    acceptedButtons: Qt.LeftButton
                    gesturePolicy: TapHandler.DragThreshold
                    onDoubleTapped: window.toggleMaximized()
                }
            }

            Label {
                id: headerTitle

                objectName: "headerTitle"
                anchors.centerIn: parent
                width: Theme.headerTitleWidth
                horizontalAlignment: Text.AlignHCenter
                elide: Text.ElideRight
                text: Session.appName
                textStyle: Label.Md
                tone: Label.Muted
                Accessible.role: Accessible.TitleBar
            }

            // The window buttons, right-aligned in their zone.
            Item {
                id: windowButtonsZone

                objectName: "windowButtonsZone"
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.bottom: parent.bottom
                width: Theme.windowButtonsZone

                Row {
                    id: windowButtons

                    anchors.right: parent.right
                    anchors.rightMargin: Theme.space6
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: Theme.space2

                    IconButton {
                        id: minimiseButton

                        objectName: "minimiseButton"
                        text: "Minimise"
                        iconName: "window-minimize"
                        iconSize: Theme.iconSm
                        onClicked: window.showMinimized()
                    }

                    IconButton {
                        id: maximiseButton

                        objectName: "maximiseButton"
                        text: window.visibility === Window.Maximized ? "Restore" : "Maximise"
                        iconName: window.visibility === Window.Maximized ? "window-restore"
                                                                         : "window-maximize"
                        iconSize: Theme.iconSm
                        onClicked: window.toggleMaximized()
                    }

                    IconButton {
                        id: closeButton

                        objectName: "closeButton"
                        text: "Close"
                        iconName: "window-close"
                        iconSize: Theme.iconSm
                        onClicked: window.close()
                    }
                }
            }
        }
    }

    // --- First start (DESIGN §3.3): the card, centred under the header ------------------------
    Item {
        id: firstStartPage

        objectName: "firstStartPage"
        x: window.frameWidth
        y: window.frameWidth + Theme.headerHeight
        width: window.width - 2 * window.frameWidth
        height: window.height - y - window.frameWidth
        visible: window.shownScreen === "first-start"

        SignInCard {
            id: firstStartCard

            anchors.centerIn: parent
            width: Theme.signInCardWidth
            signIn: window.signIn
            framed: true
        }
    }

    // --- Settings (DESIGN §3.9), with Accounts ------------------------------------------------
    SettingsDialog {
        id: settingsPopup

        settings: window.settings
        accounts: window.accounts
        signIn: window.signIn
    }

    // --- The toast (DESIGN §3.8) -------------------------------------------------------------
    ToastHost {
        id: toastHost

        objectName: "toastHost"
        anchors.fill: parent
        toasts: window.toasts
    }

    // --- Resize band (inside the frame; see docs/DESIGN.md §3.1) -------------------------------
    // `resizeBand` along each edge, and `resizeCorner` along each edge from every corner for
    // diagonal resizing. It wins over whatever is under it; the header's right padding keeps
    // the Close button clear of it. Maximised and full-screen windows have none.

    component ResizeGrip: Item {
        id: grip

        objectName: "resizeGrip"
        required property int edges
        required property int cursor

        visible: window.floating

        HoverHandler {
            cursorShape: grip.cursor
        }

        DragHandler {
            target: null
            onActiveChanged: if (active) window.startSystemResize(grip.edges)
        }
    }

    // Edges, between the corners.
    ResizeGrip {
        edges: Qt.TopEdge
        cursor: Qt.SizeVerCursor
        x: Theme.resizeCorner
        width: window.width - 2 * Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.BottomEdge
        cursor: Qt.SizeVerCursor
        x: Theme.resizeCorner
        y: window.height - Theme.resizeBand
        width: window.width - 2 * Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.LeftEdge
        cursor: Qt.SizeHorCursor
        y: Theme.resizeCorner
        width: Theme.resizeBand
        height: window.height - 2 * Theme.resizeCorner
    }
    ResizeGrip {
        edges: Qt.RightEdge
        cursor: Qt.SizeHorCursor
        x: window.width - Theme.resizeBand
        y: Theme.resizeCorner
        width: Theme.resizeBand
        height: window.height - 2 * Theme.resizeCorner
    }

    // Corners: two thin strips each, 16 px along both edges, so they never cover a button.
    ResizeGrip {
        edges: Qt.TopEdge | Qt.LeftEdge
        cursor: Qt.SizeFDiagCursor
        width: Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.TopEdge | Qt.LeftEdge
        cursor: Qt.SizeFDiagCursor
        y: Theme.resizeBand
        width: Theme.resizeBand
        height: Theme.resizeCorner - Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.TopEdge | Qt.RightEdge
        cursor: Qt.SizeBDiagCursor
        x: window.width - Theme.resizeCorner
        width: Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.TopEdge | Qt.RightEdge
        cursor: Qt.SizeBDiagCursor
        x: window.width - Theme.resizeBand
        y: Theme.resizeBand
        width: Theme.resizeBand
        height: Theme.resizeCorner - Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.BottomEdge | Qt.LeftEdge
        cursor: Qt.SizeBDiagCursor
        y: window.height - Theme.resizeBand
        width: Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.BottomEdge | Qt.LeftEdge
        cursor: Qt.SizeBDiagCursor
        y: window.height - Theme.resizeCorner
        width: Theme.resizeBand
        height: Theme.resizeCorner - Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.BottomEdge | Qt.RightEdge
        cursor: Qt.SizeFDiagCursor
        x: window.width - Theme.resizeCorner
        y: window.height - Theme.resizeBand
        width: Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.BottomEdge | Qt.RightEdge
        cursor: Qt.SizeFDiagCursor
        x: window.width - Theme.resizeBand
        y: window.height - Theme.resizeCorner
        width: Theme.resizeBand
        height: Theme.resizeCorner - Theme.resizeBand
    }
}
