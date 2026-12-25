pragma ComponentBehavior: Bound

import QtQuick
import QtQml.Models
import MyMail

// A protected part of a message that isn't protected as a whole, in a frame of its own (DESIGN §3.39): nothing outside of it is ever
// taken for protected. What came out of it is plain text.
Rectangle {
    id: frame

    // `{ part, heading, text, quotes, links, actions, notices }`
    required property var shown
    required property real zoom
    property bool onPane: true

    readonly property string part: shown.part ?? ""
    readonly property var actions: shown.actions ?? []
    readonly property var notices: shown.notices ?? []

    signal acted(string action, bool byKeyboard)
    signal unlockRequested(string passphrase, bool kept)
    signal keyTried(int choice)
    signal linkActivated(string url)
    signal linkPointed(string url)

    objectName: "protectionFrame"
    implicitHeight: column.height + 2 * Theme.space12
    radius: Theme.radiusControl
    color: Theme.none
    border.width: Theme.borderWidth
    border.color: Theme.borderStrong

    component Rows: ListModel {
        required property var rows

        function fill() {
            clear()
            for (const row of rows)
                append(row)
        }

        onRowsChanged: fill()
        Component.onCompleted: fill()
    }

    Column {
        id: column

        x: Theme.space14
        y: Theme.space12
        width: parent.width - 2 * x
        spacing: Theme.space8

        Label {
            id: heading

            objectName: "protectionFrameHeading"
            width: parent.width
            textStyle: Label.Sm
            tone: Label.Muted
            text: frame.shown.heading ?? ""
            Accessible.role: Accessible.Heading
        }

        Button {
            id: open

            objectName: "openProtectedPart"
            visible: frame.actions.length > 0
            size: Button.Small
            text: frame.actions[0]?.text ?? ""
            onClicked: frame.acted(frame.actions[0].action, visualFocus)
            onVisibleChanged: if (!visible && focus) Qt.callLater(frame.goOn)
        }

        ProtectionNotice {
            id: notice

            width: parent.width
            boxed: false
            onPane: frame.onPane
            notice: frame.notices[0] ?? ({})
            onActed: (action, byKeyboard) => frame.acted(action, byKeyboard)
            onUnlockRequested: (passphrase, kept) => frame.unlockRequested(passphrase, kept)
            onKeyTried: (choice) => frame.keyTried(choice)
        }

        Loader {
            width: parent.width
            active: (frame.shown.text ?? "").length > 0
            visible: active
            sourceComponent: ReadingText {
                objectName: "protectedText"
                bodyText: frame.shown.text ?? ""
                quotes: Rows { rows: frame.shown.quotes ?? [] }
                links: Rows { rows: frame.shown.links ?? [] }
                zoom: frame.zoom
                onLinkActivated: (url) => frame.linkActivated(url)
                onLinkPointed: (url) => frame.linkPointed(url)
            }
        }
    }

    // The button that was pressed is gone: what came of it is read, and the keyboard goes on there.
    function goOn() {
        if (notice.visible)
            notice.forceActiveFocus(Qt.TabFocusReason)
        else
            heading.Accessible.announce((frame.shown.heading ?? "") + ". " + (frame.shown.text ?? ""))
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: heading.text
}
