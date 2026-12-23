import QtQuick
import MyMail

// Settings → About (DESIGN §3.21): the version with what a report needs to copy, the promise, the
// licence, the source and where to report a problem. The core (`about`, ARCHITECTURE §9.13) writes the
// version, copies and opens the pages in the browser.
SettingsPage {
    id: page

    required property var about

    // `own`: my-mail's licence instead of the first of the libraries'.
    signal licencesRequested(bool own, bool fromKeyboard)

    title: "About"

    Item {
        width: parent.width
        implicitHeight: Math.max(mark.height, words.implicitHeight, copy.height) + 2 * Theme.space6

        AppMark {
            id: mark

            anchors.verticalCenter: parent.verticalCenter
        }

        Column {
            id: words

            anchors.left: mark.right
            anchors.leftMargin: Theme.space16
            anchors.right: copy.left
            anchors.rightMargin: Theme.space12
            anchors.verticalCenter: parent.verticalCenter

            Label {
                width: parent.width
                textStyle: Label.Heading
                elide: Text.ElideRight
                text: Session.appName
            }
            Label {
                objectName: "versionText"
                width: parent.width
                textStyle: Label.Note
                tone: Label.Muted
                wrapMode: Text.Wrap
                text: page.about.versionText
            }
        }

        Button {
            id: copy

            objectName: "copyDetails"
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            size: Button.Small
            text: copied.running ? "Copied" : "Copy details"
            Accessible.description: "For a report: the version, the desktop and the last problem. Nothing about your mail."
            onClicked: {
                page.about.copyDetails()
                copied.restart()
                Accessible.announce("Copied")
            }

            Timer {
                id: copied

                interval: Theme.copiedFeedback
            }
        }
    }

    Rectangle {
        width: parent.width
        implicitHeight: promise.implicitHeight + 2 * Theme.space12
        radius: Theme.radiusCard
        color: Theme.window

        Icon {
            id: lock

            x: Theme.space14
            y: Theme.space12 + Math.round((Theme.noteLine - height) / 2)
            glyph: "lock"
            size: Theme.iconRow
            color: Theme.positive
        }

        Label {
            id: strong

            objectName: "promiseStart"
            x: promise.x
            y: promise.y
            onLineLaidOut: (line) => line.y = promise.placeOf(line)
            textStyle: Label.Note
            weight: Theme.weightSemiBold
            text: "Nothing is tracked."
        }

        // Goes on behind the strong words, as one paragraph.
        Label {
            id: promise

            objectName: "promise"
            anchors.left: lock.right
            anchors.leftMargin: Theme.space10
            anchors.right: parent.right
            anchors.rightMargin: Theme.space14
            y: Theme.space12
            textStyle: Label.Note
            tone: Label.Soft
            wrapMode: Text.Wrap
            text: "my-mail has no server and sends no statistics or crash reports. It talks to Microsoft for your mail, and to a sender's server only for pictures you allow."
            // How wide the strong words are: known after the first layout, and new with another text size.
            readonly property real indent: strong.implicitWidth + Theme.space4

            onIndentChanged: forceLayout()
            // A text whose lines are laid out by hand is told by Qt to begin somewhere else each time its size
            // changes, and has a wrong baseline: both texts put their lines here.
            function placeOf(line: var): real {
                return line.number * lineHeight + lineHeight - metrics.height
            }

            FontMetrics {
                id: metrics

                font: promise.font
            }

            onLineLaidOut: (line) => {
                line.y = placeOf(line)
                if (line.number === 0) {
                    line.x = indent
                    line.width -= indent
                }
            }
        }
    }

    Item {
        width: parent.width
        height: Theme.space6
    }

    Column {
        width: parent.width

        SettingRow {
            width: parent.width
            settingId: "licence"
            name: "Free and open source, for good"
            note: "GNU General Public License, version 3 or later"

            TextButton {
                objectName: "ownLicence"
                rightPadding: 0
                text: "Read the licence"
                onClicked: page.licencesRequested(true, visualFocus)
            }
        }

        SettingRow {
            width: parent.width
            settingId: "source"
            name: "Source code"
            note: page.about.sourceText

            TextButton {
                objectName: "openSource"
                rightPadding: 0
                iconName: "open-window"
                iconSize: Theme.iconRow
                iconLast: true
                text: "Open"
                Accessible.name: "Open the source code in the browser"
                onClicked: page.about.openSource()
            }
        }

        SettingRow {
            width: parent.width
            settingId: "report"
            name: "Report a problem"
            note: "“Copy details” above has what a report needs, and nothing about your mail."

            TextButton {
                objectName: "openReport"
                rightPadding: 0
                iconName: "open-window"
                iconSize: Theme.iconRow
                iconLast: true
                text: "Open"
                Accessible.name: "Report a problem in the browser"
                onClicked: page.about.openReport()
            }
        }

        SettingRow {
            width: parent.width
            settingId: "licences"
            name: "Made with"
            note: page.about.madeWithText
            last: true

            TextButton {
                objectName: "showLicences"
                rightPadding: 0
                text: "Show their licences"
                onClicked: page.licencesRequested(false, visualFocus)
            }
        }
    }

    Label {
        topPadding: Theme.space16
        width: parent.width
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: "my-mail doesn't look for new versions by itself. They are on the project's page."
    }
}
