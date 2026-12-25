import QtQuick
import QtTest
import MyMail

// The menu style of the whole app (DESIGN §3.10): Menu, MenuItem with its keys, MenuSeparator.
TestCase {
    id: testCase

    name: "Menu"
    width: 600
    height: 400
    visible: true
    when: windowShown

    Component {
        id: menuComponent

        Item {
            id: root

            property alias menu: menu
            property int ran: 0
            property int pressed: 0
            property string last

            function run(text: string) {
                ran++
                last = text
            }

            width: testCase.width
            height: testCase.height

            Button {
                id: opener

                objectName: "opener"
                x: 10
                y: 10
                text: "Open"
                onClicked: root.pressed++
            }

            Menu {
                id: menu

                name: "Account"

                x: 20
                y: 60

                MenuItem {
                    objectName: "first"
                    text: "Sign in again"
                    onTriggered: root.run(text)
                }
                MenuItem {
                    objectName: "disabled"
                    text: "Move up"
                    shortcut: "Alt+Up"
                    enabled: false
                }
                MenuItem {
                    objectName: "keys"
                    text: "Move down"
                    shortcut: "Alt+Down"
                    onTriggered: root.run(text)
                }
                MenuSeparator {
                    objectName: "separator"
                }
                MenuItem {
                    objectName: "remove"
                    text: "Remove from my-mail"
                    destructive: true
                    onTriggered: root.run(text)
                }
            }
        }
    }

    function make() {
        const h = createTemporaryObject(menuComponent, testCase)
        verify(h)
        return h
    }

    function item(h, name) {
        return findChild(h.menu.contentItem, name)
    }

    function init() {
        mouseMove(testCase, testCase.width - 1, testCase.height - 1)
    }

    function cleanup() {
        Session.reset()
    }

    function test_look_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_look(data) {
        Session.dark = data.dark
        const h = make()
        h.menu.open()
        tryVerify(() => h.menu.opened)
        compare(h.menu.width, Theme.menuWidth)
        compare(h.menu.padding, Theme.menuPadding)
        compare(h.menu.contentItem.spacing, Theme.menuGap)
        const surface = h.menu.background
        compare(surface.elevation, FloatingSurface.Popup)
        verify(Qt.colorEqual(surface.shape.color, Theme.raised))
        verify(Qt.colorEqual(surface.shape.border.color, Theme.borderStrong))
        compare(surface.shape.radius, Theme.radiusFloating)
        const shadow = findChild(surface, "shadow")
        verify(Qt.colorEqual(shadow.shadowColor, Theme.shadowPopupColor))
        compare(shadow.shadowVerticalOffset, Theme.shadowPopupOffsetY)
        compare(shadow.shadowBlur, Theme.shadowPopupBlur / Theme.shadowBlurMax)

        const first = item(h, "first")
        compare(first.height, Theme.menuRowHeight)
        compare(first.leftPadding, Theme.space10)
        compare(first.background.radius, Theme.radiusControl)
        verify(Qt.colorEqual(first.labelColor, Theme.text))
        compare(first.Accessible.role, Accessible.MenuItem)

        const keys = item(h, "keys")
        const kbd = keys.contentItem.children[1]
        verify(kbd.visible)
        compare(kbd.keys, "Alt+Down")
        verify(Qt.colorEqual(kbd.border.color, Theme.border))
        compare(kbd.radius, Theme.radiusSmall)
        compare(keys.Accessible.description, "Shortcut: Alt+Down")
        verify(!first.contentItem.children[1].visible, "no keys, no hint")

        const disabled = item(h, "disabled")
        verify(Qt.colorEqual(disabled.labelColor, Theme.faint))
        compare(disabled.contentItem.children[1].children[0].color, Theme.faint)

        const remove = item(h, "remove")
        verify(Qt.colorEqual(remove.labelColor, Theme.negative))
        mouseMove(remove, remove.width / 2, remove.height / 2)
        tryVerify(() => remove.highlighted)
        verify(Qt.colorEqual(remove.labelColor, Theme.negativeHover), "negativeHover under the pointer")
        verify(Qt.colorEqual(remove.background.color, Theme.hover))

        const separator = item(h, "separator")
        compare(separator.height, Theme.borderWidth + 2 * Theme.menuSeparatorMargin)
        verify(Qt.colorEqual(separator.contentItem.color, Theme.border))
    }

    function test_a_click_runs_and_closes() {
        const h = make()
        h.menu.open()
        tryVerify(() => h.menu.opened)
        mouseClick(item(h, "keys"))
        compare(h.ran, 1)
        compare(h.last, "Move down")
        tryVerify(() => !h.menu.visible)
    }

    // The menu only fades then: the second press of a double click must not delete a second message.
    function test_a_double_click_runs_once() {
        const h = make()
        h.menu.open()
        tryVerify(() => h.menu.opened)
        const keys = item(h, "keys")
        mouseClick(keys)
        verify(h.menu.visible)
        mouseClick(keys)
        mouseClick(item(h, "first"))
        compare(h.ran, 1)
        tryVerify(() => !h.menu.visible)
        h.menu.open()
        tryVerify(() => h.menu.opened)
        mouseClick(item(h, "first"))
        compare(h.ran, 2)
    }

    // The pointer lies where the menu opens: the keys go on from their line until it really moves.
    function test_a_resting_pointer_leaves_the_line_to_the_keys() {
        const h = make()
        const first = item(h, "first")
        const place = Qt.point(h.menu.x + 60, 0)
        h.menu.openFromKeyboard()
        tryVerify(() => h.menu.opened)
        const remove = item(h, "remove")
        place.y = remove.mapToItem(testCase, 0, remove.height / 2).y
        mouseMove(testCase, place.x, place.y)
        wait(50)
        verify(first.activeFocus && first.highlighted)
        keyClick(Qt.Key_Down)
        mouseMove(testCase, place.x, place.y)
        wait(50)
        verify(item(h, "keys").activeFocus)
        verify(!remove.highlighted)
        // It moves within the line, and has it.
        mouseMove(testCase, place.x + 4, place.y)
        mouseMove(testCase, place.x + 8, place.y)
        tryVerify(() => remove.highlighted)
        // The keys take over again, and it rests.
        keyClick(Qt.Key_Up)
        verify(item(h, "keys").activeFocus)
        mouseMove(testCase, place.x + 8, place.y)
        wait(50)
        verify(!remove.highlighted)
    }

    function test_a_disabled_item_does_nothing() {
        const h = make()
        h.menu.open()
        tryVerify(() => h.menu.opened)
        mouseClick(item(h, "disabled"))
        compare(h.ran, 0)
        verify(h.menu.visible)
        const disabled = item(h, "disabled")
        mouseMove(disabled, 10, 10)
        wait(Theme.durationFast)
        compare(disabled.background.color.a, 0, "no hover overlay while disabled")
    }

    function test_keyboard() {
        const h = make()
        findChild(h, "opener").forceActiveFocus(Qt.TabFocusReason)
        h.menu.openFromKeyboard()
        tryVerify(() => h.menu.opened)
        const first = item(h, "first")
        tryVerify(() => first.activeFocus)
        verify(first.visualFocus)
        verify(findChild(first, "focusRing").visible, "the ring inside the row")
        verify(findChild(first, "focusRing").inside)
        keyClick(Qt.Key_Down)
        verify(item(h, "keys").activeFocus, "Down skips the disabled item")
        keyClick(Qt.Key_Down)
        verify(item(h, "remove").activeFocus, "and the separator")
        keyClick(Qt.Key_Up)
        verify(item(h, "keys").activeFocus)
        keyClick(Qt.Key_Return)
        compare(h.last, "Move down")
        tryVerify(() => !h.menu.visible)
        tryVerify(() => findChild(h, "opener").activeFocus, 1000, "the focus goes back")
    }

    function test_the_ends_and_tab_data() {
        return [{ tag: "keyboard", keyboard: true }, { tag: "pointer", keyboard: false }]
    }

    // Home and End, and Tab goes the way Down does: a disabled item and a line are passed.
    function test_the_ends_and_tab(data) {
        const h = make()
        const begin = () => {
            if (data.keyboard)
                h.menu.openFromKeyboard()
            else
                h.menu.open()
            tryVerify(() => h.menu.opened)
        }
        begin()
        keyClick(Qt.Key_End)
        verify(item(h, "remove").visualFocus)
        compare(h.menu.currentIndex, 4)
        keyClick(Qt.Key_Tab)
        verify(item(h, "first").visualFocus, "round the end")
        keyClick(Qt.Key_Tab)
        verify(item(h, "keys").visualFocus)
        keyClick(Qt.Key_Backtab)
        verify(item(h, "first").visualFocus)
        keyClick(Qt.Key_Backtab)
        verify(item(h, "remove").visualFocus)
        keyClick(Qt.Key_Home)
        verify(item(h, "first").visualFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.menu.visible)
        begin()
        if (!data.keyboard)
            keyClick(Qt.Key_Tab)
        verify(item(h, "first").visualFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.menu.visible)
        begin()
        keyClick(Qt.Key_Backtab)
        verify(item(h, "remove").visualFocus)
        keyClick(Qt.Key_Down)
        verify(item(h, "remove").visualFocus, "Down stays at the end")
    }

    function test_a_key_while_it_fades_in_moves_from_the_first() {
        const h = make()
        findChild(h, "opener").forceActiveFocus(Qt.TabFocusReason)
        h.menu.openFromKeyboard()
        verify(!h.menu.opened)
        keyClick(Qt.Key_Down)
        verify(item(h, "keys").activeFocus)
        tryVerify(() => h.menu.opened)
        verify(item(h, "keys").visualFocus, "opening does not go back to the first")
    }

    function test_escape_closes() {
        const h = make()
        h.menu.openFromKeyboard()
        tryVerify(() => h.menu.opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.menu.visible)
        compare(h.ran, 0)
    }

    function test_keys_right_after_escape_are_not_the_menu_s() {
        const h = make()
        const opener = findChild(h, "opener")
        opener.forceActiveFocus(Qt.TabFocusReason)
        h.menu.openFromKeyboard()
        tryVerify(() => item(h, "first").activeFocus)
        keyClick(Qt.Key_Escape)
        verify(h.menu.visible, "it still fades")
        verify(opener.activeFocus && opener.visualFocus)
        keyClick(Qt.Key_Space)
        compare(h.pressed, 1, "the button hears it")
        compare(h.ran, 0)
        tryVerify(() => !h.menu.visible)
        verify(opener.activeFocus)
    }

    function test_first_letters_jump() {
        const h = make()
        h.menu.openFromKeyboard()
        tryVerify(() => item(h, "first").activeFocus)
        keyClick("r")
        verify(item(h, "remove").activeFocus)
        verify(item(h, "remove").visualFocus)
        keyClick("m")
        verify(item(h, "keys").activeFocus, "a disabled item is skipped")
        keyClick("m")
        verify(item(h, "keys").activeFocus, "the only enabled M item stays")
        keyClick("x")
        verify(item(h, "keys").activeFocus, "no item, no move")
        keyClick("S")
        verify(item(h, "first").activeFocus, "case does not matter")
        compare(h.ran, 0, "jumping does not run")
    }

    function test_opened_with_the_pointer_nothing_is_highlighted() {
        const h = make()
        h.menu.open()
        tryVerify(() => h.menu.opened)
        verify(!item(h, "first").visualFocus)
        verify(!findChild(item(h, "first"), "focusRing").visible)
    }

    function test_a_long_label_widens_the_menu() {
        const h = make()
        item(h, "first").text = "Sign in again with a very long label that does not fit in 230"
        h.menu.open()
        tryVerify(() => h.menu.opened)
        verify(h.menu.width > Theme.menuWidth)
    }

    // A popup is no item: its own item says its name, also a later one.
    function test_it_says_its_name() {
        const h = make()
        const item = h.menu.contentItem.parent
        compare(item.Accessible.name, "Account")
        h.menu.name = "Folder"
        compare(item.Accessible.name, "Folder")
    }
}
