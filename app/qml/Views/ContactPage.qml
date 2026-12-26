pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// A person, a group, somebody one wrote to or somebody of the company's directory (DESIGN §3.37). Everything here is the core's
// (`details`): what isn't offered doesn't exist. In a narrow window it stands in the list's place, with the way back.
FocusScope {
    id: page

    // The core's `ContactDetails`.
    required property var details
    property bool narrow: false
    property string placeName

    signal backRequested(int reason)
    signal announced(string text)

    // What has to be said, by its name: one that goes leaves its place to the next, which was heard already. For another person all of it is
    // news.
    property var heard: ({})
    readonly property var standing: details.notices
    readonly property string whose: details.what + " " + details.name
    onStandingChanged: Qt.callLater(page.sayNotices)
    onWhoseChanged: {
        heard = ({})
        Qt.callLater(page.sayNotices)
    }
    onVisibleChanged: {
        heard = ({})
        Qt.callLater(page.sayNotices)
    }
    Component.onCompleted: Qt.callLater(page.sayNotices)
    function sayNotices() {
        if (!visible)
            return
        const now = {}
        for (const notice of standing) {
            const words = [notice.title ?? "", notice.text ?? ""].filter(part => part.length > 0).join(" ")
            now[notice.id] = words
            if (words.length === 0 || heard[notice.id] === words)
                continue
            Accessible.announce(words)
            announced(words)
        }
        heard = now
    }

    readonly property bool shown: !["none", "gone"].includes(details.what)
    readonly property bool isGroup: details.what === "group"
    // Where "Groups…" and "Add people…" open: the button that asked.
    property Item lastButton: null
    property bool lastByKeyboard: false

    // What had the keyboard is hidden or has gone with the person, and it stands on nothing (Qt leaves it there); `byKeyboard`: it had the
    // ring.
    readonly property Item focusItem: Window.activeFocusItem
    readonly property bool keysLost: visible && activeFocus && ([page, bar].includes(focusItem) || !(focusItem?.visible ?? true))
    property bool byKeyboard: false
    onFocusItemChanged: {
        const now = activeFocus ? focusItem as T.Control : null
        if (now)
            byKeyboard = now.visualFocus
    }

    function focusPage(reason: int) {
        const target = (bar.visible ? bar.stop ?? actions.first : actions.first) as T.Control
        if (!target)
            return
        target.forceActiveFocus(reason)
        // It may have had it from the moment the page was shown, for another reason.
        target.focusReason = reason
    }
    function act(id: string, button: Item, byKeyboard: bool) {
        lastButton = button
        lastByKeyboard = byKeyboard
        if (id === "more") {
            details.openMenu("more")
            menu.show(details.menu, button, null, byKeyboard, true)
        } else {
            details.act(id)
        }
    }

    // Where a panel opens: at the button that asked, or at the page.
    function personPlace(): Item {
        return lastButton && lastButton.visible ? lastButton : bar
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.pane
    }

    ContactToolbar {
        id: bar

        objectName: "contactToolbar"
        width: parent.width
        height: implicitHeight
        visible: page.shown || page.narrow
        entries: page.shown ? page.details.toolbar : []
        narrow: page.narrow
        placeName: page.placeName
        onChosen: (id, button, byKeyboard) => page.act(id, button, byKeyboard)
        onBackRequested: (reason) => page.backRequested(reason)
    }
    ActionsMenu {
        id: menu

        objectName: "contactMenu"
        name: "More"
        onChosen: (command) => page.details.runMenu(command)
    }

    ScrollPage {
        id: body

        objectName: "contactPageBody"
        visible: page.shown
        anchors.top: bar.bottom
        anchors.bottom: parent.bottom
        width: parent.width
        followed: column
        contentHeight: column.height + 2 * column.y

        // Another person begins at the top.
        readonly property string whose: page.details.spokenName
        onWhoseChanged: contentY = 0

        Column {
            id: column

            x: page.narrow ? Theme.space20 : Theme.space28
            y: page.narrow ? Theme.space18 : Theme.space24
            width: parent.width - 2 * x
            spacing: Theme.space18

            // --- Who it is ---
            Item {
                width: parent.width
                implicitHeight: Math.max(face.height, heading.height)

                ContactFace {
                    id: face

                    objectName: "contactPicture"
                    anchors.verticalCenter: parent.verticalCenter
                    size: page.narrow ? Theme.personCardAvatar : Theme.contactAvatar
                    textSize: page.narrow ? Theme.textHeading : Theme.contactInitials
                    group: page.isGroup
                    initials: group ? "" : page.details.initials
                    glyphSize: page.narrow ? Theme.iconLg : Theme.iconEmpty
                }
                Column {
                    id: heading

                    anchors.left: face.right
                    anchors.leftMargin: page.narrow ? Theme.space14 : Theme.space18
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter

                    Item {
                        width: parent.width
                        implicitHeight: Math.max(nameText.height, star.visible ? star.height : 0)

                        AnyScriptLabel {
                            id: nameText

                            objectName: "contactPageName"
                            width: Math.min(Math.ceil(implicitWidth), parent.width - (star.visible ? star.width + Theme.space8 : 0))
                            anchors.verticalCenter: parent.verticalCenter
                            horizontalAlignment: Text.AlignLeft
                            textStyle: page.narrow ? Label.Title : Label.TitleLg
                            text: page.details.name
                            wrapMode: Text.Wrap
                            Accessible.role: Accessible.Heading
                            Accessible.name: page.details.spokenName
                        }
                        ContactStar {
                            id: star

                            objectName: "contactPageStar"
                            anchors.left: nameText.right
                            anchors.leftMargin: Theme.space8
                            anchors.verticalCenter: parent.verticalCenter
                            favourite: page.details.favourite
                            starText: page.details.starText
                            starTip: page.details.starTip
                            onClicked: page.details.toggleFavourite()
                        }
                    }
                    AnyScriptLabel {
                        objectName: "contactSubtitle"
                        visible: text.length > 0
                        width: parent.width
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Md
                        tone: Label.Muted
                        text: page.details.subtitle
                        wrapMode: Text.Wrap
                    }
                }
            }

            CalendarActions {
                id: actions

                objectName: "contactActions"
                visible: page.details.actions.length > 0
                width: parent.width
                size: page.narrow ? Button.Small : Button.Regular
                actions: page.details.actions
                onChosen: (id, button, byKeyboard) => page.act(id, button, byKeyboard)
            }

            // --- What has to be said ---
            Repeater {
                // By their number: each keeps its button, whatever else changes.
                model: page.details.notices.length

                CalendarNotice {
                    required property int index
                    readonly property var shown: page.details.notices[index] ?? ({ id: "" })

                    objectName: "contactNotice-" + shown.id
                    width: column.width
                    notice: shown
                    speaks: false
                    onPane: true
                    onChosen: (id) => page.details.noticeActed(shown.id, id)
                }
            }

            ContactFacts {
                objectName: "contactFacts"
                visible: page.details.fields.length > 0
                width: parent.width
                details: page.details
                narrow: page.narrow
            }

            // An address book one can only read.
            Item {
                objectName: "contactLock"
                visible: page.details.locked && lockWords.text.length > 0
                width: parent.width
                implicitHeight: lockWords.height

                Icon {
                    y: Math.round((Theme.textBaseLine - height) / 2)
                    glyph: "lock"
                }
                AnyScriptLabel {
                    id: lockWords

                    x: Theme.icon + Theme.space10
                    width: parent.width - x
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Base
                    tone: Label.Muted
                    text: page.details.lockText
                    wrapMode: Text.Wrap
                }
            }

            ContactLately {
                objectName: "contactLately"
                width: parent.width
                details: page.details
            }

            // --- Where they are kept ---
            Flow {
                visible: page.details.foot.length > 0
                width: parent.width
                spacing: Theme.space8

                AnyScriptLabel {
                    objectName: "contactFoot"
                    width: Math.min(Math.ceil(implicitWidth), parent.width)
                    height: Math.max(implicitHeight, Theme.space24)
                    verticalAlignment: Text.AlignVCenter
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Sm
                    tone: Label.Muted
                    text: page.details.foot
                    wrapMode: Text.Wrap
                }
                LinkButton {
                    objectName: "contactSeparate"
                    visible: text.length > 0
                    small: true
                    text: page.details.footAction
                    onClicked: page.details.separate()
                }
            }
        }
    }

    Connections {
        target: page.details

        function onAnnouncement(text: string) {
            if (page.visible)
                page.Accessible.announce(text)
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: isGroup ? "Group" : "Contact"
}
