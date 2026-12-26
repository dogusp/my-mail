import QtQuick
import QtTest
import MyMail

// The rows of what the window is about (DESIGN §2.1, "Two selections"): messages, results, the Outbox,
// the agenda. Chosen in the window in front, everything on them is `accentOn` on `accentFill`; with another
// window in front it is `text` and `textSoft` on `selectionInactive`. Measured, not only named.
TestCase {
    id: testCase

    name: "ContentRows"
    when: windowShown
    width: 420
    height: 160
    visible: true

    function cleanup() {
        Session.reset()
    }

    component Host: Item {
        width: testCase.width
        height: testCase.height
    }

    Component {
        id: messageRow

        MessageRow {
            width: 400
            index: 0; loaded: true; section: ""; sectionStart: false; child: false; unread: true; selected: true
            sender: "Priya Raman"; initials: "PR"; time: "09:58"; subject: "Quarterly plan"; preview: "The numbers"
            draft: true; hereText: "On this computer"; locked: false; sealed: false; conversationCount: 3; expanded: false; importance: true
            invitation: true; attachments: true; flagged: true; spokenName: "Priya"; checked: false
            category: "Travel"; categoryColour: "blue"; categoryOthers: 2; dueText: "Due today"; overdue: true
            moreText: "Show 29 more"; moreCurrent: true; listFocused: true; focusShown: true
            quickActions: () => [{ command: "archive", text: "Archive", keys: "", icon: "archive", on: false },
                                 { command: "toggle-flag", text: "Flag", keys: "", icon: "flag", on: true }]
        }
    }

    Component {
        id: resultRow

        SearchRow {
            width: 400
            index: 0; kind: "message"; loaded: true; heading: ""; sender: "Priya Raman"; senderMarks: "0+5"
            initials: "PR"; address: ""; addressMarks: ""; action: ""; when: "Mon · Inbox"; subject: "Quarterly plan"
            subjectMarks: "10+4"; preview: "The plan"; previewMarks: "4+4"; unread: true; selected: true; draft: true
            hereText: "On this computer"; locked: false; sealed: false; conversationCount: 3; importance: true; invitation: true; attachments: true
            flagged: true; spokenName: "Priya"; focusShown: true
        }
    }

    Component {
        id: personRow

        SearchRow {
            width: 400
            index: 0; kind: "person"; loaded: true; heading: ""; sender: "Priya Raman"; senderMarks: "0+5"
            initials: "PR"; address: "priya@example.com"; addressMarks: "0+5"; action: "Mail from Priya"; when: ""
            subject: ""; subjectMarks: ""; preview: ""; previewMarks: ""; unread: false; selected: true; draft: false
            hereText: ""; locked: false; sealed: false; conversationCount: 0; importance: false; invitation: false; attachments: false
            flagged: false; spokenName: "Priya"; focusShown: true
        }
    }

    Component {
        id: outboxRow

        OutboxRow {
            width: 400
            index: 0; section: ""; person: "Priya Raman"; initials: "PR"; subject: "Quarterly plan"; time: "09:58"
            kind: "failed"; stateText: "Microsoft didn't take it"; spokenName: "Priya"; selected: true; focusShown: true
        }
    }

    Component {
        id: meetingRow

        AgendaRow {
            width: 400
            index: 1; kind: "event"; title: "Stand-up"; start: "09:00"; end: "09:15"; place: "Room 4"; online: true
            overlap: "Overlaps with Design"; past: false; joinable: true; current: true; groupEnd: false
            spokenName: "Stand-up"; focusShown: true; model: ({ shape: "circle", colour: "green" })
        }
    }

    Component {
        id: allDayRow

        AgendaRow {
            width: 400
            index: 1; kind: "all-day"; title: "Offsite"; start: "All day"; end: ""; place: ""; online: false
            overlap: ""; past: false; joinable: false; current: true; groupEnd: false; spokenName: "Offsite"
            focusShown: true; model: ({})
        }
    }

    function luminance(c: color): real {
        const part = (value) => value <= 0.04045 ? value / 12.92 : Math.pow((value + 0.055) / 1.055, 2.4)
        return 0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
    }

    function contrast(one: color, other: color): real {
        const both = [luminance(one), luminance(other)]
        return (Math.max(...both) + 0.05) / (Math.min(...both) + 0.05)
    }

    // Every word, icon, dot and ring that shows, with what it stands on.
    function marks(item: Item, ground: color, found: var): var {
        for (const child of item.children) {
            if (!child.visible || child.width <= 0)
                continue
            let under = ground
            if (child.glyph !== undefined) {
                if (child.glyph.length > 0)
                    found.push({ what: "icon " + child.glyph, ink: String(child.color), ground: String(ground), least: 3 })
                continue
            }
            if (child.objectName === "focusRing")
                found.push({ what: "focus ring", ink: String(child.border.color), ground: String(ground), least: 3 })
            else if (/[dD]ot$/.test(child.objectName))
                found.push({ what: "dot", ink: String(child.color), ground: String(ground), least: 3 })
            else if (child.text !== undefined && child.contentWidth !== undefined && child.text.length > 0)
                found.push({ what: "text " + child.text, ink: String(child.color), ground: String(ground), least: 4.5 })
            else if (child.color !== undefined && child.color.a === 1 && child.border !== undefined)
                under = child.color
            marks(child, child.background && child.background.color.a === 1 ? child.background.color : under, found)
        }
        return found
    }

    function test_a_chosen_row_data() {
        const rows = []
        for (const kind of [["message", messageRow], ["result", resultRow], ["person", personRow],
                            ["outbox", outboxRow], ["meeting", meetingRow], ["all day", allDayRow]]) {
            for (const dark of [false, true]) {
                for (const front of [true, false])
                    rows.push({ tag: kind[0] + (dark ? ", dark" : ", light") + (front ? ", in front" : ", behind"),
                                component: kind[1], dark: dark, front: front })
            }
        }
        return rows
    }

    function test_a_chosen_row(data) {
        Session.dark = data.dark
        const row = createTemporaryObject(data.component, testCase, { windowActive: data.front })
        waitForRendering(row)
        const fill = data.front ? Theme.accentFill : Theme.selectionInactive
        const names = ["rowSelection", "resultSelection", "outboxSelection", "contactSelection", "agendaSelection", "agendaBar"]
        const shape = names.map(name => findChild(row, name)).find(item => item)
        verify(Qt.colorEqual(shape.color, fill))
        // The line under a message stands on its own fill, which is the same.
        const found = marks(row, fill, [])
        verify(found.length >= 3, JSON.stringify(found))
        for (const mark of found) {
            // The words "All day" stand beside the bar, on the list.
            if (mark.what === "text All day")
                continue
            verify(contrast(mark.ink, mark.ground) >= mark.least, JSON.stringify(mark))
            if (data.front && Qt.colorEqual(mark.ground, fill))
                verify(Qt.colorEqual(mark.ink, Theme.accentOn), JSON.stringify(mark))
        }
        // The picture stays as it is, with its letters in `text`.
        const picture = findChild(row, "rowAvatar") ?? findChild(row, "resultAvatar")
        if (picture && data.front) {
            verify(Qt.colorEqual(picture.color, Theme.avatar))
            verify(Qt.colorEqual(picture.textColor, Theme.text))
        }
    }

    function test_the_actions_under_the_pointer() {
        const row = createTemporaryObject(messageRow, testCase)
        waitForRendering(row)
        mouseMove(row, 200, 30)
        tryVerify(() => findChild(row, "rowActions") !== null)
        for (const command of ["archive", "toggle-flag"]) {
            const button = findChild(row, "quick-" + command)
            verify(Qt.colorEqual(findChild(button, "icon").color, Theme.accentOn))
        }
        // The box in the picture's place is white with a tick in the accent.
        const box = findChild(row, "checkMark")
        verify(box.reversed)
        verify(Qt.colorEqual(box.border.color, Theme.accentOn))
        row.checked = true
        verify(Qt.colorEqual(box.color, Theme.accentOn))
        verify(Qt.colorEqual(findChild(box, "tick").color, Theme.accentFill))
        row.windowActive = false
        verify(Qt.colorEqual(box.color, Theme.controlOn))
        verify(Qt.colorEqual(findChild(box, "tick").color, Theme.accentOn))
    }

    // A category keeps its colour and gets a ring that the fill cannot swallow.
    function test_the_dot_of_a_category() {
        const row = createTemporaryObject(messageRow, testCase)
        const mark = findChild(row, "rowCategory")
        const ring = findChild(mark, "dotRing")
        verify(ring.visible)
        verify(Qt.colorEqual(ring.border.color, Theme.accentOn))
        compare(ring.border.width, 1)
        verify(Qt.colorEqual(ring.parent.color, Theme.categoryBlue))
        compare(ring.width, ring.parent.width + 2)
        row.windowActive = false
        verify(!ring.visible)
    }

    // Also in mail that was not read, whose lines are heavy anyway.
    function test_found_words_have_a_line_under_them() {
        const row = createTemporaryObject(resultRow, testCase)
        waitForRendering(row)
        const subject = findChild(row, "resultSubject")
        const line = findChild(subject, "matchLine")
        const strong = findChild(subject, "matchedRun")
        compare(strong.text, "plan")
        const lines = [strong].map(run => findChild(run, "matchLine"))
        verify(lines[0].visible)
        compare(lines[0].height, 1)
        verify(Qt.colorEqual(lines[0].color, Theme.accentOn))
        compare(lines[0].width, strong.contentWidth)
        verify(lines[0].y > strong.baselineOffset && lines[0].y < strong.height)
        row.selected = false
        row.unread = false
        tryVerify(() => findChild(subject, "matchedRun") !== null)
        verify(!findChild(findChild(subject, "matchedRun"), "matchLine").visible)
    }
}
