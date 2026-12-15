pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import MyMail

// Settings (DESIGN §3.9): the dialog frame, the section navigation on the left and the selected
// section on the right. The sections and the one shown are the core's (`Settings`,
// ARCHITECTURE §9.2), so it reopens at the section last shown; only the sections the core
// offers are listed. Changes apply at once: there is no Save and no Cancel.
//
// Keys: Esc, the Close button or Ctrl+, close it. The navigation is one Tab stop: Up/Down change
// the section at once, Home/End go to the first and last. Tab cycles navigation → the section's
// controls → Close and never leaves the dialog. It opens with the focus on the selected section
// and gives the focus back to what had it.
Dialog {
    id: dialog

    required property var settings
    required property var accounts
    required property var signIn
    readonly property alias navigation: navControl
    readonly property alias signInDialog: signInPopup
    readonly property AccountsPage accountsPage: accountsLoader.item as AccountsPage

    title: "Settings"
    preferredWidth: Theme.settingsWidth
    preferredHeight: Theme.settingsHeight
    initialFocusItem: navControl

    // The account to show once the sign-in dialog has given the focus back.
    property string pendingAccount

    // Shows the account in Accounts (ARCHITECTURE §9.2: `SignIn.finished`); until the main window
    // exists (M2), this is where an added account is shown.
    function showAccount(accountId: string) {
        const accountsIndex = dialog.settings.sections.indexOf("Accounts")
        if (accountsIndex >= 0)
            showSection(accountsIndex)
        // Still opening (its own first focus would come after), or under the sign-in dialog:
        // shown once that is over.
        if (signInPopup.visible || !dialog.opened) {
            pendingAccount = accountId
            return
        }
        const page = dialog.accountsPage
        if (page)
            page.showAccount(accountId, dialog.keyboardFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }

    onOpened: Qt.callLater(dialog.showPendingAccount)

    function showPendingAccount() {
        const accountId = dialog.pendingAccount
        dialog.pendingAccount = ""
        if (accountId.length > 0 && dialog.opened)
            dialog.showAccount(accountId)
    }

    function showSection(index: int) {
        if (index < 0 || index >= navList.count || index === dialog.settings.section)
            return
        dialog.settings.showSection(index)
        dialog.contentItem.Accessible.announce(dialog.settings.sections[index])
    }

    Shortcut {
        sequence: "Ctrl+,"
        enabled: dialog.opened
        onActivated: dialog.close()
    }

    contentItem: FocusScope {
        implicitWidth: Theme.settingsWidth
        implicitHeight: Theme.settingsHeight - Theme.dialogHeaderHeight

        RowLayout {
            anchors.fill: parent
            spacing: 0

            Rectangle {
                Layout.fillHeight: true
                Layout.preferredWidth: Theme.settingsNavWidth
                color: Theme.none

                // The navigation is one Tab stop: this control takes the focus and the keys.
                T.Control {
                    id: navControl

                    objectName: "settingsNavigation"
                    anchors.fill: parent
                    topPadding: Theme.space12
                    bottomPadding: Theme.space12
                    leftPadding: Theme.space10
                    rightPadding: Theme.space10 + Theme.borderWidth
                    focusPolicy: Qt.StrongFocus
                    focus: true

                    contentItem: ListView {
                        id: navList

                        model: dialog.settings.sections
                        currentIndex: dialog.settings.section
                        spacing: Theme.space2
                        interactive: false
                        keyNavigationEnabled: false

                        delegate: NavigationItem {}
                    }

                    Keys.onPressed: (event) => {
                        if (event.key === Qt.Key_Up)
                            dialog.showSection(navList.currentIndex - 1)
                        else if (event.key === Qt.Key_Down)
                            dialog.showSection(navList.currentIndex + 1)
                        else if (event.key === Qt.Key_Home)
                            dialog.showSection(0)
                        else if (event.key === Qt.Key_End)
                            dialog.showSection(navList.count - 1)
                        else
                            return
                        event.accepted = true
                    }

                    Accessible.role: Accessible.PageTabList
                    Accessible.name: "Settings sections"
                }

                Rectangle {
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.bottom: parent.bottom
                    width: Theme.borderWidth
                    color: Theme.border
                }
            }

            ColumnLayout {
                objectName: "settingsPage"
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.topMargin: Theme.settingsContentPaddingTop
                Layout.bottomMargin: Theme.settingsContentPaddingBottom
                Layout.leftMargin: Theme.settingsContentPaddingLeft
                Layout.rightMargin: Theme.settingsContentPaddingRight
                spacing: Theme.space6

                Label {
                    objectName: "sectionTitle"
                    Layout.fillWidth: true
                    textStyle: Label.Title
                    text: dialog.settings.sections[dialog.settings.section] ?? ""
                    Accessible.role: Accessible.Heading
                }

                Loader {
                    id: accountsLoader

                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    active: dialog.settings.sections[dialog.settings.section] === "Accounts"
                    sourceComponent: AccountsPage {
                        accounts: dialog.accounts
                        signIn: dialog.signIn
                        onSignInRequested: (newAccount) => {
                            signInPopup.title = newAccount ? "Add an account" : "Sign in again"
                            if (dialog.keyboardFocus)
                                signInPopup.openFromKeyboard()
                            else
                                signInPopup.openFromPointer()
                        }
                    }
                }

                Item {
                    Layout.fillHeight: true
                    visible: !accountsLoader.active
                }

                Accessible.role: Accessible.PageTab
                Accessible.name: dialog.settings.sections[dialog.settings.section] ?? ""
            }
        }
    }

    // The sign-in card over Settings, for Add an account and Sign in again.
    SignInDialog {
        id: signInPopup

        signIn: dialog.signIn
        onClosed: {
            dialog.showPendingAccount()
        }
    }

    component NavigationItem: Rectangle {
        id: item

        required property int index
        required property string modelData
        readonly property bool selected: ListView.isCurrentItem

        width: ListView.view.width
        implicitHeight: Theme.control
        radius: Theme.radiusControl
        color: selected ? Theme.selection : Theme.none

        Rectangle {
            anchors.fill: parent
            radius: parent.radius
            color: !item.selected && itemHover.hovered ? Theme.hover : Theme.none
        }

        // The selection bar at the leading edge, inside the item.
        Rectangle {
            visible: item.selected
            anchors.left: parent.left
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            width: Theme.selectionBar
            radius: Theme.selectionBar / 2
            color: Theme.accent
        }

        Label {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.leftMargin: Theme.space10
            anchors.rightMargin: Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Base
            tone: item.selected ? Label.Normal : Label.Soft
            text: item.modelData
            elide: Text.ElideRight
            Accessible.ignored: true
        }

        FocusRing {
            shown: item.selected && navControl.visualFocus
            inside: true
            targetRadius: Theme.radiusControl
        }

        HoverHandler {
            id: itemHover
        }

        TapHandler {
            onTapped: {
                dialog.showSection(item.index)
                navControl.forceActiveFocus(Qt.MouseFocusReason)
                // Already focused, the control keeps its old reason; a click never shows the ring.
                navControl.focusReason = Qt.MouseFocusReason
            }
        }

        Accessible.role: Accessible.PageTab
        Accessible.name: modelData
        Accessible.selected: selected
        Accessible.selectable: true
    }
}
