import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The windows as Windows (DESIGN §3.45) and macOS (§3.46) have them. The system's own part is a stand-in here.
TestCase {
    id: testCase

    name: "Systems"
    when: windowShown
    width: 500
    height: 300
    visible: true

    Component { id: mainComponent; Main {} }
    Component { id: titleComponent; WindowTitle { hostWindow: host; width: 480 } }
    Component { id: captionComponent; CaptionButtons { hostWindow: host } }

    QtObject {
        id: host

        property string title: "Budget"
        property int visibility: Window.Windowed
        property Core.WindowChrome chrome: Core.WindowChrome {}
        property list<string> calls: []

        function showMinimized() { calls.push("minimise") }
        function showMaximized() { calls.push("maximise") }
        function showNormal() { calls.push("restore") }
        function close() { calls.push("close") }
        function startSystemMove() { calls.push("move") }
    }

    function init() {
        Session.reset()
        host.calls = []
        host.visibility = Window.Windowed
        host.chrome.menus = 0
        host.chrome.doubleClicks = 0
        host.chrome.maximiseHovered = false
        host.chrome.maximisePressed = false
    }

    function cleanup() {
        Session.reset()
        Commands.calls = []
        Messages.fill()
    }

    function mainOn(system) {
        // Without mail: its list makes the rows out of sight one after another, and complains when it goes meanwhile.
        Messages.showEmpty("inbox")
        Session.system = system
        Session.screen = "accounts"
        const window = createTemporaryObject(mainComponent, null, { width: 1280, height: 700 })
        tryVerify(() => window.visible && window.mainScreen)
        window.requestActivate()
        tryVerify(() => window.active)
        waitForRendering(window.contentItem)
        return window
    }

    function test_the_main_window_on_windows() {
        const window = mainOn("windows")
        const header = findChild(window, "folderToggle").parent
        compare(header.height, 48)
        const close = findChild(window, "closeButton")
        const corner = close.mapToItem(window.contentItem, close.width, 0)
        compare(Qt.size(close.width, close.height), Qt.size(46, 47))
        compare(corner, Qt.point(window.width - window.frameWidth, window.frameWidth), "up to the corner")
        const menu = findChild(window, "mainMenuButton")
        const least = findChild(window, "minimiseButton")
        compare(least.mapToItem(header, 0, 0).x - menu.x - menu.width, 10)
        // Windows is told where the button is, and that the window has a title bar of its own.
        const chrome = window.chrome
        verify(chrome.dresses.length > 0 && chrome.dresses.every(own => own))
        const most = findChild(window, "maximiseButton")
        const place = most.mapToItem(window.contentItem, 0, 0)
        const told = chrome.places[chrome.places.length - 1].place
        compare(Qt.rect(told.x, told.y, told.width, told.height), Qt.rect(place.x, place.y, 46, 47))
        // The corners are the system's, and the line stays.
        verify(!window.rounded)
        chrome.corners = true
        verify(window.rounded)
        compare(window.frameWidth, 1)
        compare(window.color, Theme.window)
        verify(window.flags & Qt.FramelessWindowHint)
    }

    // On a screen with other scaling the button is at other pixels, though nothing in the window has moved.
    function test_windows_is_told_again_where_maximise_is_when_the_scaling_changes() {
        const window = mainOn("windows")
        const last = () => window.chrome.places[window.chrome.places.length - 1]
        const place = last().place
        compare(last().scale, window.devicePixelRatio)
        for (const scaling of [1.5, 1.25, 2]) {
            const before = window.chrome.places.length
            window.scaling = scaling
            compare(window.chrome.places.length, before + 1)
            compare(last(), { place: place, scale: scaling })
        }
        // And with the new one from then on.
        window.width -= 100
        tryVerify(() => last().place.x === place.x - 100)
        compare(last().scale, 2)
    }

    function test_the_main_window_on_a_mac() {
        const window = mainOn("macos")
        const header = findChild(window, "folderToggle").parent
        compare(header.height, 44)
        verify(!findChild(window, "closeButton"), "the system draws them")
        verify(!findChild(window, "mainMenuButton").visible, "the menu bar has it")
        verify(!findChild(header, "headerTitle").visible, "the menu bar says it")
        const folders = findChild(window, "folderToggle")
        const reading = findChild(window, "readingToggle")
        compare(folders.x, 16 + 52 + 4 + 8)
        window.chrome.buttonsEnd = 80
        compare(folders.x, 80 + 4 + 8)
        compare(header.width - reading.x - reading.width, 10)
        compare(window.frameWidth, 0)
        verify(!window.rounded)
        verify(!(window.flags & Qt.FramelessWindowHint))
        verify(window.flags & Qt.ExpandedClientAreaHint)
    }

    function test_a_window_closes_with_its_key_on_a_mac_alone() {
        const window = mainOn("macos")
        // A Mac's ⌘ is Ctrl to Qt.
        keyClick(Qt.Key_W, Qt.ControlModifier)
        tryVerify(() => !window.visible)
        // It comes back as it was, and what is written in it is asked about again.
        window.released = true
        window.show()
        verify(!window.released)
        const other = mainOn("linux")
        keyClick(Qt.Key_W, Qt.ControlModifier)
        wait(20)
        verify(other.visible)
    }

    function test_close_turns_red_on_windows() {
        Session.system = "windows"
        const buttons = createTemporaryObject(captionComponent, testCase)
        const close = findChild(buttons, "closeButton")
        const least = findChild(buttons, "minimiseButton")
        const fill = button => findChild(button, "fill").color
        const sign = button => findChild(button, "icon").color
        mouseMove(close, 10, 10)
        tryCompare(close, "hovered", true)
        compare(fill(close), "#c42b1c")
        compare(sign(close), "#ffffff")
        mouseMove(least, 10, 10)
        tryCompare(least, "hovered", true)
        compare(fill(least), Theme.hover)
        compare(fill(close), Theme.none)
        mouseClick(close)
        mouseClick(least)
        compare(host.calls, ["close", "minimise"])
    }

    function test_windows_tells_of_the_pointer_on_maximise() {
        Session.system = "windows"
        const title = createTemporaryObject(titleComponent, testCase)
        const most = findChild(title, "maximiseButton")
        const fill = findChild(most, "fill")
        host.chrome.maximiseHovered = true
        compare(fill.color, Theme.hover)
        host.chrome.maximisePressed = true
        compare(fill.color, Theme.press)
        host.chrome.maximiseClicked()
        compare(host.calls, ["maximise"])
        host.visibility = Window.Maximized
        compare(most.text, "Restore")
        host.chrome.maximiseClicked()
        compare(host.calls, ["maximise", "restore"])
        // The keyboard reaches it as the others.
        most.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(host.calls.length, 3)
    }

    function test_a_window_opens_no_larger_than_its_screen() {
        Session.room = Qt.size(1024, 720)
        const window = createTemporaryObject(ownComponent, testCase, { firstSize: Qt.size(1280, 800), leastSize: Qt.size(800, 560) })
        compare([window.width, window.height], [1024, 720])
        const small = createTemporaryObject(ownComponent, testCase, { firstSize: Qt.size(900, 680), leastSize: Qt.size(0, 0) })
        compare([small.width, small.height], [900, 680])
        // What the user makes of it stays, whatever the title bar.
        small.width = 700
        Session.ownTitleBar = false
        compare(small.width, 700)
    }

    // Qt adds the title bar's height above it, and leaves a large window at the screen's upper edge: it would begin beyond it.
    function test_a_window_on_a_mac_has_its_place_from_us() {
        Session.system = "macos"
        Session.room = Qt.size(1024, 674)
        const large = createTemporaryObject(ownComponent, testCase, { firstSize: Qt.size(1280, 800), leastSize: Qt.size(500, 560) })
        compare([large.x, large.y, large.width, large.height], [0, 24 + 28, 1024, 674 - 28])
        compare([large.minimumWidth, large.minimumHeight], [500, 560])
        const small = createTemporaryObject(ownComponent, testCase, { firstSize: Qt.size(624, 474), leastSize: Qt.size(0, 0) })
        compare([small.x, small.y, small.width, small.height], [200, 24 + 100 + 28, 624, 474 - 28])
        Session.system = "linux"
        verify(!createTemporaryObject(ownComponent, testCase, { firstSize: Qt.size(624, 474), leastSize: Qt.size(0, 0) }).placed)
    }

    // A laptop's 1366 × 768 at 200 %: less room than the window may be made small elsewhere.
    function test_a_window_fits_a_screen_smaller_than_its_least_size() {
        for (const system of ["linux", "windows", "macos"]) {
            Session.system = system
            Session.room = Qt.size(683, 384)
            const window = createTemporaryObject(ownComponent, testCase, { firstSize: Qt.size(1280, 800), leastSize: Qt.size(800, 560) })
            // What Qt adds above it on a Mac is not there in these tests.
            const added = system === "macos" ? 28 : 0
            compare([window.width, window.height], [683, 384 - added], system)
            compare([window.minimumWidth, window.minimumHeight], [683, 384 - added], system)
            Session.room = Qt.size(1024, 500)
            const low = createTemporaryObject(ownComponent, testCase, { firstSize: Qt.size(1280, 800), leastSize: Qt.size(800, 560) })
            compare([low.width, low.height], [1024, 500 - added], system)
            compare([low.minimumWidth, low.minimumHeight], [800, 500 - added], system)
            Session.room = Qt.size(1920, 1032)
            // Moved to a larger screen, it may no longer be made that small.
            compare(low.leastOn(1920, 1080), Qt.size(800, 560))
            compare(low.leastOn(0, 0), Qt.size(800, 560), "no screen is known")
        }
    }

    Component {
        id: shownComponent

        OwnWindow {
            // Where it was when it began to show: only then is it made with that place.
            property point shownAt: Qt.point(-1, -1)

            firstSize: Qt.size(624, 474)
            leastSize: Qt.size(0, 0)
            visible: true
            onVisibleChanged: shownAt = Qt.point(x, y)
        }
    }

    function test_a_window_on_a_mac_has_its_place_before_it_shows() {
        Session.system = "macos"
        Session.room = Qt.size(1024, 674)
        const window = createTemporaryObject(shownComponent, testCase)
        compare(window.shownAt, Qt.point(200, 152))
    }

    Component {
        id: ownComponent

        OwnWindow {}
    }

    function test_the_title_area_data() {
        return [
            { tag: "linux", height: 44, menus: 0, asked: 0, calls: ["maximise"] },
            { tag: "windows", height: 48, menus: 1, asked: 0, calls: ["maximise"] },
            { tag: "macos", height: 44, menus: 0, asked: 1, calls: [] },
        ]
    }
    function test_the_title_area(data) {
        Session.system = data.tag
        const title = createTemporaryObject(titleComponent, testCase)
        compare(title.height, data.height)
        const words = findChild(title, "windowTitle")
        fuzzyCompare(words.mapToItem(title, words.width / 2, 0).x, title.width / 2, 1)
        mouseClick(title, 60, 20, Qt.RightButton)
        compare(host.chrome.menus, data.menus)
        // Qt Test's clicks never make a double tap (tst_Main.qml).
        const taps = findChild(title, "titleTapHandler")
        let point = null
        taps.tapped.connect(where => { point = where })
        mouseClick(title, 60, 20)
        tryVerify(() => point !== null)
        taps.doubleTapped(point, Qt.LeftButton)
        compare(host.chrome.doubleClicks, data.asked)
        compare(host.calls, data.calls)
    }

    function test_a_contrast_theme_takes_every_colour() {
        Session.system = "windows"
        Session.contrastTheme = true
        const colours = [Session.contrastWindow, Session.contrastWindowText, Session.contrastHighlight, Session.contrastHighlightText,
                         Session.contrastHotlight, Session.contrastGrayText, Theme.none].map(String)
        for (const name of ["window", "pane", "raised", "border", "borderStrong", "text", "textSoft", "muted", "faint", "accent",
                            "accentFill", "accentFillHover", "accentOn", "controlOn", "link", "selection", "selectionInactive",
                            "avatar", "textMarked", "textMarkedOn", "positive", "warning", "negative", "scrim", "shadowPopupColor"])
            verify(colours.includes(String(Theme[name])), name + " " + Theme[name])
        compare(Theme.focusRingOffset, 2)
        compare(Theme.floatingFrame, 2)
        const buttons = createTemporaryObject(captionComponent, testCase)
        const close = findChild(buttons, "closeButton")
        mouseMove(close, 10, 10)
        tryCompare(close, "hovered", true)
        compare(findChild(close, "fill").color, Session.contrastHighlight)
        compare(findChild(close, "icon").color, Session.contrastHighlightText)
        // Of several beside each other, the chosen one is not like the rest.
        for (const component of [chipsComponent, optionsComponent]) {
            const group = createTemporaryObject(component, testCase)
            const [chosen, other] = group.contentItem.children
            tryVerify(() => Qt.colorEqual(chosen.color, Session.contrastHighlight))
            compare(other.color, Theme.none)
        }
    }

    function test_a_contrast_theme_shows_what_is_chosen_and_where_a_file_goes() {
        Session.system = "windows"
        const cards = createTemporaryObject(cardsComponent, testCase)
        const lines = () => cards.contentItem.children.filter(card => card.border).slice(0, 2).map(card => card.border.width)
        const field = createTemporaryObject(dropComponent, testCase, { width: 300 })
        const frame = findChild(field, "dropFrame")
        verify(!field.taking)
        for (const [theme, chosen] of [[false, 1], [true, 2]]) {
            Session.contrastTheme = theme
            tryCompare(cards, "currentIndex", 0)
            compare(lines(), [chosen, 1])
            field.taking = false
            compare(frame.line, 1)
            field.taking = true
            compare(frame.line, chosen)
        }
        // The circle of a card's title is an outline then.
        const title = createTemporaryObject(cardTitleComponent, testCase)
        compare(findChild(title, "statusCircle").border.width, 1)
        Session.contrastTheme = false
        compare(findChild(title, "statusCircle").border.width, 0)
    }

    Component {
        id: cardsComponent

        ChoiceCards { width: 300; labels: ["One", "Two"]; notes: ["", ""] }
    }
    Component {
        id: dropComponent

        DropField {}
    }
    Component {
        id: cardTitleComponent

        CardTitle { glyph: "check"; title: "Added" }
    }
    Component {
        id: chipsComponent

        ChipGroup { labels: ["All", "Unread"] }
    }
    Component {
        id: optionsComponent

        OptionGroup { labels: ["Small", "Large"] }
    }

    function test_the_mac_s_own_keys() {
        const press = (key, modifiers) => ({ key: key, modifiers: modifiers })
        const all = [
            ["opensMenu", press(Qt.Key_Return, Qt.MetaModifier), press(Qt.Key_Return, Qt.ControlModifier)],
            ["chooses", press(Qt.Key_Enter, Qt.ControlModifier), press(Qt.Key_Enter, Qt.NoModifier)],
            ["deletes", press(Qt.Key_Backspace, Qt.NoModifier), press(Qt.Key_Backspace, Qt.MetaModifier)],
            ["pastesPlain", press(Qt.Key_V, Qt.ControlModifier | Qt.ShiftModifier | Qt.AltModifier), press(Qt.Key_V, Qt.ControlModifier)],
        ]
        for (const [name, own, other] of all) {
            Session.system = "macos"
            verify(OwnKeys[name](own), name)
            verify(!OwnKeys[name](other), name)
            Session.system = "windows"
            verify(!OwnKeys[name](own), name)
        }
    }
}
