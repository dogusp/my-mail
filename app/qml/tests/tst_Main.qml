import QtQuick
import QtTest
import MyMail

TestCase {
    id: testCase

    name: "Main"
    when: windowShown

    property var window: null

    Component {
        id: mainComponent

        Main {}
    }

    function find(name) {
        const item = findChild(window, name)
        verify(item, name + " exists")
        return item
    }

    function init() {
        Session.reset()
        // The window as M0 had it: the core is still starting, so only the header shows. The
        // screens are tested below.
        Session.screen = ""
        window = createTemporaryObject(mainComponent, null)
        verify(window, "Main.qml loads")
        tryVerify(() => window.visible)
        window.requestActivate()
        tryVerify(() => window.active)
    }

    function cleanup() {
        window = null
        Session.reset()
        EventForms.clear()
        EventWindows.clear()
        EventWindows.calls = []
        Compose.clear()
        Compose.calls = []
        Compose.empty = true
        SignIn.state = "first-start"
        SignIn.calls = []
        AddAccount.open()
        AddAccount.calls = []
        FolderRoles.shown = false
        FolderRoles.calls = []
        SharedCalendar.close()
        SharedCalendar.calls = []
        MailFiles.show("")
        MailFiles.calls = []
        MailFiles.lists = ({})
        MailSaving.show("")
        MailSaving.calls = []
        AccountPage.shown = false
        AccountPage.calls = []
        Toasts.showing = false
        Accounts.fill()
        Settings.section = 0
        Folders.fill("")
        Messages.fill()
        Commands.calls = []
        Notices.mainWindow = true
        Notices.waitingText = ""
        Notices.warnsOfQuestion = false
        Notices.keyringText = ""
        OpenMessages.clear()
    }

    // Every visible item under `item` that shows text.
    function visibleTexts(item) {
        const found = []
        const walk = node => {
            if (!node.visible)
                return
            if ("lineCount" in node && "textFormat" in node && node.text.length > 0)
                found.push(node)
            for (const child of node.children)
                walk(child)
        }
        walk(item)
        return found
    }

    // --- The window ------------------------------------------------------------------------------

    function test_a_frameless_window_with_its_own_title_bar() {
        compare(window.title, "my-mail")
        verify(window.flags & Qt.FramelessWindowHint)
        compare(window.color.a, 0, "see-through outside the rounded frame")
        compare(window.width, Theme.windowWidth)
        compare(window.height, Theme.windowHeight)
        compare(window.minimumWidth, Theme.windowMinWidth)
        compare(window.minimumHeight, Theme.windowMinHeight)
    }

    function test_floating_frame_has_round_corners_and_a_border() {
        const frame = find("frame")
        verify(window.floating)
        verify(window.rounded)
        compare(frame.radius, Theme.radiusCard)
        compare(frame.border.width, Theme.borderWidth)
        verify(Qt.colorEqual(frame.color, Theme.window))
        verify(Qt.colorEqual(frame.border.color, Theme.border))
    }

    // DESIGN §3.1: without a compositor (X11) the frame is square and covers every pixel, so
    // nothing see-through can show black. The window keeps its alpha channel either way: a
    // window cannot gain one after it was created, and a compositor may start at any time.
    function test_without_a_compositor_the_frame_is_square_and_covers_the_window() {
        const frame = find("frame")
        Session.compositing = false
        verify(!window.rounded)
        compare(window.color.a, 0, "the alpha channel stays")
        compare(frame.radius, 0)
        compare(frame.width, window.width)
        compare(frame.height, window.height)
        compare(frame.color.a, 1, "the frame is opaque")
        compare(frame.border.width, Theme.borderWidth, "the frame line stays")
    }

    function test_a_compositor_that_starts_later_rounds_the_corners() {
        const frame = find("frame")
        Session.compositing = false
        compare(frame.radius, 0)
        Session.compositing = true
        verify(window.rounded)
        compare(window.color.a, 0)
        compare(frame.radius, Theme.radiusCard)
        // And it can stop again.
        Session.compositing = false
        compare(frame.radius, 0)
        compare(window.color.a, 0)
    }

    // While the core starts, the window is the first-start header on an empty surface (DESIGN
    // §3.1 and §3.3): no other text, no button but the window buttons, no status bar.
    function test_the_window_holds_only_the_header() {
        const frame = find("frame")
        compare(frame.children.length, 1, "the header is the frame's only child")
        compare(frame.children[0], find("header"))
        const texts = visibleTexts(window.contentItem)
        compare(texts.length, 1, "one text: " + texts.map(t => t.text).join(", "))
        compare(texts[0], find("headerTitle"))
        compare(findChild(window, "statusBar"), null, "no status bar on first start")
        compare(findChild(window, "firstRun"), null, "no first-run screen")
    }

    function test_header_height_and_no_border_line() {
        const header = find("header")
        compare(header.height, Theme.headerHeight)
        compare(header.mapToItem(null, 0, 0).y, Theme.borderWidth)
        compare(header.width, window.width - 2 * Theme.borderWidth)
        // Nothing is drawn under the header on first start: the surface goes on.
        for (const child of header.children)
            verify(!(child instanceof Rectangle), "no line or fill in the header")
    }

    function test_header_shows_the_name_centred_and_muted() {
        const title = find("headerTitle")
        compare(title.text, "my-mail")
        compare(title.font.pixelSize, Theme.textMd)
        compare(title.width, Theme.headerTitleWidth)
        compare(title.horizontalAlignment, Text.AlignHCenter)
        verify(Qt.colorEqual(title.color, Theme.muted))
        const centre = title.mapToItem(null, title.width / 2, 0).x
        fuzzyCompare(centre, window.width / 2, 1)
    }

    function test_window_buttons_are_named_and_in_order() {
        const minimise = find("minimiseButton")
        const maximise = find("maximiseButton")
        const close = find("closeButton")
        compare(minimise.Accessible.name, "Minimise")
        compare(maximise.Accessible.name, "Maximise")
        compare(close.Accessible.name, "Close")
        for (const button of [minimise, maximise, close]) {
            const circle = findChild(button, "circle")
            compare([circle.width, circle.height, circle.radius], [24, 24, 12])
            compare(findChild(button, "icon").size, Theme.iconSm)
            compare(circle.mapToItem(null, 0, 0).y, Theme.borderWidth + 10, "in the middle of the 44")
        }
        const [first, second, third] = [minimise, maximise, close].map(button =>
            findChild(button, "circle").mapToItem(null, 0, 0).x)
        compare([second - first, third - second], [27, 27], "3 apart")
        compare(third + 24, window.width - Theme.borderWidth - 10)
    }

    // What can be pressed is more than the circles, and ends where the window is resized.
    function test_the_whole_height_presses_a_window_button() {
        const close = find("closeButton")
        const maximise = find("maximiseButton")
        const box = item => item.mapToItem(null, 0, 0, item.width, item.height)
        compare(box(close).x, box(maximise).x + box(maximise).width, "no gap between them")
        compare(box(close).y, Theme.resizeBand)
        compare(box(close).x + box(close).width, window.width - Theme.resizeBand)
        compare(box(close).y + box(close).height, Theme.borderWidth + Theme.headerHeight)
        // Right under the band, between two circles.
        mouseClick(window.contentItem, box(maximise).x + 1, Theme.resizeBand)
        tryCompare(window, "visibility", Window.Maximized)
        // To the corner itself.
        tryVerify(() => box(close).y === 0)
        compare(box(close).x + box(close).width, window.width)
        compare(find("maximiseButton").text, "Restore")
        mouseClick(window.contentItem, window.width - 1, 0)
        tryCompare(window, "visible", false)
    }

    function test_the_band_of_a_floating_window_goes_before_its_buttons() {
        const at = Qt.point(window.width - 2, 2)
        const under = grips().filter(grip => at.x >= grip.x && at.x < grip.x + grip.width
                                             && at.y >= grip.y && at.y < grip.y + grip.height)
        verify(under.length > 0)
        mouseClick(window.contentItem, at.x, at.y)
        mouseClick(window.contentItem, window.width - Theme.space28, 2)
        wait(30)
        verify(window.visible, "it is resized there, not closed")
        compare(window.visibility, Window.Windowed)
    }

    function test_how_a_window_button_looks_data() {
        return [{ tag: "dark", dark: true }, { tag: "light", dark: false }]
    }

    function test_how_a_window_button_looks(data) {
        Session.dark = data.dark
        const close = find("closeButton")
        const circle = findChild(close, "circle")
        const icon = findChild(close, "icon")
        mouseMove(window.contentItem, 40, 300)
        const is = (colour, token) => tryVerify(() => Qt.colorEqual(circle.color, Theme[token]), 1000, token)
        is(circle, "titleButton")
        verify(Qt.colorEqual(icon.color, Theme.text))
        compare(circle.border.width, 0)
        mouseMove(close, close.width / 2, close.height / 2)
        is(circle, "titleButtonHover")
        tryVerify(() => findChild(circle, "toolTip").visible)
        compare(findChild(circle, "toolTip").text, "Close")
        mousePress(close)
        is(circle, "titleButtonPress")
        mouseMove(window.contentItem, 40, 300)
        mouseRelease(window.contentItem, 40, 300)
        is(circle, "titleButton")
        verify(window.visible)
        Session.highContrast = true
        compare(circle.border.width, 1)
        verify(Qt.colorEqual(circle.border.color, Theme.borderStrong))
        close.windowActive = false
        verify(Qt.colorEqual(icon.color, Theme.muted), "another window is in front")
        close.forceActiveFocus(Qt.TabFocusReason)
        verify(findChild(circle, "focusRing").visible)
    }

    function test_everything_uses_the_bundled_font() {
        // The window hands no font down: every text and field says its own.
        const others = []
        const look = (item) => {
            // What draws words: a button only has them for its label and its name.
            if (item.text !== undefined && item.contentHeight !== undefined && item.font.family !== Theme.fontFamily
                    && item.font.family !== Theme.monoFontFamily)
                others.push(item + " " + item.text + " " + item.font.family)
            for (const child of item.children)
                look(child)
        }
        look(window.contentItem)
        compare(others, [])
    }

    // --- Theme -----------------------------------------------------------------------------------

    function test_the_core_picks_the_theme() {
        Session.dark = true
        verify(Theme.dark)
        verify(Qt.colorEqual(find("frame").color, "#323232"))
        verify(Qt.colorEqual(find("headerTitle").color, "#b4b4b4"))
        Session.dark = false
        verify(!Theme.dark)
        verify(Qt.colorEqual(find("frame").color, "#ececec"))
        verify(Qt.colorEqual(find("headerTitle").color, "#636363"))
    }

    function test_higher_contrast_reaches_the_window() {
        Session.highContrast = true
        verify(Qt.colorEqual(find("frame").border.color, Theme.borderStrong))
        verify(Qt.colorEqual(find("headerTitle").color, Theme.textSoft))
    }

    // --- Keyboard --------------------------------------------------------------------------------

    function test_tab_walks_the_window_buttons_and_wraps() {
        const order = [find("minimiseButton"), find("maximiseButton"), find("closeButton")]
        for (const expected of order) {
            keyClick(Qt.Key_Tab)
            verify(expected.activeFocus, expected.objectName + " has focus")
            verify(expected.visualFocus, expected.objectName + " shows its ring")
        }
        keyClick(Qt.Key_Tab)
        verify(order[0].activeFocus, "Tab wraps to the first button")
        keyClick(Qt.Key_Backtab)
        verify(order[2].activeFocus, "and Shift+Tab goes back")
    }

    // The window reports each focus move to Session (names only) for the debug log.
    function test_focus_moves_are_reported_by_name() {
        Session.focusReports = []
        const close = find("closeButton")
        close.forceActiveFocus(Qt.TabFocusReason)
        verify(Session.focusReports.length > 0)
        const last = Session.focusReports[Session.focusReports.length - 1]
        verify(last.startsWith("closeButton "), last)
        verify(!last.includes("Close"), "the item's text is not reported")
    }

    function test_clicking_a_window_button_does_not_take_the_focus() {
        const maximise = find("maximiseButton")
        mouseClick(maximise)
        tryCompare(window, "visibility", Window.Maximized)
        verify(!maximise.activeFocus)
        mouseClick(maximise)
        tryCompare(window, "visibility", Window.Windowed)
        verify(!maximise.activeFocus)
    }

    function test_maximise_and_restore_from_the_keyboard() {
        const maximise = find("maximiseButton")
        maximise.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(window, "visibility", Window.Maximized)
        verify(!window.floating)
        compare(maximise.Accessible.name, "Restore")
        compare(maximise.iconName, "window-restore")
        compare(find("frame").radius, 0)
        compare(find("frame").border.width, 0)

        keyClick(Qt.Key_Space)
        tryCompare(window, "visibility", Window.Windowed)
        compare(maximise.Accessible.name, "Maximise")
        compare(maximise.iconName, "window-maximize")
        compare(find("frame").radius, Theme.radiusCard)
    }

    function test_minimise_button() {
        mouseClick(find("minimiseButton"))
        tryCompare(window, "visibility", Window.Minimized)
        window.showNormal()
        tryCompare(window, "visibility", Window.Windowed)
    }

    function test_close_button_closes_the_window() {
        mouseClick(find("closeButton"))
        tryCompare(window, "visible", false)
    }

    // Nothing that was typed for a key waits behind a closed window.
    function test_a_closed_window_leaves_the_step_for_a_key() {
        KeyPage.calls = []
        window.showMinimized()
        compare(KeyPage.calls, [])
        window.close()
        tryVerify(() => !window.visible)
        compare(KeyPage.calls, ["close"])
        KeyPage.calls = []
    }

    // A button at a message, in this window or in one of its own (§3.39).
    function test_a_message_needs_something_of_the_keys_data() {
        return [{ tag: "settings", section: "Encryption", page: "" },
                { tag: "person", section: "Encryption", page: "person" },
                { tag: "find", section: "", page: "" },
                { tag: "key", section: "", page: "" }]
    }
    function test_a_message_needs_something_of_the_keys(data) {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen !== null)
        window.showMinimized()
        if (Qt.platform.pluginName === "offscreen") {
            // Settings raises the window once more.
            for (let once = data.tag === "settings" ? 2 : 1; once > 0; --once)
                ignoreWarning("This plugin does not support raise()")
        }
        window.reading.keyHelpRequested(data.tag, "mateo.ortiz@example.net", "Mateo Ortiz")
        tryVerify(() => window.visibility !== Window.Minimized)
        const settings = window.theSettings()
        if (data.section.length > 0) {
            tryVerify(() => settings.opened)
            compare(settings.settings.sections[settings.settings.section], data.section)
            tryCompare(settings, "subPage", data.page)
        } else {
            verify(!settings.visible)
        }
        const finder = findChild(window, "keyFinder")
        compare(finder.visible, data.tag === "find")
    }

    // "Show it", from a key that can't be removed yet: over the main window, too, where Settings isn't open.
    function test_a_damaged_file_with_keys_is_shown_in_settings() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        KeyPage.damagedFiles = 1
        KeyPage.show("blocked")
        const steps = find("keySteps")
        tryVerify(() => steps.opened)
        if (Qt.platform.pluginName === "offscreen")
            ignoreWarning("This plugin does not support raise()")
        mouseClick(findChild(steps.contentItem, "keyShowDamaged"))
        const popup = window.theSettings()
        tryVerify(() => popup.opened)
        compare(popup.section, "Encryption")
        const bring = findChild(popup.contentItem, "damagedBringIn")
        tryVerify(() => bring.activeFocus)
        popup.close()
        tryVerify(() => !popup.visible)
        KeyPage.damagedFiles = 0
        KeyPage.calls = []
    }

    function test_close_from_the_keyboard() {
        const close = find("closeButton")
        close.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(window, "visible", false)
    }

    function test_the_core_can_ask_the_window_to_close() {
        Session.quitRequested()
        tryCompare(window, "visible", false)
    }

    // A reply in it is kept first; what the core says after that closes it.
    function test_closing_waits_for_the_reply_in_the_window() {
        Compose.empty = false
        mouseClick(find("closeButton"))
        compare(Compose.calls, ["leave"])
        verify(window.visible)
        Compose.left()
        tryCompare(window, "visible", false)
        compare(Compose.calls, ["leave"], "asked once")
    }

    // What a mail that is encrypted needs is done in the main window (DESIGN §3.40).
    function test_a_mail_that_is_written_asks_for_help_with_keys() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        Compose.append({ draftId: "4" })
        const protection = window.writingWindows.objectAt(0).parts.protection
        compare(protection.draftId, "4")
        // Each of these brings the main window to the front.
        for (let asked = 0; asked < 4; ++asked)
            ignoreWarning("This plugin does not support raise()")
        PeopleKeys.calls = []
        protection.act("compare")
        compare(PeopleKeys.calls, ["compare paul.novak@example.com a1b2"])
        PeopleKeys.step = ""
        protection.act("find")
        tryVerify(() => window.keyFinder.visible)
        window.keyFinder.close()
        tryVerify(() => !window.keyFinder.visible)
        // Too many files: that is done where it is written.
        const settings = window.theSettings()
        protection.act("files")
        verify(!settings.visible)
        protection.act("settings")
        tryVerify(() => settings.visible)
        settings.close()
        tryVerify(() => !settings.visible)
    }

    function test_quitting_hands_over_every_mail_and_asks_nothing() {
        Compose.empty = false
        Compose.append({ draftId: "4" })
        Compose.append({ draftId: "5" })
        const windows = window.writingWindows
        compare(windows.count, 2)
        const drafts = [0, 1].map(at => windows.objectAt(at).draft)
        compare(drafts.map(draft => draft.draftId), ["4", "5"])
        const opened = [0, 1].map(at => windows.objectAt(at))
        opened.forEach(one => verify(one.visible))
        Session.quitRequested()
        tryCompare(window, "visible", false)
        opened.forEach(one => verify(!one.visible))
        for (const draft of drafts) {
            verify(draft.calls.some(call => call.startsWith("setContent")))
            verify(!draft.calls.includes("close"), "the core keeps it by itself")
        }
        compare(Compose.calls, [])
    }

    function test_every_event_that_is_written_has_a_window() {
        if (Qt.platform.pluginName === "offscreen")
            ignoreWarning("This plugin does not support raise()")
        EventForms.append({ formId: "7" })
        EventForms.append({ formId: "8" })
        const windows = window.eventWindows
        compare(windows.count, 2)
        const opened = [0, 1].map(at => windows.objectAt(at))
        opened.forEach(one => verify(one.visible))
        compare(opened.map(one => one.parts.form.formId), ["7", "8"])
        compare(opened.map(one => one.owner), ["7", "8"])
        const parts = opened[0].parts
        for (const one of [parts.repeat, parts.startDay, parts.endDay, parts.untilDay, parts.zones, parts.people, parts.optionalPeople, parts.words])
            compare(one.formId, "7")
        compare([parts.startDay.end, parts.endDay.end, parts.untilDay.end], ["start", "end", "until"])
        compare([parts.people.field, parts.optionalPeople.field], ["people", "optional"])
        opened[1].requestActivate()
        tryVerify(() => opened[1].active)
        EventForms.raiseRequested("7")
        tryVerify(() => opened[0].active)

        // The core let the first one go; the other one stays as it is.
        EventForms.remove(0)
        compare(windows.count, 1)
        compare(windows.objectAt(0), opened[1])

        const second = opened[1].parts
        Session.quitRequested()
        tryCompare(window, "visible", false)
        verify(!opened[1].visible)
        verify(second.words.calls.some(call => call.startsWith("setContent")))
        verify(!second.form.calls.includes("close"), "the core keeps it by itself")
    }

    function test_every_event_that_is_opened_has_a_window() {
        if (Qt.platform.pluginName === "offscreen")
            ignoreWarning("This plugin does not support raise()")
        EventWindows.append({ windowId: "event-2" })
        EventWindows.append({ windowId: "event-3" })
        const windows = window.openedEventWindows
        compare(windows.count, 2)
        const opened = [0, 1].map(at => windows.objectAt(at))
        opened.forEach(one => verify(one.visible))
        compare(opened.map(one => one.owner), ["event-2", "event-3"])
        // Each looks at its own, and none at what the quick look has.
        compare(opened.map(one => one.details.windowId), ["event-2", "event-3"])
        compare(window.eventDetails.windowId, "")
        verify(opened[0].details !== opened[1].details)
        opened[1].requestActivate()
        tryVerify(() => opened[1].active)
        EventWindows.raiseRequested("event-2")
        tryVerify(() => opened[0].active)

        opened[0].close()
        compare(EventWindows.calls, ["close event-2"])
        compare(windows.count, 1)
        compare(windows.objectAt(0), opened[1])

        Session.quitRequested()
        tryCompare(window, "visible", false)
        verify(!opened[1].visible)
        compare(EventWindows.calls, ["close event-2"], "the core ends with it")
    }

    function test_the_signatures_of_a_writing_window_open_in_the_settings() {
        if (Qt.platform.pluginName === "offscreen")
            ignoreWarning("This plugin does not support raise()")
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        Compose.append({ draftId: "4" })
        window.writingWindows.signaturesRequested()
        tryVerify(() => window.settingsDialog.opened)
        compare(window.settingsDialog.section, "Writing")
        window.settingsDialog.close()
    }

    function test_escape_never_closes_the_window() {
        keyClick(Qt.Key_Escape)
        find("closeButton").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Escape)
        wait(50)
        verify(window.visible)
    }

    // --- Resizing --------------------------------------------------------------------------------

    function grips() {
        const found = []
        for (const child of window.contentItem.children)
            if (child.objectName === "resizeGrip")
                found.push(child)
        return found
    }

    function test_resize_band_along_every_edge_and_corner_while_floating() {
        const list = grips()
        compare(list.length, 12, "four edges and four two-piece corners")
        const edges = new Set()
        for (const grip of list) {
            verify(grip.visible)
            verify(Math.min(grip.width, grip.height) === Theme.resizeBand)
            edges.add(grip.edges)
        }
        for (const edge of [Qt.TopEdge, Qt.BottomEdge, Qt.LeftEdge, Qt.RightEdge,
                            Qt.TopEdge | Qt.LeftEdge, Qt.TopEdge | Qt.RightEdge,
                            Qt.BottomEdge | Qt.LeftEdge, Qt.BottomEdge | Qt.RightEdge])
            verify(edges.has(edge), "edge " + edge + " can be dragged")
    }

    function test_no_resize_band_when_maximised() {
        window.showMaximized()
        tryCompare(window, "visibility", Window.Maximized)
        for (const grip of grips())
            verify(!grip.visible)
        window.showNormal()
        tryCompare(window, "visibility", Window.Windowed)
    }

    function test_corner_grips_do_not_cover_the_close_button() {
        const close = find("closeButton")
        const box = close.mapToItem(null, 0, 0, close.width, close.height)
        for (const grip of grips()) {
            const overlaps = grip.x < box.x + box.width && grip.x + grip.width > box.x
                && grip.y < box.y + box.height && grip.y + grip.height > box.y
            verify(!overlaps, "a grip at " + grip.x + "," + grip.y + " covers the close button")
        }
    }

    function test_corner_grips_cover_none_of_the_window_buttons() {
        for (const name of ["minimiseButton", "maximiseButton", "closeButton"]) {
            const button = find(name)
            const box = button.mapToItem(null, 0, 0, button.width, button.height)
            for (const grip of grips()) {
                const overlaps = grip.x < box.x + box.width && grip.x + grip.width > box.x
                    && grip.y < box.y + box.height && grip.y + grip.height > box.y
                verify(!overlaps, "a grip at " + grip.x + "," + grip.y + " covers " + name)
            }
        }
    }

    // The grips whose box contains the window point (x, y).
    function gripsAt(x, y) {
        return grips().filter(grip => x >= grip.x && x < grip.x + grip.width
                                      && y >= grip.y && y < grip.y + grip.height)
    }

    // Every point of the 6 px band along the window's edges belongs to exactly one grip, with
    // the edges of the side (or corner) it is on; no point inside the band belongs to any.
    function checkResizeBand() {
        const w = window.width
        const h = window.height
        const band = Theme.resizeBand
        const corner = Theme.resizeCorner
        for (const grip of grips()) {
            verify(grip.x >= 0 && grip.y >= 0 && grip.x + grip.width <= w
                   && grip.y + grip.height <= h, "every grip is inside the window")
        }

        const expectEdges = (x, y, edges) => {
            const found = gripsAt(x, y)
            compare(found.length, 1, "one grip at " + x + "," + y)
            compare(found[0].edges, edges, "edges at " + x + "," + y)
        }
        for (let x = 0; x < w; ++x) {
            const side = x < corner ? Qt.LeftEdge : x >= w - corner ? Qt.RightEdge : 0
            for (const y of [0, band - 1])
                expectEdges(x, y, Qt.TopEdge | side)
            for (const y of [h - band, h - 1])
                expectEdges(x, y, Qt.BottomEdge | side)
        }
        for (let y = band; y < h - band; ++y) {
            const end = y < corner ? Qt.TopEdge : y >= h - corner ? Qt.BottomEdge : 0
            for (const x of [0, band - 1])
                expectEdges(x, y, Qt.LeftEdge | end)
            for (const x of [w - band, w - 1])
                expectEdges(x, y, Qt.RightEdge | end)
        }
        // Just inside the band, nothing.
        for (let x = band; x < w - band; x += 7) {
            compare(gripsAt(x, band).length, 0)
            compare(gripsAt(x, h - band - 1).length, 0)
        }
        for (let y = band; y < h - band; y += 7) {
            compare(gripsAt(band, y).length, 0)
            compare(gripsAt(w - band - 1, y).length, 0)
        }
    }

    function test_the_resize_band_covers_every_edge_exactly_once() {
        checkResizeBand()
    }

    // Sets the window's size and waits until the platform delivered it to the content: the
    // window's own width and height change at once, its layout with the geometry event.
    function resizeWindow(width, height) {
        window.width = width
        window.height = height
        tryCompare(window.contentItem, "width", width)
        tryCompare(window.contentItem, "height", height)
    }

    function test_the_resize_band_follows_the_window_size() {
        resizeWindow(Theme.windowMinWidth + 37, Theme.windowMinHeight + 11)
        checkResizeBand()
    }

    function test_each_grip_shows_the_cursor_for_its_direction() {
        const expected = {}
        expected[Qt.TopEdge] = Qt.SizeVerCursor
        expected[Qt.BottomEdge] = Qt.SizeVerCursor
        expected[Qt.LeftEdge] = Qt.SizeHorCursor
        expected[Qt.RightEdge] = Qt.SizeHorCursor
        expected[Qt.TopEdge | Qt.LeftEdge] = Qt.SizeFDiagCursor
        expected[Qt.BottomEdge | Qt.RightEdge] = Qt.SizeFDiagCursor
        expected[Qt.TopEdge | Qt.RightEdge] = Qt.SizeBDiagCursor
        expected[Qt.BottomEdge | Qt.LeftEdge] = Qt.SizeBDiagCursor
        for (const grip of grips()) {
            compare(grip.cursor, expected[grip.edges], "cursor for edges " + grip.edges)
            const hover = grip.data.filter(handler => "hovered" in handler && !("xAxis" in handler))
            compare(hover.length, 1, "one hover handler")
            compare(hover[0].cursorShape, grip.cursor)
            const drag = grip.data.filter(handler => "xAxis" in handler)
            compare(drag.length, 1, "one drag handler")
            compare(drag[0].target, null, "the grip itself never moves")
        }
    }

    function test_dragging_a_grip_leaves_the_layout_alone() {
        // The compositor does the resizing (startSystemResize); the test platform has none, so
        // the window keeps its size and nothing else happens.
        const grip = gripsAt(window.width - 1, window.height / 2)[0]
        mouseDrag(grip, grip.width / 2, grip.height / 2, 40, 0)
        compare(window.width, Theme.windowWidth)
        compare(window.visibility, Window.Windowed)
    }

    function test_full_screen_is_square_and_without_a_resize_band() {
        window.showFullScreen()
        tryCompare(window, "visibility", Window.FullScreen)
        verify(!window.floating)
        compare(window.frameWidth, 0)
        compare(find("frame").radius, 0)
        compare(find("frame").border.width, 0)
        for (const grip of grips())
            verify(!grip.visible)
        // Not maximised, so the middle button still offers to maximise.
        compare(find("maximiseButton").Accessible.name, "Maximise")
        window.showNormal()
        tryCompare(window, "visibility", Window.Windowed)
        verify(window.floating)
        compare(find("frame").border.width, Theme.borderWidth)
    }

    // --- Header input ----------------------------------------------------------------------------

    function handlers(item, has) {
        return item.data.filter(handler => has in handler)
    }

    Component {
        id: tapRecorderComponent

        QtObject {
            property var handler
            property var lastPoint: null
            property int taps: 0

            property Connections watcher: Connections {
                target: handler

                function onTapped(eventPoint, button) {
                    lastPoint = eventPoint
                    ++taps
                }
            }
        }
    }

    // The header moves the window with a DragHandler (startSystemMove once the drag threshold is
    // passed) and maximises on a TapHandler's double tap. Qt Test moves its clock on by the
    // double-click interval after every release, so its clicks never make a double tap; the
    // double tap is emitted here with the event point of a real tap, and the real gesture was
    // checked by hand on Wayland and X11.
    function test_the_header_moves_and_maximises_through_pointer_handlers() {
        const drag = find("dragArea")
        const moves = handlers(drag, "xAxis")
        compare(moves.length, 1, "one drag handler")
        compare(moves[0].target, null, "the header itself never moves")
        const taps = handlers(drag, "tapCount").filter(handler => handler.enabled)
        compare(taps.length, 1, "one tap handler; the one for the system's menu is Windows' own")
        compare(taps[0].acceptedButtons, Qt.LeftButton)
        compare(taps[0].gesturePolicy, TapHandler.DragThreshold)

        const recorder = createTemporaryObject(tapRecorderComponent, testCase, { handler: taps[0] })
        mouseClick(drag, 100, drag.height / 2)
        tryCompare(recorder, "taps", 1)
        compare(window.visibility, Window.Windowed, "one tap does nothing")

        taps[0].doubleTapped(recorder.lastPoint, Qt.LeftButton)
        tryCompare(window, "visibility", Window.Maximized)
        taps[0].doubleTapped(recorder.lastPoint, Qt.LeftButton)
        tryCompare(window, "visibility", Window.Windowed)
    }

    // Windows tells of a click on its Maximise through the window's `chrome`, which both headers hear.
    function test_a_click_on_windows_maximise_is_answered_once_data() {
        return [{ tag: "first start", screen: "first-start" }, { tag: "main screen", screen: "accounts" }]
    }

    function test_a_click_on_windows_maximise_is_answered_once(data) {
        Session.system = "windows"
        Session.screen = data.screen
        if (data.screen === "accounts")
            tryVerify(() => window.mainScreen)
        window.chrome.maximiseClicked()
        tryCompare(window, "visibility", Window.Maximized)
        window.chrome.maximiseClicked()
        tryCompare(window, "visibility", Window.Windowed)
    }

    function test_a_single_click_on_the_header_changes_nothing() {
        const drag = find("dragArea")
        mouseClick(drag, 100, drag.height / 2)
        wait(Application.styleHints.mouseDoubleClickInterval + 50)
        compare(window.visibility, Window.Windowed)
    }

    function test_a_right_double_click_does_not_maximise() {
        const drag = find("dragArea")
        mouseDoubleClickSequence(drag, 100, drag.height / 2, Qt.RightButton)
        wait(50)
        compare(window.visibility, Window.Windowed)
    }

    function test_dragging_the_header_does_not_maximise() {
        // The move itself is the compositor's (startSystemMove); here it only must not be taken
        // for a double click or anything else.
        const drag = find("dragArea")
        const distance = Application.styleHints.startDragDistance
        mousePress(drag, 100, drag.height / 2)
        mouseMove(drag, 100 + distance / 2, drag.height / 2)
        mouseMove(drag, 100 + distance + 5, drag.height / 2)
        mouseRelease(drag, 100 + distance + 5, drag.height / 2)
        wait(50)
        compare(window.visibility, Window.Windowed)
        compare(window.width, Theme.windowWidth)
    }

    function test_the_title_is_a_title_bar_and_clear_of_the_buttons() {
        const title = find("headerTitle")
        compare(title.Accessible.role, Accessible.TitleBar)
        compare(title.Accessible.name, "my-mail")
        verify(title.mapToItem(null, title.width, 0).x < find("minimiseButton").mapToItem(null, 0, 0).x)
    }

    function test_the_header_at_the_smallest_window() {
        resizeWindow(Theme.windowMinWidth, Theme.windowMinHeight)
        const title = find("headerTitle")
        fuzzyCompare(title.mapToItem(null, title.width / 2, 0).x, window.width / 2, 1)
        verify(title.mapToItem(null, title.width, 0).x
               < find("minimiseButton").mapToItem(null, 0, 0).x, "the title stays clear of the window buttons")
        verify(!title.truncated)
    }

    // --- Screens (ARCHITECTURE §9.2: `Session.screen`) -------------------------------------------

    function test_first_start_shows_the_sign_in_card() {
        Session.screen = "first-start"
        const page = find("firstStartPage")
        verify(page.visible)
        const card = window.signInCard
        compare(card.framed, true)
        verify(findChild(card, "welcome").visible)
        compare(card.width, Theme.signInCardWidth)
        compare(card.x, Math.round((page.width - card.width) / 2))
        verify(page.mapToItem(null, 0, 0).y >= Theme.headerHeight, "under the header")
        tryVerify(() => findChild(card, "addressField").input.activeFocus, 1000, "the address has the focus")
        verify(!window.settingsDialog?.visible)
        for (const letter of "alex")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        tryCompare(AddAccount, "calls", ["start alex"])
        // Settings has no place on first start.
        keyClick(Qt.Key_Comma, Qt.ControlModifier)
        verify(!window.settingsDialog?.visible)
    }

    // With an account, the main screen fills the window, with its own header; the keyboard starts on
    // the list, and Settings opens over it only when asked.
    function test_with_accounts_the_main_screen_shows() {
        compare(window.mainScreen, null, "not before there is one")
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        const screen = window.mainScreen
        verify(!findChild(window, "firstStartPage")?.visible)
        verify(!find("header").visible, "the main screen has its own")
        compare(screen.width, window.width - 2 * window.frameWidth)
        compare(screen.height, window.height - 2 * window.frameWidth)
        tryVerify(() => findChild(screen, "messageList").activeFocus, 1000, "the list has the keyboard")
        verify(!window.settingsDialog?.visible)
        screen.settingsRequested()
        tryVerify(() => window.settingsDialog.opened)
        compare(window.settingsDialog.title, "Settings")
        verify(window.settingsDialog.accountsPage, "Accounts is shown")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !window.settingsDialog.visible)
        tryVerify(() => findChild(screen, "messageList").activeFocus, 1000, "and gives the keyboard back")
        keyClick(Qt.Key_Comma, Qt.ControlModifier)
        tryVerify(() => window.settingsDialog.opened, 1000, "Ctrl+, opens it")
        keyClick(Qt.Key_Comma, Qt.ControlModifier)
        tryVerify(() => !window.settingsDialog.visible, 1000, "and closes it")
        keyClick(Qt.Key_Comma, Qt.ControlModifier)
        tryVerify(() => window.settingsDialog.opened)
        // The last account gone and its toast too: first start, without Settings.
        Session.screen = "first-start"
        tryVerify(() => !window.settingsDialog.visible)
        verify(find("firstStartPage").visible)
        compare(window.mainScreen, null)
        verify(find("header").visible)
    }

    // The keys of the main screen are not heard under a dialog.
    function test_a_dialog_takes_the_main_screens_keys() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        keyClick(Qt.Key_F9)
        tryCompare(Commands, "calls", ["sync-now"])
        window.openSettings()
        tryVerify(() => window.settingsDialog.opened)
        keyClick(Qt.Key_F9)
        keyClick(Qt.Key_F6)
        compare(Commands.calls, ["sync-now"])
    }

    // "Account settings…" in the folder list, for an account or something of it (DESIGN §3.35).
    function test_account_settings_open_at_the_accounts_own_page() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        window.mainScreen.accountSettingsRequested("a2")
        tryVerify(() => window.settingsDialog.opened)
        tryCompare(AccountPage, "calls", ["open a2"])
        compare(window.settingsDialog.section, "Accounts")
        tryCompare(window.settingsDialog, "subPage", "account")
        tryVerify(() => window.settingsDialog.page.backButton.activeFocus, 1000, "the keyboard is on the page")
        // Settings was last at another section.
        window.settingsDialog.close()
        tryVerify(() => !window.settingsDialog.visible)
        Settings.section = Settings.sections.indexOf("Accounts") === 0 ? 1 : 0
        window.mainScreen.accountSettingsRequested("a1")
        tryVerify(() => window.settingsDialog.opened)
        compare(window.settingsDialog.section, "Accounts")
        tryCompare(window.settingsDialog, "subPage", "account")
        compare(AccountPage.calls[AccountPage.calls.length - 1], "open a1")
    }

    // A colleague's calendar (DESIGN §3.27): the keys are the dialog's, and what only the sign-in card can say goes on there.
    function test_a_colleague_s_calendar_is_opened_over_the_main_window() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        SharedCalendar.show("form")
        const dialog = window.sharedDialog
        tryVerify(() => dialog.opened)
        verify(!window.mainScreenListens)
        tryVerify(() => dialog.input.activeFocus)
        SharedCalendar.close()
        tryVerify(() => !dialog.visible)
        verify(window.mainScreenListens)
        SignIn.state = "needs-consent"
        SharedCalendar.cardWanted()
        tryVerify(() => window.signInDialog.opened)
        compare(window.signInDialog.title, "Open a shared calendar")
        verify(!window.signInDialog.newAccount)
        SignIn.finished("a1")
        tryVerify(() => !window.signInDialog.visible)
        compare(Folders.calls, [], "it was there before")
    }

    function test_a_finished_sign_in_shows_its_account_in_settings() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        window.openSettings()
        tryVerify(() => window.settingsDialog.opened)
        const page = window.settingsDialog.accountsPage
        compare(page.list.currentIndex, 0)
        SignIn.finished("a3")
        tryCompare(page.list, "currentIndex", 2)
        verify(page.listControl.activeFocus)
        // A sign-in that ended without an account changes nothing.
        SignIn.finished("")
        compare(page.list.currentIndex, 2)
        compare(Folders.calls, [], "the folder pane stays as it is")
    }

    // Add an account from Settings with the keyboard: when the core says it is over, the card
    // closes and the new account is the current row, with the ring.
    function test_a_sign_in_from_settings_ends_on_its_account() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        window.openSettings()
        tryVerify(() => window.settingsDialog.opened)
        const page = window.settingsDialog.accountsPage
        page.addButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const signInDialog = window.settingsDialog.signInDialog
        tryVerify(() => signInDialog.opened)
        compare(AddAccount.calls, ["open"])
        SignIn.finished("a3")
        tryVerify(() => !signInDialog.visible)
        tryCompare(page.list, "currentIndex", 2)
        tryVerify(() => page.listControl.activeFocus)
        verify(page.listControl.visualFocus, "opened from the keyboard: the ring shows")
    }

    // The same for an account of another provider, added from Settings and from the folder pane; and a card that
    // the core opens for an account that is here.
    function test_another_providers_account_is_shown() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        window.mainScreen.signInRequested(true)
        tryVerify(() => window.signInDialog.opened)
        AddAccount.finished("a3")
        tryVerify(() => !window.signInDialog.visible)
        compare(Folders.calls, ["showAccount a3"])
        AddAccount.put("new password")
        AddAccount.opened()
        tryVerify(() => window.signInDialog.opened)
        compare(window.signInDialog.title, "Sign in again")
        verify(!window.signInDialog.newAccount)
        AddAccount.finished("a3")
        tryVerify(() => !window.signInDialog.visible)
        compare(Folders.calls, ["showAccount a3"], "it was there before")
        window.mainScreen.serversRequested("a1")
        tryVerify(() => window.signInDialog.opened)
        compare(window.signInDialog.title, "Servers and password")
        AddAccount.finished("a1")
        tryVerify(() => !window.signInDialog.visible)
        compare(window.cardTitle, "Sign in again")
        window.openSettings()
        tryVerify(() => window.settingsDialog.opened)
        AddAccount.put("by hand")
        AddAccount.opened()
        tryVerify(() => window.settingsDialog.signInDialog.opened)
        verify(!window.signInDialog?.visible, "over the settings, not under them")
        AddAccount.finished("a2")
        tryCompare(window.settingsDialog.accountsPage.list, "currentIndex", 1)
    }

    // The server doesn't say which folder is for what: that is asked once the account is there.
    function test_which_folder_is_which_over_the_main_screen() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        // The filters had the keyboard while the first mail was on its way.
        const chips = findChild(window.mainScreen, "filterChips")
        chips.forceActiveFocus(Qt.TabFocusReason)
        FolderRoles.open("a1")
        tryVerify(() => window.folderRolesDialog.opened)
        verify(!window.mainScreenListens)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !window.folderRolesDialog.visible)
        verify(window.mainScreenListens)
        tryVerify(() => findChild(window.mainScreen, "messageList").activeFocus, 1000, "the list has it now")
    }

    // Mail from files (DESIGN §3.43): from the menu to the page, a row's sign-in over it, and back to the folder.
    function test_mail_from_files() {
        if (Qt.platform.pluginName === "offscreen")
            ignoreWarning("This plugin does not support raise()")
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        tryVerify(() => findChild(window.mainScreen, "messageList").activeFocus)
        Commands.requested("import-export")
        const settings = window.theSettings()
        tryVerify(() => settings.opened)
        compare(settings.section, "Import and export")
        // A step stands over it, and Esc closes only that.
        MailFiles.show("what")
        tryVerify(() => window.filesDialog.opened)
        verify(!window.mainScreenListens)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !window.filesDialog.visible)
        verify(settings.visible)
        // "Sign in" keeps its place: the accounts don't come up in front of it.
        MailFiles.signInRequested("a1")
        compare(SignIn.calls, ["signInAgain a1"])
        tryVerify(() => settings.signInDialog.opened)
        SignIn.finished("a1")
        tryVerify(() => !settings.signInDialog.visible)
        compare(settings.section, "Import and export")
        MailFiles.permissionRequested("a1", "contacts")
        compare(SignIn.calls.slice(-1), ["allowImport a1 contacts"])
        tryVerify(() => settings.signInDialog.opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !settings.signInDialog.visible)
        compare(settings.section, "Import and export")
        // "Open the folder": what stands over the window closes.
        MailFiles.folderOpened()
        tryVerify(() => !settings.visible)
        verify(window.mainScreenListens)
        // Files dropped on a folder begin without the page.
        MailFiles.show("where")
        tryVerify(() => window.filesDialog.opened)
        verify(!settings.visible)
        MailFiles.show("asking")
        SignIn.finished("a1")
        verify(!settings.visible, "the step goes on, and nothing else opens")
    }

    function test_mail_is_saved_from_settings() {
        ignoreWarning("This plugin does not support raise()")
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        Commands.requested("import-export")
        const settings = window.theSettings()
        tryVerify(() => settings.opened)
        mouseClick(findChild(settings.contentItem, "saveFiles"))
        compare(MailSaving.calls, ["act save"])
        MailSaving.show("what")
        tryVerify(() => window.saveFilesDialog.opened)
        verify(!window.mainScreenListens)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !window.saveFilesDialog.visible)
        compare(MailSaving.step, "")
        verify(settings.visible)
        // What could not be saved is shown where the end of an import is.
        MailFiles.show("result")
        tryVerify(() => window.filesDialog.opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !window.filesDialog.visible)
        settings.close()
        tryVerify(() => !settings.visible)
    }

    // The search ended under Settings, with the results that had the keyboard: it goes to the list, right
    // away and not at the end of the fade, and the hidden results never have it.
    function test_the_keyboard_does_not_go_back_to_results_that_are_gone_data() {
        return [{ tag: "a result", from: "resultsControl", waits: false },
                { tag: "the button under them", from: "searchServer", waits: false },
                { tag: "the filters", from: "searchFilters", waits: false },
                { tag: "the list has no rows yet", from: "resultsControl", waits: true },
                { tag: "closed with the pointer", from: "resultsControl", waits: false, pointer: true },
                { tag: "gone while it fades", from: "resultsControl", waits: false, late: true }]
    }

    function test_the_keyboard_does_not_go_back_to_results_that_are_gone(data) {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        const list = findChild(window.mainScreen, "messageList")
        tryVerify(() => list.activeFocus)
        Search.setText("budget")
        const from = findChild(window.mainScreen, data.from)
        tryVerify(() => from.visible)
        from.forceActiveFocus(Qt.TabFocusReason)
        verify(from.activeFocus)
        window.openSettings()
        const dialog = window.settingsDialog
        tryVerify(() => dialog.opened)
        if (data.waits)
            Messages.state = "loading"
        if (!data.late) {
            Search.close()
            // What the window does of itself when a search ends is over, and could do nothing.
            tryVerify(() => !from.visible)
            wait(0)
        }
        const hidden = []
        const record = () => {
            if (window && window.activeFocusItem && !window.activeFocusItem.visible)
                hidden.push(window.activeFocusItem.objectName)
        }
        window.activeFocusItemChanged.connect(record)
        // What comes first, and not how long it takes: on a busy computer the fade can be over at the next look.
        const order = []
        const goal = data.waits ? findChild(window.mainScreen, "filterChips") : list
        const arrived = () => { if (goal.activeFocus) order.push("keyboard") }
        const faded = () => { if (!dialog.visible) order.push("faded") }
        goal.activeFocusChanged.connect(arrived)
        dialog.visibleChanged.connect(faded)
        const leave = () => Qt.callLater(Search.close)
        if (data.late)
            dialog.aboutToHide.connect(leave)
        if (data.pointer)
            mouseClick(dialog.closeButton)
        else
            keyClick(Qt.Key_Escape)
        if (data.waits) {
            tryVerify(() => goal.activeFocus)
            Messages.state = "rows"
        }
        tryVerify(() => list.activeFocus)
        tryVerify(() => !dialog.visible)
        compare(order, ["keyboard", "faded"])
        goal.activeFocusChanged.disconnect(arrived)
        dialog.visibleChanged.disconnect(faded)
        dialog.aboutToHide.disconnect(leave)
        wait(0)
        verify(list.activeFocus, "the end of the fade moves nothing")
        window.activeFocusItemChanged.disconnect(record)
        compare(hidden, [])
    }

    // Add an account or sign in again from the main screen: the card opens over it, and an added
    // account's Inbox opens.
    function test_a_sign_in_from_the_main_screen_data() {
        return [ { tag: "a new account", isNew: true, title: "Add an account", shows: ["showAccount a3"] },
                 { tag: "again", isNew: false, title: "Sign in again", shows: [] } ]
    }

    function test_a_sign_in_from_the_main_screen(data) {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        const list = findChild(window.mainScreen, "messageList")
        tryVerify(() => list.activeFocus)
        window.mainScreen.signInRequested(data.isNew)
        tryVerify(() => window.signInDialog.opened)
        compare(window.signInDialog.title, data.title)
        verify(!window.settingsDialog?.visible)
        SignIn.finished("a3")
        tryVerify(() => !window.signInDialog.visible)
        compare(Folders.calls, data.shows)
        verify(!window.settingsDialog?.visible)
        tryVerify(() => list.activeFocus, 1000, "the keyboard is back where it was")
        // Given up: nothing opens.
        window.mainScreen.signInRequested(data.isNew)
        tryVerify(() => window.signInDialog.opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !window.signInDialog.visible)
        compare(SignIn.calls[SignIn.calls.length - 1], "cancel")
        compare(Folders.calls, data.shows)
        // The last account goes meanwhile: the card is not left over first start.
        window.mainScreen.signInRequested(data.isNew)
        tryVerify(() => window.signInDialog.opened)
        Session.screen = "first-start"
        tryVerify(() => !window.signInDialog.visible)
    }

    function test_the_toast_floats_over_every_screen() {
        for (const screen of ["first-start", "accounts"]) {
            Session.screen = screen
            Toasts.show("Removed sam.lee@example.org from my-mail. Its mail stays on the server.", "Undo",
                        false, true, null)
            const toast = findChild(window, "toastHost").toast
            tryVerify(() => toast.opened)
            compare(toast.message, Toasts.message)
            if (screen === "accounts") {
                // Here Ctrl+Z is the command, which knows what was done last: the toast alone or more.
                Commands.append({ commandId: "undo", keys: "Ctrl+Z", ready: true })
                keyClick(Qt.Key_Z, Qt.ControlModifier)
                compare(Commands.calls[Commands.calls.length - 1], "undo")
                Commands.fill()
                Toasts.act()
            } else {
                // Not from the address: there Ctrl+Z takes back what was typed.
                findChild(window.signInCard, "kind-microsoft").forceActiveFocus(Qt.TabFocusReason)
                keyClick(Qt.Key_Z, Qt.ControlModifier)
            }
            tryVerify(() => !toast.visible)
            compare(Toasts.calls[Toasts.calls.length - 1], "act")
        }
    }

    // Every object under `node`, popups' contents included.
    function allObjects(node, found) {
        if (!node || found.indexOf(node) >= 0)
            return found
        found.push(node)
        for (const key of ["data", "contentData"]) {
            if (node[key] !== undefined && node[key] !== null) {
                for (let i = 0; i < node[key].length; ++i)
                    allObjects(node[key][i], found)
            }
        }
        for (const key of ["contentItem", "background"]) {
            if (node[key] !== undefined && node[key] !== null && typeof node[key] === "object")
                allObjects(node[key], found)
        }
        return found
    }

    // Shortcuts belong to one place each: two enabled shortcuts on one key would fire neither
    // (Qt reports the clash and drops both).
    function test_no_two_enabled_shortcuts_share_a_key_data() {
        return [ { tag: "starting", screen: "" }, { tag: "first start", screen: "first-start" },
                 { tag: "accounts", screen: "accounts" },
                 { tag: "accounts with a toast", screen: "accounts", toast: true },
                 { tag: "toast focused", screen: "accounts", toast: true, focusToast: true },
                 { tag: "settings", screen: "accounts", settings: true },
                 { tag: "settings with a toast", screen: "accounts", settings: true, toast: true },
                 { tag: "sign-in dialog", screen: "accounts", signInDialog: true },
                 { tag: "sign-in over settings", screen: "accounts", settings: true, settingsSignIn: true } ]
    }

    function test_no_two_enabled_shortcuts_share_a_key(data) {
        Session.screen = data.screen
        if (data.screen === "accounts")
            tryVerify(() => window.mainScreen)
        if (data.settings) {
            window.openSettings()
            tryVerify(() => window.settingsDialog.opened)
        }
        if (data.toast) {
            Toasts.show("Removed a@example.com from my-mail. Its mail stays on the server.", "Undo", false, true, null)
            tryVerify(() => findChild(window, "toastHost").toast.opened)
        }
        if (data.focusToast) {
            findChild(window, "toastHost").focusToast()
            tryVerify(() => findChild(window, "toastHost").toast.holdsFocus)
        }
        if (data.signInDialog) {
            window.mainScreen.signInRequested(true)
            tryVerify(() => window.signInDialog.opened)
        }
        if (data.settingsSignIn) {
            window.settingsDialog.signInDialog.open()
            tryVerify(() => window.settingsDialog.signInDialog.opened)
        }
        const all = allObjects(window, []).filter(
            o => o && "sequence" in o && "autoRepeat" in o && "context" in o)
        // The command list's are the Instantiator's own, which no item lists.
        const listed = findChild(window, "commandShortcuts")
        for (let at = 0; listed && at < listed.count; ++at)
            all.push(listed.objectAt(at))
        verify(all.length >= (data.screen === "accounts" ? 15 : 4), "the window's shortcuts were found: " + all.length)
        const shortcuts = all.filter(o => o.enabled)
        const keys = shortcuts.map(o => String(o.sequence ?? "") || String(o.sequences[0]))
        const unique = keys.filter((key, i) => keys.indexOf(key) === i)
        compare(keys.length, unique.length, "enabled shortcuts: " + keys.join(", "))
    }

    // The check above would see a clash.
    function test_the_shortcut_check_sees_a_clash() {
        const first = Qt.createQmlObject('import QtQuick; Shortcut { sequence: "Ctrl+Q" }', window.contentItem)
        const second = Qt.createQmlObject('import QtQuick; Shortcut { sequence: "Ctrl+Q" }', window.contentItem)
        // As if declared there: in the item's default property.
        window.contentItem.data.push(first)
        window.contentItem.data.push(second)
        const keys = allObjects(window, []).filter(
            o => o && "sequence" in o && "autoRepeat" in o && "context" in o && o.enabled)
            .map(o => String(o.sequence))
        compare(keys.filter(key => key === "Ctrl+Q").length, 2)
        first.destroy()
        second.destroy()
    }

    // The keys belong to the window again as soon as Settings begins to close.
    function test_keys_right_after_settings() {
        Session.screen = "accounts"
        const list = find("messageList")
        list.forceActiveFocus(Qt.TabFocusReason)
        keySequence("Ctrl+,")
        tryVerify(() => window.settingsDialog.opened)
        keyClick(Qt.Key_Escape)
        verify(window.settingsDialog.visible, "it still fades")
        verify(list.activeFocus, "the focus is back at once")
        verify(findChild(window, "commandShortcuts").listening)
        keySequence("Ctrl+,")
        tryVerify(() => window.settingsDialog.opened, 1000, "and it opens again")
    }

    // --- What M7 brought --------------------------------------------------------------------------

    // Every section has its objects (DESIGN §3.9).
    function test_every_section_of_the_settings_opens() {
        // Once for each time that the window is asked to come to the front.
        for (let time = 0; Qt.platform.pluginName === "offscreen" && time < Settings.sections.length + 2; ++time)
            ignoreWarning("This plugin does not support raise()")
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        for (const section of Settings.sections) {
            window.openSetting(section)
            tryVerify(() => window.settingsDialog.opened)
            compare(window.settingsDialog.section, section)
            const control = { "Accounts": "accountList", "Appearance": "themeCards", "Mail": "conversations",
                              "Rules": "newRule", "Calendar": "weekStart", "Writing": "undoTimes", "Automatic replies": "replyMode",
                              "Notifications": "showNotifications", "Encryption": "askPassphrase",
                              "Import and export": "chooseFiles", "Keyboard": "keyField",
                              "About": "copyDetails" }[section]
            tryVerify(() => findChild(window.settingsDialog.contentItem, control)?.visible, 1000, section)
        }
        // The reminder over the list leads there from any window.
        window.settingsDialog.close()
        tryVerify(() => !window.settingsDialog.visible)
        Notices.repliesPageRequested()
        tryVerify(() => window.settingsDialog.opened)
        compare(window.settingsDialog.section, "Automatic replies")
        // "Every command is in the command palette": it opens in the place of the settings.
        window.settingsDialog.paletteRequested()
        tryVerify(() => !window.settingsDialog.visible)
        compare(Commands.calls, ["command-palette"])
        // The contacts as well, from the replies that go to them only.
        window.openSetting("Automatic replies")
        tryVerify(() => window.settingsDialog.opened)
        window.settingsDialog.contactsRequested()
        tryVerify(() => !window.settingsDialog.visible)
        compare(Commands.calls.slice(-1), ["show-contacts"])
        verify(window.mainScreen.contactsShown)
        window.mainScreen.show("mail")
    }

    // The short form of a rule, over the message it was asked for (DESIGN §3.42 and §3.44).
    function test_a_rule_stays_open_while_the_window_changes() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        const list = find("messageList")
        list.forceActiveFocus(Qt.TabFocusReason)
        RuleEditor.show("like")
        const like = window.ruleDialogs.likeDialog
        tryVerify(() => like.opened)
        verify(!window.mainScreenListens)
        const at = window.activeFocusItem
        for (const width of [Theme.windowMinWidth, 1200, Theme.windowMinWidth]) {
            resizeWindow(width, 700)
            wait(20)
            verify(like.opened && window.activeFocusItem === at, "it has the keyboard")
            verify(find("messageListPane").visible, "the list is behind it")
        }
        keyClick(Qt.Key_Escape)
        tryVerify(() => !like.visible && list.activeFocus)
        verify(window.mainScreenListens)
    }

    function test_the_help_for_mail_links() {
        if (Qt.platform.pluginName === "offscreen")
            ignoreWarning("This plugin does not support raise()")
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        window.mainScreen.mailLinkHelpRequested()
        const help = window.mailLinkHelp
        tryVerify(() => help.opened)
        verify(!window.mainScreenListens, "the list's keys rest")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !help.visible)
        window.openSetting("Mail")
        tryVerify(() => window.settingsDialog.opened)
        window.settingsDialog.mailLinkHelpRequested()
        tryVerify(() => help.opened, 1000, "over the settings")
        help.close()
        window.settingsDialog.close()
    }

    function test_the_card_before_macos_asks() {
        Session.screen = "accounts"
        tryVerify(() => window.mainScreen)
        Notices.warnsOfQuestion = true
        const card = window.keychainCard
        tryVerify(() => card.opened)
        verify(!window.mainScreenListens, "the list's keys rest")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !card.visible)
        verify(window.mainScreenListens)
        verify(find("keyringBar").visible)
    }

    // A link that waits for an account, under the sign-in card.
    function test_a_link_waits_on_the_first_start() {
        Session.screen = "first-start"
        const line = find("mailLinkWaiting")
        verify(!line.visible)
        Notices.waitingText = "Your message to mara.lindqvist@example.com opens when an account is added."
        verify(line.visible)
        const card = window.signInCard
        verify(line.mapToItem(null, 0, 0).y >= card.mapToItem(null, 0, card.height).y)
    }

    // The smallest window is the one DESIGN promises (500 × 560); what does not fit scrolls.
    function test_the_first_start_in_the_smallest_window() {
        Session.screen = "first-start"
        Notices.waitingText = "Your message to mara.lindqvist@example.com opens when an account is added."
        const page = find("firstStartPage")
        const line = find("mailLinkWaiting")
        const card = window.signInCard
        compare(window.minimumHeight, Theme.windowMinHeight)
        window.width = Theme.windowMinWidth
        window.height = Theme.windowMinHeight
        tryVerify(() => page.contentHeight > page.height, 1000, page.contentHeight + " in " + page.height)
        compare(card.mapToItem(page.contentItem, 0, 0).y, 0, "the card begins under the header")
        compare(card.width, page.width, "and fills the window")
        tryCompare(findChild(page, "scrollHandle"), "opacity", 1, 1000, "it says that there is more")
        // The keyboard brings each button on screen, and the wheel the line.
        const first = window.activeFocusItem
        verify(first)
        let steps = 0
        do {
            keyClick(Qt.Key_Tab)
            const item = window.activeFocusItem
            let owner = item
            while (owner && owner !== card)
                owner = owner.parent
            // The header's own buttons are always there.
            if (!owner)
                continue
            const top = item.mapToItem(page, 0, 0).y
            verify(top >= 0 && top + item.height <= page.height, item + " at " + top)
        } while (window.activeFocusItem !== first && ++steps < 20)
        mouseWheel(page, page.width / 2, page.height / 2, 0, -2400)
        tryVerify(() => line.mapToItem(page, 0, line.height).y <= page.height)
        window.height = Theme.windowHeight
        tryCompare(page, "contentY", 0)
        compare(page.contentHeight, page.height)
    }

    // A mail link started my-mail: only its writing window shows, until the main one is wanted.
    function test_the_main_window_waits_until_it_is_wanted() {
        Notices.mainWindow = false
        const waiting = createTemporaryObject(mainComponent, null)
        verify(!waiting.visible)
        Notices.mainWindow = true
        tryVerify(() => waiting.visible)
    }

    function test_the_desktop_s_title_bar() {
        Session.ownTitleBar = false
        compare(window.flags & Qt.FramelessWindowHint, 0)
        compare(window.frameWidth, 0)
        verify(!find("headerTitle").visible)
        Session.ownTitleBar = true
        verify(window.flags & Qt.FramelessWindowHint)
    }
}
