import QtQuick
import MyMail

// The bar under the tools of a mail that is written (DESIGN §3.40): who can read it, or what has to be decided before it goes, with up
// to two buttons, or the passphrase of our key. Send moves the focus here when it stops. The core has the words
// (`DraftProtection.bar`, ARCHITECTURE §9.13).
FocusScope {
    id: bar

    // Null where nothing is known of encryption.
    required property var protection

    readonly property var shown: protection?.bar ?? null
    readonly property string words: shown?.text ?? ""
    readonly property var actions: shown?.actions ?? []
    readonly property bool asks: shown?.asks ?? false
    // Send stopped before the words were here.
    property bool wanted: false
    property bool held: false

    // What had the keyboard here is gone, or all of the bar.
    signal focusLeft()

    function takeFocus() {
        wanted = !visible
        if (!visible)
            return
        if (asks)
            form.input.forceActiveFocus(Qt.TabFocusReason)
        else
            notice.takeKeys(Qt.TabFocusReason)
        // Pressed again and again, Send says each time why it stops.
        notice.say()
    }

    onWordsChanged: {
        if (words.length === 0)
            return
        Qt.callLater(notice.say)
        if (wanted)
            Qt.callLater(takeFocus)
    }
    // The buttons of what is settled go, and the bar stays to say who can read it.
    onShownChanged: Qt.callLater(leaveWhatWent)

    function leaveWhatWent() {
        const now = Window.activeFocusItem
        if (visible && held && (!now || !now.visible || now === bar))
            focusLeft()
    }

    onActiveFocusChanged: if (visible) held = activeFocus
    onVisibleChanged: {
        if (!visible && held) {
            held = false
            Qt.callLater(focusLeft)
        }
    }

    visible: words.length > 0
    implicitHeight: visible ? column.height + line.height : 0
    height: implicitHeight

    Rectangle {
        anchors.fill: parent
        color: Theme.pane
    }

    Column {
        id: column

        width: parent.width
        bottomPadding: bar.asks ? Theme.space14 : 0

        NoticeBar {
            id: notice

            objectName: "protectionBarNotice"
            x: Theme.space4
            width: parent.width - x - Theme.space6
            height: Math.max(Theme.controlXl, implicitHeight)
            color: Theme.none
            iconName: bar.shown?.icon ?? "lock"
            iconColor: bar.shown?.tone === "warning" ? Theme.warning : Theme.muted
            message: bar.words
            actionText: bar.actions[0]?.text ?? ""
            otherText: bar.actions[1]?.text ?? ""
            dismissText: bar.shown?.dismiss ?? ""
            onActed: bar.protection.act(bar.actions[0].action)
            onOtherActed: bar.protection.act(bar.actions[1].action)
            onDismissed: bar.protection.act("dont-offer")
        }

        UnlockForm {
            id: form

            objectName: "protectionUnlock"
            visible: bar.asks
            x: notice.x + notice.wordsLeft
            width: Math.min(parent.width - x - Theme.space16, Theme.scaled(Theme.keyDialogWidth))
            piece: bar.shown?.piece ?? ""
            problem: bar.shown?.problem ?? ""
            busy: bar.shown?.busy ?? false
            onUnlockRequested: (passphrase, kept) => bar.protection.unlock(passphrase, kept)
        }
    }

    Rectangle {
        id: line

        anchors.bottom: parent.bottom
        width: parent.width
        height: Theme.borderWidth
        color: Theme.border
    }
}
