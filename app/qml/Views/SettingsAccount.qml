pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// An account's own page (DESIGN §3.35), inside Settings → Accounts: its line, its rows with "Change…", and what
// works with it. The words are the core's (`AccountPage`, ARCHITECTURE §9.2).
SettingsPage {
    id: page

    required property var account

    // The core opens the card for it; `title` is what the dialog is called.
    signal cardRequested(string action, string title)

    title: account.title
    backText: "Accounts"

    Label {
        objectName: "accountLine"
        width: parent.width
        bottomPadding: Theme.space12
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: page.account.line
    }

    Column {
        width: parent.width

        Repeater {
            id: rows

            // The rows stay when what they say changes, and the keyboard stays on "Change…".
            model: page.account.rows.length

            delegate: SettingRow {
                id: row

                required property int index
                readonly property var modelData: page.account.rows[index] ?? ({ action: "", title: "", line: "" })

                objectName: "accountSetting" + index
                width: parent?.width ?? 0
                settingId: modelData.action
                name: modelData.title
                note: modelData.line
                last: index === rows.count - 1

                Button {
                    objectName: "change-" + row.modelData.action
                    visible: row.modelData.action.length > 0
                    implicitWidth: visible ? implicitContentWidth + leftPadding + rightPadding : 0
                    size: Button.Small
                    text: "Change…"
                    Accessible.name: "Change… " + row.modelData.title
                    onClicked: {
                        page.cardRequested(row.modelData.action, row.modelData.title)
                        page.account.press(row.modelData.action)
                    }
                }
            }
        }
    }

    NoticeBar {
        objectName: "accountProblem"
        width: parent.width
        visible: message.length > 0
        message: page.account.problem
    }

    Label {
        visible: page.account.problem.length > 0 && text.length > 0
        width: parent.width
        textStyle: Label.Mono
        tone: Label.Muted
        wrapMode: Text.WrapAnywhere
        text: page.account.details
    }

    SettingsHeading {
        id: heading

        visible: page.account.works.length > 0
        text: "What works with this account"
    }

    // Two columns, the first half in the first; one where there is less room.
    Grid {
        id: works

        readonly property bool narrow: width < Theme.scaled(Theme.settingWordsLeast) * 2

        objectName: "accountWorks"
        width: parent.width
        visible: page.account.works.length > 0
        topPadding: Theme.space6
        // The rows decide; there is always a column for what is left.
        columns: 16
        rows: Math.max(1, Math.ceil(page.account.works.length / (narrow ? 1 : 2)))
        flow: Grid.TopToBottom
        rowSpacing: Theme.space6
        columnSpacing: Theme.space16

        Repeater {
            model: page.account.works

            delegate: Item {
                id: work

                required property int index
                required property var modelData

                objectName: "works" + index
                width: works.narrow ? works.width : Math.floor((works.width - works.columnSpacing) / 2)
                implicitHeight: words.implicitHeight

                Icon {
                    y: Math.round((Theme.noteLine - height) / 2)
                    glyph: work.modelData.works ? "check" : "minus"
                    color: work.modelData.works ? Theme.positive : Theme.muted
                }
                Label {
                    id: words

                    x: Theme.icon + Theme.space8
                    width: parent.width - x
                    textStyle: Label.Note
                    tone: work.modelData.works ? Label.Normal : Label.Muted
                    wrapMode: Text.Wrap
                    text: work.modelData.text
                    Accessible.ignored: true
                }

                Accessible.role: Accessible.ListItem
                Accessible.name: modelData.text + ", " + (modelData.works ? "yes" : "no")
            }
        }

        Accessible.role: Accessible.List
        Accessible.name: heading.text
    }

    Label {
        width: parent.width
        topPadding: Theme.space8
        visible: page.account.works.some(one => !one.works)
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: "What isn't there is what the server doesn't offer. my-mail leaves those parts out for this account."
    }
}
