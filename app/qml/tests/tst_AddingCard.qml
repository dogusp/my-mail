import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Adding an account by its address (DESIGN §3.32 to §3.35), an account's own page and "Which folder is which?",
// driven through the stand-in core objects.
TestCase {
    id: testCase

    name: "AddingCard"
    width: 800
    height: 900
    visible: true
    when: windowShown

    Component {
        id: harness

        FocusScope {
            property alias adding: adding
            property alias signIn: signIn
            property alias account: accountCard
            readonly property AddingCard card: accountCard.addingCard

            width: testCase.width
            height: testCase.height
            focus: true

            Core.AddAccount {
                id: adding
            }
            Core.SignIn {
                id: signIn
            }

            AccountCard {
                id: accountCard

                x: 20
                y: 20
                width: Theme.signInCardWidth
                height: implicitHeight
                focus: true
                adding: adding
                signIn: signIn
            }
        }
    }

    Component {
        id: pageHarness

        FocusScope {
            property alias page: page
            property alias account: account

            width: 580
            height: 600
            focus: true

            Core.AccountPage {
                id: account
            }
            SettingsAccount {
                id: page

                anchors.fill: parent
                account: account
            }
        }
    }

    Component {
        id: rolesHarness

        FocusScope {
            property alias dialog: dialog
            property alias roles: roles

            width: testCase.width
            height: testCase.height
            focus: true

            Core.FolderRoles {
                id: roles
            }
            FolderRolesDialog {
                id: dialog

                roles: roles
            }
        }
    }

    SignalSpy {
        id: spoken

        signalName: "announced"
    }
    SignalSpy {
        id: asked
    }
    SignalSpy {
        id: focusSpy

        signalName: "activeFocusChanged"
    }

    function make(card) {
        const h = createTemporaryObject(harness, testCase)
        verify(h)
        h.forceActiveFocus()
        if (card)
            h.adding.put(card)
        waitForRendering(h)
        return h
    }

    function child(h, name) {
        const found = findChild(h.card, name)
        verify(found, name)
        return found
    }

    // Every part of this name under `item`.
    function parts(item: Item, name: string): var {
        const found = item.objectName === name ? [item] : []
        for (const one of item.children)
            found.push(...parts(one, name))
        return found
    }

    function shows(h, name) {
        const found = findChild(h.card, name)
        return found !== null && found.visible
    }

    function focusName() {
        // A field's own input is called the same everywhere: its field says which it is.
        const item = testCase.Window.window.activeFocusItem
        if (!item)
            return ""
        return item.objectName === "fieldInput" ? item.parent.parent.objectName : item.objectName
    }

    function init() {
        testCase.width = 800
        const window = testCase.Window.window
        window.width = 800
        tryCompare(window.contentItem, "width", 800)
    }

    function cleanup() {
        Session.reset()
    }

    // --- The first card ---------------------------------------------------------------------------

    function test_the_address_comes_first() {
        const h = make()
        verify(shows(h, "welcome"))
        tryCompare(testCase.Window.window.activeFocusItem, "objectName", "fieldInput")
        compare(focusName(), "addressField")
        const field = child(h, "addressField")
        compare(field.label, "Your email address")
        const example = findChild(field, "fieldPlaceholder")
        verify(example.visible)
        compare(example.text, "name@example.com")
        verify(!shows(h, "addingBack"))
        verify(!shows(h, "addingButtons"))
        for (const letter of "alex")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        compare(h.adding.calls, ["start alex"])
        verify(!example.visible, "gone once something is typed")
        const go = child(h, "continueWithAddress")
        compare(go.variant, Button.Primary)
        compare(go.mapToItem(h.card, 0, 0).y, field.input.mapToItem(h.card, 0, 0).y, "beside the field")
        mouseClick(go)
        compare(h.adding.calls, ["start alex", "start alex"])
    }

    // What can't be right is said under the field, which gets the keyboard; the same mistake twice too.
    function test_an_address_without_an_end() {
        const h = make()
        const go = child(h, "continueWithAddress")
        for (let time = 0; time < 2; ++time) {
            go.forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Return)
            tryVerify(() => h.adding.calls.length === time + 1)
            h.adding.put("bad address")
            tryVerify(() => focusName() === "addressField")
            const problem = findChild(child(h, "addressField"), "fieldProblem")
            verify(problem.visible)
            compare(problem.text, "The end is missing: it looks like name@example.com.")
            compare(child(h, "addressField").input.Accessible.description, problem.text)
        }
    }

    function test_the_kinds() {
        const h = make()
        const names = ["Microsoft", "Google", "Yahoo", "iCloud", "Fastmail", "Another server"]
        const buttons = ["microsoft", "google", "yahoo", "icloud", "fastmail", "other"].map(kind => child(h, "kind-" + kind))
        compare(buttons.map(button => button.Accessible.name), names)
        compare(buttons[0].Accessible.description, "365, Outlook.com")
        verify(buttons.every(button => button.height === Theme.kindHeight))
        compare(buttons[0].y, buttons[2].y, "three in a row")
        verify(buttons[3].y > buttons[0].y)
        mouseClick(buttons[2])
        compare(h.adding.calls, ["chooseKind yahoo "])
        compare(child(h, "addressField").label, "Your Yahoo address")
        tryVerify(() => focusName() === "addressField", 1000, "it needs the address first")
        h.account.width = 420
        waitForRendering(h)
        verify(buttons[2].y > buttons[1].y, "two in a row where there is less room")
        verify(buttons.every(button => button.x + button.width <= button.parent.width))
    }

    // Every way through the first card with Tab, in the order it is read.
    function test_tab_through_the_first_card() {
        const h = make()
        tryVerify(() => focusName() === "addressField")
        const order = []
        for (let step = 0; step < 8; ++step) {
            order.push(focusName())
            keyClick(Qt.Key_Tab)
        }
        compare(order, ["addressField", "continueWithAddress", "kind-microsoft", "kind-google", "kind-yahoo",
                        "kind-icloud", "kind-fastmail", "kind-other"])
    }

    // --- Every other card -------------------------------------------------------------------------

    // The parts each card has, its bottom buttons (the primary one first) and links, and what gets the keyboard.
    function test_cards_data() {
        const row = (tag, focus, buttons, links, parts, primary) => ({ tag: tag, focus: focus, buttons: buttons, links: links,
                                                                       parts: parts, primary: primary })
        return [
            row("looking", "button-cancel", ["Cancel"], ["Enter the servers myself"], ["addingBusy", "addingNote"], false),
            row("how gmail", "choices", ["Continue", "Cancel"], [], ["choices", "waysTable", "whyNotOneClick"], true),
            row("app password", "passwordField", ["Add account", "Cancel"],
                ["Turn on 2-Step Verification", "Use your own Google client"], ["step1", "step3", "passwordField", "addingNote"], true),
            row("own client", "openStep1", ["Cancel"], ["Paste the id and the secret instead", "Use an app password instead"],
                ["step5", "clientFile"], false),
            row("paste", "clientIdField", ["Continue", "Cancel"], [], ["clientIdField", "clientSecretField"], true),
            row("client ready", "button-google", ["Sign in with Google", "Cancel"], [], ["clientBox", "addingLines", "addingNote"], true),
            row("at google", "button-cancel", ["Cancel"],
                ["Didn't see a page? Open it again", "Copy the link to use another browser"], ["addingBusy"], false),
            row("browser failed", "button-google-page", ["Try the browser again", "Cancel"], [], ["addingCopyBox", "addingBusy"], true),
            row("others leave", "button-cancel", ["Cancel", "Set it up anyway…"], [], [], false),
            row("not yet", "button-try-again", ["Try again", "Cancel"], [], ["addingNote"], true),
            row("not yet at the server", "button-try-again", ["Try again", "Cancel"], [], ["addingNote"], true),
            row("needs admin", "button-copy", ["Copy message", "Try again"], [], ["addingMessage"], true),
            row("known provider", "passwordField", ["Add account", "Cancel"], ["Change the servers"],
                ["passwordField", "fieldHint", "addingNote"], true),
            row("confirm", "passwordField", ["Add account", "Cancel"], [], ["addingLines", "passwordField"], true),
            row("not found", "goOnButton0", ["Try again"], [], ["goOn0", "goOn1"], false),
            row("inside network", "button-enter-servers", ["Enter the servers", "Try again", "Cancel"], [],
                ["addingText0", "addingText1", "addingLines", "addingNote"], true),
            row("by hand", "incomingHost", ["Add account", "Cancel"], [], ["servers", "addingNote"], true),
            row("checking", "button-cancel", ["Cancel"], [], ["addingLines"], false),
            row("wrong password", "passwordField", ["Try again", "Cancel"], [], ["passwordField", "detailsButton"], true),
            row("trust program", "button-trust", ["Trust it", "Cancel"], [], ["addingCopyBox", "addingNote"], true),
            row("already here", "button-go-to-account", ["Go to it", "Add another account"], [], ["addingAccount"], true),
            row("new password", "passwordField", ["Continue", "Cancel"], [], ["step2", "passwordField", "addingNote"], true),
            row("added", "", [], [], ["addingBusy"], false)
        ]
    }

    readonly property list<string> allParts: ["addingBusy", "addingNote", "choices", "waysTable", "whyNotOneClick", "step1",
        "passwordField", "fieldHint", "clientFile", "clientIdField", "clientSecretField", "clientBox", "addingLines",
        "addingCopyBox", "addingMessage", "goOn0", "servers", "detailsButton", "addingAccount"]

    function test_cards(data) {
        const h = make(data.tag)
        const given = h.adding.cards[data.tag]
        const card = h.card
        const title = findChild(child(h, "addingTitle"), "titleText")
        compare(title.text, given.title)
        for (const part of data.parts)
            verify(shows(h, part), part + " shows")
        for (const part of allParts) {
            // "step1" stands for all its steps.
            const mine = data.parts.some(name => name === part || part === "step1" && name.startsWith("step"))
            verify(mine || !shows(h, part), part + " does not show")
        }
        compare(card.footButtons.map(button => button.text), data.buttons)
        compare(card.footLinks.map(link => link.text), data.links)
        if (data.buttons.length > 0) {
            const first = child(h, "button-" + card.footButtons[0].action)
            compare(first.variant, data.primary ? Button.Primary : Button.Secondary)
        }
        compare(shows(h, "addingBack"), given.canGoBack ?? true)
        if (data.focus.length > 0)
            tryVerify(() => focusName() === data.focus, 1000, focusName() + ", not " + data.focus)
        // Nothing hangs over the card's sides, in either theme and with large words.
        for (const scale of [1, 1.5]) {
            Session.textScale = scale
            waitForRendering(h)
            const content = child(h, "addingContent")
            for (const item of content.children) {
                if (item.visible && item.width > 0)
                    verify(item.x + item.width <= content.width + Theme.textButtonPadding + 1, item + " at " + scale)
            }
        }
    }

    // Each button says what it does under the name the core gave it, from the keyboard too.
    function test_every_button_is_told() {
        const h = make()
        for (const name in h.adding.cards) {
            for (const kind of ["button", "link"]) {
                h.adding.put(name)
                waitForRendering(h)
                const count = kind === "button" ? h.card.footButtons.length : h.card.footLinks.length
                for (let at = 0; at < count; ++at) {
                    h.adding.put(name)
                    const action = (kind === "button" ? h.card.footButtons : h.card.footLinks)[at].action
                    if (action === "use-servers" || action === "use-pasted")
                        continue
                    h.adding.calls = []
                    const control = child(h, kind + "-" + action)
                    control.forceActiveFocus(Qt.TabFocusReason)
                    keyClick(Qt.Key_Space)
                    compare(h.adding.calls, ["press " + action], name)
                }
            }
        }
    }

    function test_choosing_how_to_connect_gmail() {
        const h = make("how gmail")
        const choices = child(h, "choices")
        compare(choices.currentIndex, 0)
        tryVerify(() => choices.activeFocus)
        keyClick(Qt.Key_Down)
        compare(h.adding.calls, ["choose 1"])
        compare(choices.currentIndex, 1)
        const card = findChild(choices, "choiceCard1")
        verify(card.Accessible.checked)
        verify(Qt.colorEqual(card.border.color, Theme.accent))
        compare(card.Accessible.description, "A few more steps, done once. Needed for the calendar and contacts.")
        mouseClick(findChild(choices, "choiceCard0"))
        compare(h.adding.choice, 0)
        compare(findChild(h.card, "way1").Accessible.name, "Calendar and contacts. App password: no. Own client: yes.")
    }

    function test_why_it_is_not_one_click() {
        const h = make("how gmail")
        const button = child(h, "whyNotOneClick")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const popup = findChild(h.card, "whyPopup")
        tryVerify(() => popup.opened)
        compare(popup.width, 326)
        verify(popup.contentItem.Accessible.name.startsWith("Google lets an app sign in with one click"))
        keyClick(Qt.Key_Escape)
        tryVerify(() => !popup.visible)
        verify(h.adding.calls.indexOf("back") < 0, "Esc closed only the note")
        tryVerify(() => button.activeFocus)
    }

    function test_the_steps() {
        const h = make("app password")
        const first = child(h, "step1")
        compare(first.Accessible.name, "1. Open Google’s app password page")
        compare(first.Accessible.description, "Sign in with the same Gmail address if it asks.")
        compare(first.button.Accessible.name, "Open Google’s app password page")
        mouseClick(first.button)
        compare(h.adding.calls, ["openStep 0"])
        const second = child(h, "step2")
        verify(!second.button.visible)
        const strong = findChild(second, "strongWord")
        compare(strong.text, "my-mail")
        compare(strong.font.weight, Theme.weightSemiBold)
    }

    // The password is dots until the eye is pressed, and it is announced as protected.
    function test_the_password_field() {
        const h = make("app password")
        const field = child(h, "passwordField")
        tryVerify(() => field.input.activeFocus)
        for (const letter of "abcd")
            keyClick(letter)
        compare(field.input.echoMode, TextInput.Password)
        verify(field.input.Accessible.passwordEdit)
        const eye = findChild(field, "showPassword")
        compare(eye.Accessible.name, "Show the password")
        keyClick(Qt.Key_Tab)
        verify(eye.activeFocus)
        keyClick(Qt.Key_Space)
        compare(field.input.echoMode, TextInput.Normal)
        verify(eye.Accessible.checked)
        // The window loses the keyboard: nobody finds a password standing there.
        eye.checked = true
        field.windowActiveChanged()
        compare(field.revealed, field.windowActive)
        field.input.forceActiveFocus()
        keyClick(Qt.Key_Return)
        compare(h.adding.calls, ["press sign-in with a password"])
        // It stays while it is wrong, and is gone with the first card.
        h.adding.put("wrong password")
        compare(field.text, "abcd")
        h.adding.put("address")
        compare(field.text, "")
    }

    // A password may go to two names: both stand out in the sentence, however long they are.
    function test_the_names_a_password_goes_to_stand_out() {
        const h = make("confirm")
        const words = child(h, "addingWords")
        const strong = () => parts(words, "strongWord").map(label => label.text)
        verify(words.visible)
        compare(strong(), ["example.net"])
        compare(words.Accessible.name, h.adding.text)
        verify(!findChild(h.card, "addingText0"), "it stands there once")
        h.adding.put("confirm two")
        compare(strong(), ["example.net", "example.com"])
        for (const label of parts(words, "strongWord"))
            compare(label.font.weight, Theme.weightSemiBold)
        const long = "a".repeat(60) + "." + "b".repeat(60) + ".example"
        h.adding.words = h.adding.sentence("It is at", [long, "."], "Go on.")
        waitForPolish(words)
        const name = parts(words, "strongWord")[0]
        verify(name.lineCount > 1)
        verify(name.mapToItem(words, name.width, 0).x <= words.width)
        h.adding.put("app password")
        verify(!words.visible)
    }

    // The eye is for the password it was pressed for: the next one starts hidden.
    function test_every_new_password_starts_hidden() {
        const h = make("app password")
        const field = child(h, "passwordField")
        const eye = findChild(field, "showPassword")
        function reveal(what: string) {
            compare(field.input.echoMode, TextInput.Password, what)
            eye.checked = true
            compare(field.input.echoMode, TextInput.Normal, what)
        }
        reveal("at first")
        // Back, and on again.
        h.adding.put("address")
        h.adding.put("app password")
        reveal("after Back")
        // Wrong, on the same card.
        h.adding.fieldProblem = "Not accepted for this user name"
        reveal("after a wrong one")
        h.adding.fieldProblem = ""
        h.adding.fieldProblem = "Not accepted for this user name"
        reveal("after a second wrong one")
        // Another account, on the same card.
        h.adding.fieldLabel = "Password for sam@example.com"
        reveal("for another account")
        // Another card with the same field.
        h.adding.put("wrong password")
        reveal("on another card")
        // The servers have fields of their own.
        h.adding.put("by hand")
        const typed = child(h, "incomingPassword")
        findChild(typed, "showPassword").checked = true
        compare(typed.input.echoMode, TextInput.Normal)
        h.adding.put("address")
        h.adding.put("by hand")
        compare(typed.input.echoMode, TextInput.Password)
        // And one's own client has a secret.
        h.adding.put("paste")
        const secret = child(h, "clientSecretField")
        findChild(secret, "showPassword").checked = true
        compare(secret.input.echoMode, TextInput.Normal)
        h.adding.put("own client")
        h.adding.put("paste")
        compare(secret.input.echoMode, TextInput.Password)
    }

    function test_ones_own_client() {
        const h = make("own client")
        const file = child(h, "clientFile")
        file.button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(h.adding, "calls", ["press choose-file"])
        file.dropped("file:///home/alex/client_secret.json")
        compare(h.adding.calls[1], "useFile file:///home/alex/client_secret.json")
        h.adding.put("paste")
        tryVerify(() => focusName() === "clientIdField")
        child(h, "clientIdField").text = "1234567890-example.apps.googleusercontent.com"
        child(h, "clientSecretField").text = "secret"
        compare(child(h, "clientSecretField").input.echoMode, TextInput.Password)
        h.adding.calls = []
        keyClick(Qt.Key_Return)
        compare(h.adding.calls, ["useClient 1234567890-example.apps.googleusercontent.com with a secret"])
        // The wrong one of the two is marked and gets the keyboard; the other stays as typed.
        h.adding.fieldProblem = "This can't be a client secret: it has no spaces. Copy it once more."
        h.adding.wrongField = "client-secret"
        tryVerify(() => focusName() === "clientSecretField")
        verify(child(h, "clientSecretField").invalid)
        verify(!child(h, "clientIdField").invalid)
        verify(child(h, "clientIdField").text.length > 0)
        h.adding.put("client ready")
        mouseClick(child(h, "changeClient"))
        compare(h.adding.calls[1], "press own-client")
    }

    function test_the_servers_by_hand() {
        const h = make("by hand")
        const servers = child(h, "servers")
        compare(child(h, "incomingHost").text, "imap.example.org")
        verify(!child(h, "outgoingUser").visible, "the same for both")
        child(h, "incomingPassword").text = "secret"
        child(h, "outgoingPort").input.forceActiveFocus()
        keyClick(Qt.Key_Return)
        compare(h.adding.calls, ["useServers imap.example.org:993 alex@example.org with a password, "
                                 + "smtp.example.org:465 alex@example.org with a password, same true"])
        // A user name and password of its own, and the other way to begin.
        const same = child(h, "sameSignIn")
        same.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(child(h, "outgoingUser").visible)
        const encryption = child(h, "outgoingEncryption")
        compare(encryption.choices, ["From the start", "STARTTLS"])
        encryption.chosen(1)
        compare(encryption.currentIndex, 1)
        h.adding.calls = []
        mouseClick(child(h, "button-use-servers"))
        compare(h.adding.calls, ["useServers imap.example.org:993 alex@example.org with a password, "
                                 + "smtp.example.org:465 starttls alex@example.org, same false"])
        // Another port answers: that is said under the port, which gets the keyboard.
        h.adding.put("checking")
        h.adding.put("other port")
        tryVerify(() => focusName() === "outgoingPort")
        compare(child(h, "outgoingPort").problem, "Nothing answers there. Port 587 does.")
        compare(child(h, "incomingPassword").text, "secret", "what was typed stays")
        // Marked while the fields are there: nothing typed is lost.
        child(h, "incomingHost").text = "imap"
        const form = h.adding.servers("")
        form.incoming.hostProblem = "Enter the server's name, like imap.example.com."
        h.adding.form = form
        compare(child(h, "incomingHost").text, "imap")
        verify(child(h, "incomingHost").invalid)
        verify(servers.visible)
    }

    // --- In a narrow window (§3.44) ---------------------------------------------------------------------

    function makeNarrow(card) {
        const window = testCase.Window.window
        window.width = 500
        tryCompare(window.contentItem, "width", 500)
        const h = make(card)
        h.account.width = 476
        h.account.x = 12
        waitForRendering(h)
        return h
    }

    // Where a part of the card is in it.
    function boxOf(h, item) {
        const at = item.mapToItem(h.account, 0, 0)
        return { left: at.x, top: at.y, right: at.x + item.width, bottom: at.y + item.height }
    }

    function test_narrow_the_first_card() {
        const h = makeNarrow()
        verify(h.account.narrow && !h.card.drawsFrame)
        const content = boxOf(h, child(h, "addingContent"))
        compare(content.left, Theme.space24)
        compare(content.right, 476 - Theme.space24)
        const kinds = h.adding.kinds.map(kind => boxOf(h, child(h, "kind-" + kind.kind)))
        compare(new Set(kinds.map(kind => kind.left)).size, 2, "two columns")
        verify(kinds.every(kind => kind.right <= content.right))
    }

    function test_narrow_the_servers() {
        const h = makeNarrow("by hand")
        const host = boxOf(h, child(h, "incomingHost"))
        const port = boxOf(h, child(h, "incomingPort"))
        const encryption = boxOf(h, child(h, "incomingEncryption"))
        verify(host.bottom <= port.top, "the server has a line of its own")
        verify(port.top < encryption.bottom && port.right <= encryption.left, "port and encryption share the next")
        verify(encryption.right <= 476 - Theme.space24)
        compare(host.right, 476 - Theme.space24)
    }

    // The buttons stay in sight, on a ground of their own, and the keyboard brings nothing under them.
    function test_narrow_the_buttons_stay_in_sight() {
        const h = makeNarrow("by hand")
        const foot = h.account.foot
        compare(foot.lift, 0)
        verify(!findChild(foot, "footGround").visible)
        h.account.sight = 300
        const button = child(h, "button-use-servers")
        verify(foot.lift > 0 && findChild(foot, "footGround").visible)
        compare(Math.round(button.mapToItem(h.account, 0, button.height).y), 300 - Theme.space24)
        verify(foot.covered >= button.height + Theme.space24)
        verify(Qt.colorEqual(findChild(foot, "footGround").color, Theme.pane))
        mouseClick(button)
        verify(h.adding.calls.length > 0, "it is pressed where it is seen")
        h.account.sight = Infinity
        compare(foot.lift, 0)
    }

    function test_the_two_ways_stand_below_each_other_with_large_text() {
        const h = makeNarrow("how gmail")
        compare(findChild(h.card, "way1").Accessible.name, "Calendar and contacts. App password: no. Own client: yes.")
        Session.textScale = 1.5
        waitForRendering(h)
        const heads = []
        const lines = []
        for (let at = 0; findChild(h.card, "way" + at); ++at) {
            const row = findChild(h.card, "way" + at)
            verify(boxOf(h, row).right <= 476)
            if (row.Accessible.role === Accessible.Heading)
                heads.push(row.Accessible.name)
            else
                lines.push(row.Accessible.name)
        }
        compare(heads, ["App password", "Own client"])
        const half = lines.length / 2
        verify(lines.includes("Calendar and contacts, no") && lines.includes("Calendar and contacts, yes"))
        verify(lines.slice(half).every(line => line.endsWith(", yes")))
    }

    function test_what_is_checked_and_where_mail_goes() {
        const h = make("checking")
        const lines = child(h, "addingLines")
        const spokenLines = () => [0, 1, 2, 3].map(at => findChild(lines, "line" + at)?.Accessible.name)
        compare(spokenLines(), ["Encrypted connection, encrypted", "Incoming mail, signed in", "Outgoing mail, signing in…",
                                "Your folders"])
        verify(!lines.boxed)
        h.adding.put("confirm")
        waitForRendering(h)
        verify(lines.boxed)
        const server = findChild(lines, "line0")
        compare(server.Accessible.name, "Incoming, imap.example.net, Encrypted")
        compare(findChild(server, "serverDomain").text, "example.net")
        compare(findChild(server, "serverDomain").font.weight, Theme.weightSemiBold)
        verify(!findChild(server, "lineDone").visible)
    }

    function test_two_ways_go_on() {
        const h = make("not found")
        const ask = child(h, "goOnButton0")
        compare(ask.text, "Ask")
        compare(ask.Accessible.name, "Ask Thunderbird's public list")
        mouseClick(ask)
        mouseClick(child(h, "goOnButton1"))
        compare(h.adding.calls, ["press ask-thunderbird", "press enter-servers"])
    }

    function test_back_and_escape() {
        const h = make("looking")
        keyClick(Qt.Key_Escape)
        compare(h.adding.calls, ["back"])
        tryVerify(() => focusName() === "addressField")
        keyClick(Qt.Key_Escape)
        compare(h.adding.calls, ["back"], "the first card has nothing before it")
        h.adding.put("not found")
        mouseClick(child(h, "addingBack"))
        compare(h.adding.calls, ["back", "back"])
    }

    // What the core says aloud is said, but not by a card that nobody sees.
    function test_it_speaks_only_while_it_shows() {
        const h = make("checking")
        spoken.clear()
        spoken.target = h.card
        h.adding.announcement("Incoming mail, signed in")
        compare(spoken.count, 1)
        h.signIn.state = "waiting"
        h.adding.announcement("Outgoing mail, signed in")
        compare(spoken.count, 1)
    }

    // An address at Microsoft goes on in its own cards, and comes back to the address.
    function test_microsoft_and_back() {
        const h = make()
        child(h, "addressField").text = "alex@example.com"
        h.adding.start("alex@example.com")
        h.signIn.state = "waiting"
        verify(h.account.atMicrosoft)
        verify(!h.card.visible)
        tryVerify(() => focusName() === "secondaryAction")
        keyClick(Qt.Key_Escape)
        compare(h.signIn.calls, ["cancel"])
        verify(h.card.visible)
        tryVerify(() => focusName() === "addressField")
        compare(child(h, "addressField").text, "alex@example.com")
        // One that signs in again has no address to go back to: Esc is the dialog's.
        h.account.newAccount = false
        h.signIn.state = "waiting"
        keyClick(Qt.Key_Escape)
        compare(h.signIn.calls, ["cancel"])
    }

    // --- An account's own page --------------------------------------------------------------------

    function test_an_accounts_page() {
        const h = createTemporaryObject(pageHarness, testCase)
        h.account.open("a1")
        waitForRendering(h)
        const page = h.page
        compare(page.title, "Club")
        compare(page.backButton.Accessible.name, "Back to Accounts")
        compare(findChild(page, "accountLine").text, "club@example.org · Mail server · mail.example.org")
        asked.signalName = "cardRequested"
        asked.target = page
        asked.clear()
        const change = findChild(page, "change-servers")
        compare(change.Accessible.name, "Change… Servers and password")
        change.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(asked, "count", 1)
        compare(asked.signalArguments[0][1], "Servers and password")
        compare(h.account.calls, ["open a1", "press servers"])
        // A row that only tells has no button.
        verify(!findChild(page, "change-sent-copy"))
        // One that waits for the user says so, with the words of its own button.
        const contacts = findChild(page, "accountSetting5")
        compare(contacts.warning, "example.org names a server for them. Is it yours?")
        compare(contacts.note, "")
        compare(findChild(page, "change-contacts").text, "Look at it…")
        const works = findChild(page, "accountWorks")
        compare(findChild(works, "works0").Accessible.name, "Mail, folders and flags, yes")
        compare(findChild(works, "works3").Accessible.name, "Focused and Other, no")
        compare(works.rows, 3)
        verify(findChild(works, "works3").x > findChild(works, "works0").x)
        compare(findChild(works, "works3").y, findChild(works, "works0").y)
        verify(!findChild(page, "accountProblem").visible)
        h.width = 400
        tryCompare(works, "rows", 6)
        // What a row says may change while the keyboard is on its button.
        h.account.rows = h.account.rows.map(row => Object.assign({}, row, { line: "imap.example.org" }))
        compare(findChild(page, "accountSetting0").note, "imap.example.org")
        verify(change.activeFocus)
        h.account.works = []
        h.account.rows = []
        h.account.problem = "my-mail couldn't read its data on this computer."
        verify(findChild(page, "accountProblem").visible)
        verify(!works.visible)
    }

    function test_your_name_is_kept_when_it_is_left() {
        const h = createTemporaryObject(pageHarness, testCase)
        h.account.open("a1")
        waitForRendering(h)
        const name = findChild(h.page, "accountName")
        compare(name.text, "Club")
        compare(name.input.Accessible.name, "Your name")
        name.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => name.input.activeFocus)
        name.input.selectAll()
        for (const key of [Qt.Key_A, Qt.Key_N, Qt.Key_N])
            keyClick(key)
        compare(h.account.calls, ["open a1"])
        keyClick(Qt.Key_Return)
        compare(h.account.calls, ["open a1", "rename ann"])
        h.account.rows = h.account.rows.map(row => row.action === "name" ? Object.assign({}, row, { value: "ann" }) : row)
        compare(name.text, "ann")
        // The same name again asks for nothing, and leaving the page keeps what was typed.
        keyClick(Qt.Key_Return)
        compare(h.account.calls.length, 2)
        keyClick(Qt.Key_E)
        h.page.leaving()
        compare(h.account.calls[2], "rename anne")
    }

    function test_the_copy_in_sent_is_a_check_box() {
        const h = createTemporaryObject(pageHarness, testCase)
        h.account.open("a1")
        waitForRendering(h)
        const check = findChild(h.page, "check-sent-copy")
        compare(check.text, "Put one into Sent")
        compare(check.value, CheckMark.On)
        check.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(h.account.calls[1], "check sent-copy false")
        // It shows what the core has, not what was clicked.
        compare(check.value, CheckMark.On)
        h.account.rows = h.account.rows.map(row => Object.assign({}, row, { checked: false }))
        compare(check.value, CheckMark.Off)
        verify(check.activeFocus)
    }

    function test_folders_that_were_guessed_are_asked_about() {
        const h = createTemporaryObject(pageHarness, testCase)
        h.account.open("a1")
        waitForRendering(h)
        const notice = findChild(h.page, "accountNotice")
        verify(!notice.visible)
        h.account.guess()
        tryVerify(() => notice.visible)
        compare(notice.Accessible.name, "Which folder is which?")
        asked.signalName = "cardRequested"
        asked.target = h.page
        asked.clear()
        const look = findChild(h.page, "noticeButton")
        compare(look.text, "Look at them…")
        look.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(asked, "count", 1)
        compare(h.account.calls[1], "press folders")
    }

    // The five steps begin at once, or after the question about the account's own servers.
    function test_ones_own_client_from_the_page() {
        const h = createTemporaryObject(pageHarness, testCase)
        h.account.open("a1")
        h.account.appPassword(false)
        waitForRendering(h)
        asked.signalName = "cardRequested"
        asked.target = h.page
        asked.clear()
        const setUp = findChild(h.page, "noticeButton")
        compare(setUp.text, "Set it up…")
        mouseClick(setUp)
        compare(asked.count, 1)
        compare(h.account.calls, ["open a1", "press own-client"])

        h.account.appPassword(true)
        const question = findChild(h.page, "leavingQuestion")
        const cancel = findChild(question.contentItem, "confirmCancel")
        const act = findChild(question.contentItem, "confirmAct")
        setUp.forceActiveFocus(Qt.TabFocusReason)
        for (const leave of [Qt.Key_Return, Qt.Key_Escape]) {
            keyClick(Qt.Key_Return)
            tryVerify(() => question.opened && cancel.activeFocus)
            compare(findChild(question.contentItem, "confirmTitle").text, h.account.question.title)
            compare(findChild(question.contentItem, "confirmMessage").text, h.account.question.text)
            compare(act.text, "Set it up anyway…")
            keyClick(leave)
            tryVerify(() => !question.visible && setUp.activeFocus)
        }
        compare(asked.count, 1, "nothing began")
        keyClick(Qt.Key_Return)
        tryVerify(() => question.opened && cancel.activeFocus)
        keyClick(Qt.Key_Tab)
        verify(act.activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(asked, "count", 2)
        compare(asked.signalArguments[1][1], h.account.notice.title)
        compare(h.account.calls, ["open a1", "press own-client", "press own-client-anyway"])
    }

    // --- "Which folder is which?" -------------------------------------------------------------------

    // The keys work before the dialog has faded in; at the end of the fade it must not take them from the menu.
    function test_a_menu_opened_at_once_keeps_the_keys() {
        const h = createTemporaryObject(rolesHarness, testCase)
        h.roles.open("a1")
        const sent = findChild(h.dialog.contentItem, "roleFolder0")
        tryVerify(() => sent.activeFocus)
        verify(!h.dialog.opened, "it still fades in")
        const menu = findChild(sent, "dropDownMenu")
        focusSpy.target = sent
        focusSpy.clear()
        menu.openFromKeyboard()
        tryVerify(() => h.dialog.opened && menu.opened)
        wait(2 * Theme.fadeNormal)
        compare(focusSpy.count, 1, "it went to the menu and never came back")
        verify(!sent.activeFocus)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Return)
        tryVerify(() => sent.activeFocus)
        compare(h.roles.calls, ["open a1", "choose 0 3"])
    }

    function test_which_folder_is_which() {
        const h = createTemporaryObject(rolesHarness, testCase)
        verify(!h.dialog.visible)
        h.roles.open("a1")
        tryVerify(() => h.dialog.opened)
        compare(h.dialog.title, "Which folder is which?")
        const inside = h.dialog.contentItem
        const sent = findChild(inside, "roleFolder0")
        tryVerify(() => sent.activeFocus)
        compare(sent.Accessible.name, "Sent mail: Gesendet")
        sent.chosen(3)
        compare(h.roles.calls, ["open a1", "choose 0 3"])
        compare(findChild(inside, "roleFolder0").text, "Make a new one: Sent")
        verify(sent.activeFocus, "the keyboard stays where the choice was made")
        h.roles.problem = "Choose another folder."
        h.roles.canConfirm = false
        verify(findChild(inside, "rolesProblem").visible)
        verify(!h.dialog.confirmButton.enabled)
        h.roles.canConfirm = true
        h.roles.busy = true
        verify(!h.dialog.confirmButton.enabled)
        h.roles.busy = false
        h.dialog.confirmButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => !h.dialog.visible)
        compare(h.roles.calls[2], "confirm")
        compare(h.roles.calls.length, 3, "a dialog that the core ended says nothing")
        // Esc says nothing about any folder.
        h.roles.shown = true
        tryVerify(() => h.dialog.opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
        compare(h.roles.calls[3], "close")
    }

    // Asked for again while it fades away.
    function test_folders_that_are_asked_for_again_while_the_dialog_fades_away() {
        const h = createTemporaryObject(rolesHarness, testCase)
        h.roles.open("a1")
        tryVerify(() => h.dialog.opened)
        h.roles.shown = false
        tryVerify(() => h.dialog.keeper.leaving)
        h.roles.shown = true
        // Longer than the fade.
        wait(2 * Theme.fadeNormal + 50)
        verify(h.dialog.opened && !h.dialog.keeper.leaving)
        verify(findChild(h.dialog.contentItem, "roleFolder0").activeFocus)
        compare(h.roles.calls, ["open a1"])
    }
}
