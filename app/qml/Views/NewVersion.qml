import QtQuick
import MyMail

// The row about new versions in Settings → About (DESIGN §3.47): how old this one is, a button that has GitHub asked,
// and what came of it. The core writes the words (`About`) and asks nobody before the button is pressed.
Item {
    id: version

    required property var about

    readonly property bool asking: about.askText.length === 0
    readonly property bool news: about.newsSign === "news"
    readonly property int aside: sign.visible ? sign.width + Theme.space10 : 0
    readonly property int inset: news ? Theme.space14 : 0

    implicitHeight: row.implicitHeight

    Rectangle {
        objectName: "newsBox"
        anchors.fill: parent
        visible: version.news
        radius: Theme.radiusCard
        color: Theme.window
        border.width: Theme.borderWidth
        border.color: Theme.border
    }

    Icon {
        id: sign

        objectName: "newsSign"
        visible: version.about.newsSign.length > 0
        x: version.inset
        anchors.verticalCenter: parent.verticalCenter
        glyph: version.news ? "new-version" : version.about.newsSign === "good" ? "check" : "warning"
        color: version.news ? Theme.accent : version.about.newsSign === "good" ? Theme.positive : Theme.warning
    }

    SettingRow {
        id: row

        x: version.inset + version.aside
        width: parent.width - x - version.inset
        settingId: "version"
        ruled: !version.news
        noteStyle: Label.Sm
        name: version.about.newsTitle
        note: version.about.newsText

        FocusScope {
            implicitWidth: ask.implicitWidth + (open.visible ? open.implicitWidth + buttons.spacing : 0)
            implicitHeight: buttons.implicitHeight

            Flow {
                id: buttons

                width: parent.width
                spacing: Theme.space8

                Button {
                    id: open

                    objectName: "openNewest"
                    visible: version.about.pageText.length > 0
                    size: Button.Compact
                    variant: version.news ? Button.Primary : Button.Secondary
                    text: version.about.pageText
                    Accessible.description: "In the browser"
                    onClicked: version.about.openNewest()
                }

                // The same button asks and gives up, so that the keyboard stays on it.
                Button {
                    id: ask

                    // The palette and the main menu lead to this one.
                    focus: true
                    objectName: "askNewest"
                    size: Button.Compact
                    variant: version.about.urgent ? Button.Primary : Button.Secondary
                    text: version.asking ? "Cancel" : version.about.askText
                    shortcut: version.asking ? "Esc" : ""
                    onClicked: {
                        if (version.asking) {
                            version.about.cancel()
                            return
                        }
                        forceActiveFocus(Qt.MouseFocusReason)
                        version.about.ask()
                    }
                    Keys.onEscapePressed: (event) => {
                        event.accepted = version.asking
                        if (version.asking)
                            version.about.cancel()
                    }
                }
            }
        }
    }

    Connections {
        target: version.about

        function onAnnouncement(text: string) {
            version.Accessible.announce(text)
        }
    }

    // Settings that are closed keep their page: what counts is whether it is seen.
    property bool seen: false
    function look(now: bool) {
        if (now === seen)
            return
        seen = now
        if (now)
            about.enter()
        else
            about.leave()
    }
    onVisibleChanged: look(visible)
    Component.onCompleted: look(visible)
    Component.onDestruction: look(false)

    Accessible.role: Accessible.Grouping
    Accessible.name: "New versions"
}
