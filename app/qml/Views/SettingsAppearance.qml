pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Settings → Appearance (DESIGN §3.18): the theme with small pictures of it, the accent, how close rows
// are, the size of the text, motion and whose title bar the window has. Everything applies at once, to
// this very dialog too; the core (`preferences`, ARCHITECTURE §9.13) keeps it and writes the notes.
SettingsPage {
    id: page

    required property var preferences

    title: "Appearance"

    Column {
        width: parent.width
        topPadding: Theme.space12

        Label {
            width: parent.width
            textStyle: Label.Base
            weight: Theme.weightMedium
            text: "Theme"
            Accessible.ignored: true
        }

        Label {
            objectName: "themeNote"
            width: parent.width
            textStyle: Label.Note
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: page.preferences.themeNote
        }
    }

    Item {
        width: parent.width
        implicitHeight: themes.implicitHeight + 2 * Theme.space6 + Theme.space6

        ThemeCards {
            id: themes

            objectName: "themeCards"
            y: Theme.space6
            width: parent.width
            labels: ["System", "Light", "Dark"]
            halves: ["dark light", "light", "dark"]
            currentIndex: page.preferences.theme
            onChosen: (index) => page.preferences.setTheme(index)
            Accessible.name: "Theme"
            Accessible.description: page.preferences.themeNote
        }
    }

    Column {
        width: parent.width

        SettingRow {
            width: parent.width
            settingId: "accent"
            name: "Accent colour"
            note: page.preferences.accentNote

            AccentGroup {
                objectName: "accents"
                labels: page.preferences.accentNames
                colours: page.preferences.accentColours
                currentIndex: page.preferences.accent
                onChosen: (index) => page.preferences.setAccent(index)
                Accessible.name: "Accent colour"
            }
        }

        SettingRow {
            width: parent.width
            settingId: "dark-messages"
            name: "Darken messages"
            note: "In the dark theme. Each message has a button for the colours it was sent in."

            Switch {
                objectName: "darkMessages"
                text: "Darken messages"
                on: page.preferences.darkMessages
                onToggleRequested: (on) => page.preferences.setDarkMessages(on)
            }
        }

        SettingRow {
            width: parent.width
            settingId: "density"
            name: "Density"
            note: "How close the rows of the lists are."

            OptionGroup {
                objectName: "density"
                labels: ["Comfortable", "Compact"]
                currentIndex: page.preferences.density
                onChosen: (index) => page.preferences.setDensity(index)
                Accessible.name: "Density"
            }
        }

        SettingRow {
            width: parent.width
            settingId: "text-size"
            name: "Text size"
            note: "For the whole window. Ctrl + and − change only the message."

            Stepper {
                objectName: "textSize"
                name: "Text size"
                text: page.preferences.textSizeText
                value: page.preferences.textSize
                minimumValue: page.preferences.textSmallest
                maximumValue: page.preferences.textLargest
                stepSize: page.preferences.textStep
                lessText: "Smaller text"
                moreText: "Larger text"
                canLess: page.preferences.canTextShrink
                canMore: page.preferences.canTextGrow
                onStepped: (step) => page.preferences.stepTextSize(step)
            }
        }

        SettingRow {
            width: parent.width
            settingId: "motion"
            last: !page.preferences.canUseDesktopTitleBar
            name: "Motion"
            note: "System follows your desktop's setting."

            OptionGroup {
                objectName: "motion"
                labels: ["System", "Reduced", "Full"]
                currentIndex: page.preferences.motion
                onChosen: (index) => page.preferences.setMotion(index)
                Accessible.name: "Motion"
            }
        }

        SettingRow {
            width: parent.width
            settingId: "title-bar"
            // Not where the desktop draws none (GNOME on Wayland).
            visible: page.preferences.canUseDesktopTitleBar
            name: "Use the desktop's title bar"
            note: "The window buttons move there; the header keeps the search."
            last: true

            Switch {
                objectName: "titleBar"
                text: "Use the desktop's title bar"
                on: page.preferences.desktopTitleBar
                onToggleRequested: (on) => page.preferences.setDesktopTitleBar(on)
            }
        }
    }
}
