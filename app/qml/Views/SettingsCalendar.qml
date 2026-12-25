pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Settings → Calendar (DESIGN §3.31): the week, the hours, a second time zone and what a new event begins with. Everything applies
// at once; the core (`CalendarSettings`, ARCHITECTURE §9.14) keeps it and knows what the desktop and the mailbox say.
SettingsPage {
    id: page

    required property var settings
    // Finds the second time zone, `CalendarZones`.
    required property var zones

    title: "Calendar"

    Component.onCompleted: settings.open()
    Component.onDestruction: settings.close()

    component Choice: DropDown {
        small: true
        menuWidth: Theme.scaled(Theme.settingMenuWide)
        implicitWidth: Theme.scaled(Theme.settingChoiceWidth)
    }

    SettingsHeading {
        gap: Theme.space10
        text: "The week"
    }

    Column {
        width: parent.width

        SettingRow {
            width: parent.width
            settingId: "week-start"
            name: "Week starts on"

            Choice {
                objectName: "weekStart"
                name: "Week starts on"
                choices: page.settings.weekStarts
                currentIndex: page.settings.weekStart
                onChosen: (index) => page.settings.setWeekStart(index)
            }
        }
        SettingRow {
            width: parent.width
            settingId: "working-days"
            name: "Working days"
            note: "Work week shows these."

            // The row sets its width: where seven don't fit beside each other, they wrap.
            Item {
                implicitWidth: 7 * Theme.control + 6 * dayFlow.spacing
                height: dayFlow.height

                Flow {
                    id: dayFlow

                    objectName: "workingDays"
                    width: parent.width
                    spacing: Theme.space4
                    Accessible.role: Accessible.Grouping
                    Accessible.name: "Working days"

                    Repeater {
                        // Their number: a day that is pressed stays the same item and keeps the keyboard.
                        model: page.settings.days.length

                        DayToggle {
                            required property int index
                            readonly property var day: page.settings.days[index]

                            objectName: "workingDay" + index
                            letter: day.letter
                            name: day.name
                            current: day.on
                            onClicked: page.settings.toggleDay(index)
                        }
                    }
                }
            }
        }
        SettingRow {
            width: parent.width
            settingId: "working-hours"
            name: "Working hours"
            note: "The lighter part of the day; suggested times stay inside."
                  + (page.settings.mailboxText.length > 0 ? "\n" + page.settings.mailboxText : "")
            warning: page.settings.hoursProblem

            Row {
                spacing: Theme.space8

                TimeField {
                    objectName: "hoursFrom"
                    value: page.settings.fromText
                    invalid: page.settings.hoursProblem.length > 0
                    problem: page.settings.hoursProblem
                    onTyped: (text) => page.settings.setFrom(text)
                    Accessible.name: "Working hours from"
                }
                Label {
                    anchors.verticalCenter: parent.verticalCenter
                    tone: Label.Muted
                    text: "–"
                    Accessible.ignored: true
                }
                TimeField {
                    objectName: "hoursUntil"
                    value: page.settings.untilText
                    invalid: page.settings.hoursProblem.length > 0
                    problem: page.settings.hoursProblem
                    onTyped: (text) => page.settings.setUntil(text)
                    Accessible.name: "Working hours until"
                }
            }
        }
        SettingRow {
            width: parent.width
            settingId: "week-numbers"
            name: "Week numbers"

            Switch {
                objectName: "weekNumbers"
                text: "Week numbers"
                on: page.settings.weekNumbers
                onToggleRequested: (on) => page.settings.setWeekNumbers(on)
            }
        }
        SettingRow {
            width: parent.width
            settingId: "second-zone"
            name: "Second time zone"
            note: "A second column of hours beside yours."
            last: true

            SelectButton {
                id: zone

                objectName: "secondZone"
                small: true
                implicitWidth: Theme.scaled(Theme.settingChoiceWidth)
                text: page.settings.zoneText
                spokenName: "Second time zone: " + text
                open: zonePanel.visible
                onClicked: zonePanel.show(zone, visualFocus)
            }
        }
    }

    SettingsHeading {
        text: "New events"
    }

    Column {
        width: parent.width

        SettingRow {
            width: parent.width
            settingId: "new-events"
            name: "New events go to"

            Choice {
                objectName: "newEvents"
                name: "New events go to"
                choices: page.settings.calendars
                currentIndex: page.settings.calendar
                onChosen: (index) => page.settings.setCalendar(index)
            }
        }
        SettingRow {
            width: parent.width
            settingId: "reminder"
            name: "Remind me"
            note: "For new events. The calendar's own reminders stay."

            Choice {
                objectName: "newReminder"
                name: "Remind me"
                choices: page.settings.reminders
                currentIndex: page.settings.reminder
                onChosen: (index) => page.settings.setReminder(index)
            }
        }
        SettingRow {
            width: parent.width
            settingId: "online"
            name: "Online meeting"
            note: "Added when people are invited, where the account has one."
            last: true

            Switch {
                objectName: "newOnline"
                text: "Online meeting"
                note: "Added when people are invited, where the account has one."
                on: page.settings.online
                onToggleRequested: (on) => page.settings.setOnline(on)
            }
        }
    }

    RepliesZonePicker {
        id: zonePanel

        objectName: "settingsZonePanel"
        name: "Second time zone"
        zones: page.zones
    }
}
