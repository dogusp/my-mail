import QtQuick
import QtQuick.Controls.Basic as Basic
import QtTest
import MyMail

// The controls the main window brought: ChipGroup, TabGroup, LinkButton, SegmentButton,
// SearchField, Splitter, ScrollBar, SelectionFill, PlaceholderBar, MenuLabel, and the parts added
// to Button and MenuItem.
TestCase {
    id: testCase

    name: "MainControls"
    width: 700
    height: 400
    visible: true
    when: windowShown

    Component { id: chipsComponent; ChipGroup { x: 10; y: 10; labels: ["All", "Unread", "Flagged"] } }
    Component { id: tabsComponent; TabGroup { x: 10; y: 10; width: 300; labels: ["Focused", "Other · 3"] } }
    Component { id: linkComponent; LinkButton { x: 10; y: 10; text: "Sign in" } }
    Component { id: segmentComponent; SegmentButton { x: 10; y: 10; iconName: "mail"; text: "Mail"; shortcut: "Ctrl+1" } }
    Component { id: searchComponent; SearchField { x: 10; y: 10; placeholderText: "Search mail and people"; keys: "Ctrl E" } }
    Component { id: fillComponent; SelectionFill { width: 100; height: 30 } }
    Component { id: barComponent; PlaceholderBar { part: 0.55; space: 200 } }
    Component { id: buttonComponent; Button { x: 10; y: 10; iconName: "pencil"; text: "New mail"; shortcut: "Ctrl+N" } }
    Component { id: spyComponent; SignalSpy {} }
    Component {
        id: splitterComponent

        Item {
            id: host

            property real size: 240
            property alias splitter: bar

            width: 600
            height: 200

            Splitter {
                id: bar

                x: host.size - Math.floor(width / 2)
                height: parent.height
                name: "Folder list width"
                size: host.size
                minimum: 200
                maximum: 360
                initial: 240
                onMoved: (size) => host.size = size
            }
        }
    }
    Component {
        id: scrollComponent

        Flickable {
            id: flick

            property alias bar: scrollBar

            width: 200
            height: 200
            contentHeight: 20000
            Basic.ScrollBar.vertical: ScrollBar { id: scrollBar }
        }
    }
    Component {
        id: menuComponent

        Menu {
            name: "Sort and view"
            property int runs: 0

            MenuLabel { text: "Sort by" }
            MenuItem { text: "Date"; markable: true; marked: true }
            MenuItem { text: "From"; markable: true; onTriggered: runs += 1 }
        }
    }

    Component {
        id: tapRecorderComponent

        Connections {
            required property TapHandler handler
            property int taps: 0
            property var lastPoint

            target: handler

            function onTapped(eventPoint, button) {
                taps += 1
                lastPoint = eventPoint
            }
        }
    }

    function cleanup() {
        Session.reset()
    }

    function make(component, properties) {
        const made = createTemporaryObject(component, testCase, properties ?? {})
        verify(made)
        waitForRendering(testCase)
        return made
    }

    function spy(target, name) {
        return createTemporaryObject(spyComponent, testCase, { target: target, signalName: name })
    }

    function choices(group) {
        return group.contentItem.children.filter(child => child.index !== undefined)
    }

    // --- ChipGroup and TabGroup --------------------------------------------------------------------

    function test_groups_data() {
        return [{ tag: "chips, light", component: chipsComponent, dark: false, role: Accessible.RadioButton },
                { tag: "chips, dark", component: chipsComponent, dark: true, role: Accessible.RadioButton },
                { tag: "tabs, light", component: tabsComponent, dark: false, role: Accessible.PageTab },
                { tag: "tabs, dark", component: tabsComponent, dark: true, role: Accessible.PageTab }]
    }

    function test_groups(data) {
        Session.dark = data.dark
        const group = make(data.component)
        const chosen = spy(group, "chosen")
        const items = choices(group)
        compare(items.length, group.labels.length)
        compare(items[0].Accessible.role, data.role)
        compare(items[1].Accessible.name, group.labels[1])
        // A click asks for another one, and not for the one that is current.
        mouseClick(items[0])
        compare(chosen.count, 0)
        mouseClick(items[1])
        compare(chosen.count, 1)
        compare(chosen.signalArguments[0][0], 1)
        compare(group.currentIndex, 0, "the owner of the state changes it")
        verify(!findChild(items[0], "focusRing").visible, "a click shows no ring")
        group.currentIndex = 1
        verify(items[1].current && !items[0].current)
        // The keys: one Tab stop, arrows, Home, End; they stop at the ends.
        testCase.forceActiveFocus()
        group.forceActiveFocus(Qt.TabFocusReason)
        verify(findChild(items[1], "focusRing").visible)
        const last = group.labels.length - 1
        group.currentIndex = last
        chosen.clear()
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_End)
        compare(chosen.count, 0)
        keyClick(Qt.Key_Left)
        compare(chosen.signalArguments[0][0], last - 1)
        keyClick(Qt.Key_Up)
        compare(chosen.signalArguments[1][0], last - 1)
        keyClick(Qt.Key_Home)
        compare(chosen.signalArguments[2][0], 0)
        group.currentIndex = 0
        keyClick(Qt.Key_Down)
        compare(chosen.signalArguments[3][0], 1)
        const before = chosen.count
        keyClick(Qt.Key_Right, Qt.ControlModifier)
        compare(chosen.count, before, "with Ctrl held the arrows are not ours")
        group.enabled = false
        mouseClick(items[1])
        compare(chosen.count, before)
    }

    function test_chip_look_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_chip_look(data) {
        Session.dark = data.dark
        const chips = make(chipsComponent)
        const [on, off] = choices(chips)
        tryVerify(() => Qt.colorEqual(on.color, Theme.selection))
        compare(on.height, Theme.controlSm)
        compare(on.radius, Theme.controlSm / 2)
        verify(Qt.colorEqual(on.border.color, Theme.accent))
        verify(Qt.colorEqual(off.border.color, Theme.border))
        const words = item => item.children.find(child => child.text !== undefined)
        verify(Qt.colorEqual(words(on).color, Theme.text))
        verify(Qt.colorEqual(words(off).color, Theme.muted))
        compare(words(off).font.pixelSize, Theme.textSm)
        compare(words(off).font.weight, Theme.weightMedium)
        mouseMove(off, 5, 5)
        tryVerify(() => Qt.colorEqual(findChild(off, "chipOverlay").color, Theme.hover))
        chips.enabled = false
        verify(Qt.colorEqual(words(off).color, Theme.faint))
    }

    function test_chips_wrap_when_narrow() {
        const chips = make(chipsComponent)
        const wide = chips.implicitHeight
        chips.width = 120
        tryVerify(() => chips.implicitHeight >= 2 * wide)
        for (const chip of choices(chips))
            verify(chip.x + chip.width <= 120, chip.modelData)
    }

    function test_tab_look() {
        const tabs = make(tabsComponent)
        const [on, off] = choices(tabs)
        const width = off.width
        verify(findChild(on, "tabUnderline").visible)
        verify(!findChild(off, "tabUnderline").visible)
        compare(findChild(on, "tabUnderline").height, Theme.tabUnderline)
        verify(Qt.colorEqual(findChild(on, "tabUnderline").color, Theme.accent))
        compare(findChild(on, "tabLabel").font.weight, Theme.weightSemiBold)
        verify(Qt.colorEqual(findChild(off, "tabLabel").color, Theme.muted))
        tabs.currentIndex = 1
        compare(off.width, width, "choosing a tab moves nothing")
        compare(findChild(tabs, "tabLine").width, tabs.width)
        compare(tabs.Accessible.role, Accessible.PageTabList)
    }

    // --- LinkButton ----------------------------------------------------------------------------------

    function test_link() {
        const link = make(linkComponent)
        const clicked = spy(link, "clicked")
        compare(link.Accessible.role, Accessible.Link)
        verify(link.height >= 24, "a target at least 24 tall")
        verify(Qt.colorEqual(link.contentItem.color, Theme.link))
        verify(!link.font.underline)
        mouseMove(link, 5, 10)
        tryVerify(() => link.font.underline)
        verify(Qt.colorEqual(link.contentItem.color, Theme.accentHover))
        mouseClick(link)
        compare(clicked.count, 1)
        verify(!link.activeFocus, "a click takes no focus")
        link.forceActiveFocus(Qt.TabFocusReason)
        verify(findChild(link, "focusRing").visible)
        for (const [step, key] of [Qt.Key_Return, Qt.Key_Enter, Qt.Key_Space].entries()) {
            keyClick(key)
            tryCompare(clicked, "count", step + 2)
        }
        link.small = true
        link.strong = true
        compare(link.font.pixelSize, Theme.textSm)
        compare(link.font.weight, Theme.weightMedium)
        link.enabled = false
        verify(Qt.colorEqual(link.contentItem.color, Theme.faint))
    }

    // --- SegmentButton ---------------------------------------------------------------------------------

    function test_segment_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_segment(data) {
        Session.dark = data.dark
        const segment = make(segmentComponent)
        const clicked = spy(segment, "clicked")
        compare(segment.height, Theme.control)
        verify(Qt.colorEqual(segment.background.color, Theme.none))
        verify(Qt.colorEqual(segment.inkColor, Theme.textSoft))
        segment.current = true
        verify(Qt.colorEqual(segment.background.color, Theme.selection))
        verify(Qt.colorEqual(segment.background.border.color, Theme.accent))
        compare(segment.background.border.width, Theme.borderWidth)
        verify(Qt.colorEqual(segment.inkColor, Theme.text))
        verify(segment.Accessible.checked)
        compare(segment.Accessible.description, "Shortcut: Ctrl+1")
        mouseClick(segment)
        compare(clicked.count, 1)
        verify(!segment.activeFocus)
        segment.forceActiveFocus(Qt.TabFocusReason)
        verify(findChild(segment, "focusRing").visible)
        keyClick(Qt.Key_Return)
        tryCompare(clicked, "count", 2)
        keyClick(Qt.Key_Enter)
        tryCompare(clicked, "count", 3)
        segment.enabled = false
        verify(Qt.colorEqual(segment.inkColor, Theme.faint))
        verify(Qt.colorEqual(findChild(segment, "stateOverlay").color, Theme.none))
    }

    // --- SearchField --------------------------------------------------------------------------------------

    function test_search() {
        const field = make(searchComponent)
        compare(field.height, Theme.controlMd)
        compare(field.width, Theme.searchWidth)
        const placeholder = findChild(field, "searchPlaceholder")
        verify(placeholder.visible)
        verify(Qt.colorEqual(placeholder.color, Theme.muted))
        const kbd = field.background.children.find(child => child.keys !== undefined)
        verify(kbd.visible)
        compare(kbd.keys, "Ctrl E")
        verify(field.Accessible.searchEdit)
        compare(field.Accessible.name, "Search mail and people")
        field.forceActiveFocus(Qt.TabFocusReason)
        verify(findChild(field, "focusRing").visible)
        keyClick(Qt.Key_B)
        compare(field.text, "b")
        verify(!placeholder.visible && !kbd.visible)
        field.enabled = false
        field.text = ""
        verify(Qt.colorEqual(placeholder.color, Theme.faint))
        verify(Qt.colorEqual(field.background.color, Theme.none))
    }

    // --- Splitter ------------------------------------------------------------------------------------------

    function test_splitter_drag() {
        const host = make(splitterComponent)
        const bar = host.splitter
        compare(bar.width, Theme.splitterZone)
        const line = findChild(bar, "splitterLine")
        compare(line.width, Theme.splitterLine)
        compare(bar.x + line.x, 240)
        mousePress(bar, 3, 100)
        for (let step = 1; step <= 12; ++step)
            mouseMove(host, 240 + step * 5, 100)
        verify(findChild(bar, "splitterMark").visible)
        mouseRelease(host, 300, 100)
        compare(host.size, 300)
        verify(!findChild(bar, "splitterMark").visible)
        mousePress(bar, 3, 100)
        for (let step = 1; step <= 12; ++step)
            mouseMove(host, 300 + step * 20, 100)
        mouseRelease(host, 540, 100)
        compare(host.size, 360, "never past the largest")
    }

    // Qt Test's clicks are never close enough in time for a double tap (tst_Main says why), so
    // it is emitted here.
    function test_splitter_double_click() {
        const host = make(splitterComponent, { size: 320 })
        const taps = host.splitter.data.find(child => child.objectName === "splitterTaps")
        verify(taps)
        const recorder = createTemporaryObject(tapRecorderComponent, testCase, { handler: taps })
        mouseClick(host.splitter, 3, 100)
        tryCompare(recorder, "taps", 1)
        compare(host.size, 320, "one tap does nothing")
        taps.doubleTapped(recorder.lastPoint, Qt.LeftButton)
        compare(host.size, 240)
    }

    function test_splitter_keys() {
        const host = make(splitterComponent)
        const bar = host.splitter
        compare(bar.Accessible.role, Accessible.Splitter)
        compare(bar.Accessible.name, "Folder list width")
        bar.forceActiveFocus(Qt.TabFocusReason)
        verify(findChild(bar, "splitterMark").visible)
        keyClick(Qt.Key_Right)
        compare(host.size, 240 + Theme.splitterStep)
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Left)
        compare(host.size, 240 - Theme.splitterStep)
        keyClick(Qt.Key_Home)
        compare(host.size, 200)
        const moved = spy(bar, "moved")
        keyClick(Qt.Key_Left)
        compare(moved.count, 0, "nothing is asked for at the end")
        keyClick(Qt.Key_End)
        compare(host.size, 360)
        keyClick(Qt.Key_Return)
        compare(host.size, 240)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Enter)
        compare(host.size, 240)
    }

    // Where it stands is said, once for a held key's last step.
    function test_splitter_says_its_size() {
        const host = make(splitterComponent)
        const bar = host.splitter
        const said = []
        bar.announced.connect(text => said.push(text))
        verify(bar.Accessible.description.startsWith("240 wide"))
        bar.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Right)
        tryVerify(() => said.length > 0)
        compare(said[said.length - 1], (240 + Theme.splitterStep) + " wide")
        verify(bar.Accessible.description.startsWith((240 + Theme.splitterStep) + " wide"))
    }

    // --- ScrollBar ----------------------------------------------------------------------------------------------

    function test_scroll_bar() {
        const flick = make(scrollComponent)
        const handle = flick.bar.contentItem
        compare(flick.bar.width, Theme.scrollBarWidth)
        compare(handle.width, Theme.scrollBarHandle)
        verify(Math.round(handle.height) >= Theme.scrollBarMinHandle, "long content keeps a handle to grab")
        compare(handle.opacity, 0)
        mouseMove(flick, flick.width - 4, 150)
        tryCompare(handle, "opacity", 1)
        mousePress(flick, flick.width - 5, 150)
        mouseMove(flick, flick.width - 5, 160)
        mouseMove(flick, flick.width - 5, 190)
        verify(flick.contentY > 10000)
        mouseRelease(flick, flick.width - 5, 190)
        mouseMove(testCase, 500, 300)
        wait(Theme.scrollBarHideDelay / 2)
        verify(handle.opacity > 0, "it waits before it goes")
        tryCompare(handle, "opacity", 0, 3000)
        flick.contentHeight = 100
        verify(!flick.bar.visible, "nothing to scroll, nothing to show")
        verify(!flick.bar.activeFocusOnTab)
    }

    // --- The small ones --------------------------------------------------------------------------------------------

    function test_selection_fill_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_selection_fill(data) {
        Session.dark = data.dark
        const fill = make(fillComponent)
        const shape = findChild(fill, "selectionShape")
        verify(Qt.colorEqual(fill.color, Theme.accent))
        verify(Qt.colorEqual(shape.color, Theme.selection))
        compare(shape.x, Theme.selectionBar)
        fill.content = true
        verify(Qt.colorEqual(shape.color, Theme.accentFill))
        verify(Qt.colorEqual(fill.color, Theme.accent), "the bar stays")
        fill.windowActive = false
        verify(Qt.colorEqual(shape.color, Theme.selectionInactive))
    }

    function test_placeholder_bar() {
        const bar = make(barComponent)
        compare(bar.width, 110)
        compare(bar.height, Theme.placeholderBarSmall)
        verify(Qt.colorEqual(bar.color, Theme.selectionInactive))
        verify(bar.Accessible.ignored)
    }

    function test_button_with_an_icon() {
        const button = make(buttonComponent)
        const icon = findChild(button, "icon")
        verify(icon.visible)
        compare(button.Accessible.description, "Shortcut: Ctrl+N")
        // The icon and the words are centred together, 8 px apart, also in a wide button.
        button.width = 300
        const label = button.contentItem
        const left = label.x + icon.x
        const wordsLeft = left + icon.width + Theme.space8
        const right = wordsLeft + label.contentWidth
        fuzzyCompare(left, button.width - right, 1.5)
        button.iconName = ""
        verify(!icon.visible)
        compare(label.leftPadding, 0)
    }

    function test_menu_marks_and_labels() {
        const menu = make(menuComponent)
        menu.openFromKeyboard()
        tryVerify(() => menu.opened)
        const [heading, date, from] = [menu.itemAt(0), menu.itemAt(1), menu.itemAt(2)]
        verify(heading.visible)
        compare(heading.contentItem.text, "Sort by")
        verify(Qt.colorEqual(heading.contentItem.color, Theme.muted))
        verify(date.activeFocus, "the keys start on the first item, not on the heading")
        verify(findChild(date, "mark").visible)
        verify(!findChild(from, "mark").visible)
        verify(date.Accessible.checkable && date.Accessible.checked)
        verify(from.Accessible.checkable && !from.Accessible.checked)
        keyClick(Qt.Key_Up)
        verify(date.activeFocus)
        keyClick(Qt.Key_Down)
        verify(from.activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "runs", 1)
        verify(!from.marked, "the owner of the state marks it")
        tryVerify(() => !menu.visible)
    }
}
