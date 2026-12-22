import QtQuick
import QtQuick.Templates as T
import MyMail

// The writing window (DESIGN §3.2): the same frame as the main window's, the subject in its title
// bar, and the writing view. Closing it keeps the draft and asks nothing, unless the core cannot keep
// it anywhere: then it stays open and says what would be lost.
T.ApplicationWindow {
    id: window

    required property ComposeParts parts
    readonly property var draft: parts.draft
    readonly property bool floating: Session.ownTitleBar && visibility !== Window.Maximized && visibility !== Window.FullScreen
    readonly property bool rounded: floating && Session.compositing
    readonly property int frameWidth: floating ? Theme.borderWidth : 0
    readonly property alias view: writing
    readonly property alias question: unsaved
    // The core has let the draft go, or the user has: the window may close.
    property bool released: false

    signal signaturesRequested()

    // The core saves the draft and takes it from the open windows, which closes this one.
    function closeDraft() {
        writing.settle()
        draft.close()
    }

    // my-mail quits: the core keeps the draft as it is now, and asks nothing any more.
    function closeForQuit() {
        writing.settle()
        released = true
        close()
    }

    // Where the keyboard focus goes, for the debug log, as the main window says it.
    onActiveFocusItemChanged: {
        const item = window.activeFocusItem
        Session.focusMoved(item ? item.objectName : "",
                           item ? item.toString().replace(/[_(].*$/, "") : "")
    }

    width: Theme.composeWidth
    height: Theme.composeHeight
    minimumWidth: Theme.composeMinWidth
    minimumHeight: Theme.composeMinHeight
    title: draft.subject.length > 0 ? draft.subject : "New message"
    // With the desktop's title bar the desktop draws the frame, the subject and the buttons.
    flags: Session.ownTitleBar ? Qt.Window | Qt.FramelessWindowHint : Qt.Window
    color: Theme.none
    font.family: Theme.fontFamily
    font.pixelSize: Theme.textMd

    onClosing: (close) => {
        if (released)
            return
        close.accepted = false
        closeDraft()
    }
    Component.onCompleted: writing.focusStart()

    Rectangle {
        anchors.fill: parent
        color: Theme.window
        radius: window.rounded ? Theme.radiusCard : 0
        border.width: window.frameWidth
        border.color: Theme.border
    }

    FocusScope {
        anchors.fill: parent
        anchors.margins: window.frameWidth
        focus: true

        ComposeView {
            id: writing

            objectName: "composeView"
            anchors.fill: parent
            anchors.topMargin: Session.ownTitleBar ? Theme.headerHeight : 0
            focus: true
            parts: window.parts
            onSignaturesRequested: window.signaturesRequested()
        }

        Item {
            id: header

            visible: Session.ownTitleBar
            anchors.left: parent.left
            anchors.right: parent.right
            height: Theme.headerHeight

            WindowDragArea {
                anchors.fill: parent
                hostWindow: window
                onDoubleTapped: buttons.toggleMaximized()
            }

            AnyScriptLabel {
                objectName: "windowTitle"
                anchors.fill: parent
                anchors.leftMargin: Theme.titleButtonsZone + Theme.space12
                anchors.rightMargin: Theme.titleButtonsZone + Theme.space12
                horizontalAlignment: Text.AlignHCenter
                textStyle: Label.Md
                tone: Label.Soft
                text: window.title
                elide: Text.ElideRight
                Accessible.role: Accessible.TitleBar
            }

            WindowButtons {
                id: buttons

                anchors.right: parent.right
                anchors.rightMargin: Theme.space6
                anchors.verticalCenter: parent.verticalCenter
                hostWindow: window
                closeText: "Close and keep the draft"
            }

            Rectangle {
                width: parent.width
                height: Theme.borderWidth
                anchors.bottom: parent.bottom
                color: Theme.border
            }
        }
    }

    WindowResizeBand {
        anchors.fill: parent
        hostWindow: window
        visible: window.floating
    }

    ConfirmDialog {
        id: unsaved

        objectName: "unsavedDialog"
        title: "This draft isn't saved"
        message: window.draft.closeQuestion
        actionText: "Close and lose it"
        cancelText: "Keep writing"
        cancelPrimary: true
        // The dialog follows the core; only an answer ends it.
        visible: window.draft.closeQuestion.length > 0
        onConfirmed: window.draft.answerClose(true)
        onClosed: {
            if (window.draft.closeQuestion.length > 0)
                window.draft.answerClose(false)
        }
    }

    Shortcut {
        sequence: "Ctrl+W"
        onActivated: window.closeDraft()
    }
}
