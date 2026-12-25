import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Microsoft's sign-in card (DESIGN §3.3): every state and the consent card, driven
// through the stand-in `SignIn` object.
TestCase {
    id: testCase

    name: "SignInCard"
    width: 700
    height: 800
    visible: true
    when: windowShown

    Component {
        id: harness

        FocusScope {
            property alias signIn: signIn
            property alias card: card

            width: testCase.width
            height: testCase.height
            focus: true

            Core.SignIn {
                id: signIn
            }

            SignInCard {
                id: card

                x: 20
                y: 20
                width: Theme.signInCardWidth
                signIn: signIn
            }
        }
    }

    function make(state) {
        const h = createTemporaryObject(harness, testCase)
        verify(h)
        h.forceActiveFocus()
        if (state)
            h.signIn.state = state
        waitForRendering(h)
        return h
    }

    function child(h, name) {
        const found = findChild(h.card, name)
        verify(found, name)
        return found
    }

    function cleanup() {
        Session.reset()
    }

    // Every state's words, status circle, spinner, note and buttons (the §3.3 table).
    function test_states_data() {
        return [
            { tag: "1 waiting", state: "waiting", title: "Finish signing in in your browser",
              glyph: "", paragraph: "Microsoft's sign-in page is open in your browser. When it says you can close it, come back here; my-mail waits as long as you need.",
              wait: "Waiting for Microsoft…", note: "", primary: "", secondary: "Cancel", back: true },
            { tag: "2 browser failed", state: "browser-failed", title: "Couldn't open your browser",
              glyph: "warning", colour: "warning",
              paragraph: "Open this link in any browser on this computer and sign in there:",
              wait: "Waiting for Microsoft…", note: "", primary: "Try the browser again",
              secondary: "Cancel", back: true },
            { tag: "3 signed in", state: "signed-in", title: "Getting your mail…", glyph: "check",
              colour: "positive", paragraph: "", wait: "Getting your folders…", note: "",
              primary: "", secondary: "", back: false },
            { tag: "4 cancelled", state: "cancelled", title: "Sign-in was cancelled", glyph: "info",
              colour: "muted", paragraph: "Nothing was added. You can start again whenever you like.",
              wait: "", note: "", primary: "Try again", secondary: "", back: true },
            { tag: "5 already here", state: "already-here",
              title: "This account is already in my-mail", glyph: "info", colour: "muted",
              paragraph: "", wait: "", note: "", primary: "Go to it",
              secondary: "Add another account", back: true },
            { tag: "6 offline", state: "offline", autoRetry: true, title: "You're offline",
              glyph: "offline", colour: "muted", paragraph: "Connect to the internet to add an account. my-mail tries again by itself when the connection is back.",
              wait: "", note: "", primary: "Try again", secondary: "", back: true },
            { tag: "6b offline, no retry", state: "offline", autoRetry: false,
              title: "You're offline", glyph: "offline", colour: "muted",
              paragraph: "Connect to the internet, then try again.",
              wait: "", note: "", primary: "Try again", secondary: "", back: true },
            { tag: "7 blocked", state: "blocked",
              title: "Your organisation's rules don't allow signing in from here", glyph: "warning",
              colour: "warning", paragraph: "This is a rule set by your IT team (for example, sign-in only from managed devices or certain networks). Ask them; this code helps them:",
              wait: "", note: "", primary: "Try again", secondary: "", back: true },
            { tag: "8 failed", state: "failed", title: "Couldn't sign in", glyph: "error",
              colour: "negative", paragraph: "Microsoft's sign-in service didn't answer as expected. Trying again usually helps.",
              wait: "", note: "", primary: "Try again", secondary: "", back: true },
            { tag: "9 keyring locked", state: "keyring-locked",
              title: "Unlock your keyring to finish", glyph: "lock", colour: "warning",
              paragraph: "my-mail keeps your sign-in only in your system's keyring, and it is locked. Unlock it in the window your system shows, then continue.",
              wait: "", note: "You signed in successfully; nothing is lost while you wait.",
              primary: "Continue", secondary: "Cancel", back: true },
            { tag: "10 no keyring", state: "no-keyring", title: "my-mail needs a keyring",
              glyph: "lock", colour: "warning", paragraph: "my-mail keeps sign-ins only in a keyring that follows the freedesktop Secret Service standard, never in a file. None is running on this computer.",
              wait: "", note: "GNOME Keyring, KWallet and KeePassXC (with Secret Service on) all work. Start or install one, then try again.",
              primary: "Try again", secondary: "", back: true },
            { tag: "11 wrong account", state: "wrong-account", title: "That was a different account",
              glyph: "warning", colour: "warning",
              paragraph: "This sign-in is for this account. On Microsoft's page, choose it, or \"Use another account\" and enter its address.",
              wait: "", note: "Nothing was changed.", primary: "Try again", secondary: "",
              back: true },
            { tag: "12 account gone", state: "account-gone", title: "This account was removed",
              glyph: "info", colour: "muted",
              paragraph: "Alex Morgan was removed from my-mail while you were signing in, so the sign-in wasn't kept.",
              wait: "", note: "", primary: "Add it again", secondary: "", back: true },
            { tag: "13 keyring refused", state: "keyring-refused",
              title: "Couldn't save your sign-in", glyph: "error", colour: "negative",
              paragraph: "Your keyring didn't accept it, so the account wasn't added. Your Microsoft sign-in itself worked.",
              wait: "", note: "", primary: "Try again", secondary: "", back: true },
            { tag: "14 storage failed", state: "storage-failed",
              title: "Couldn't save the account", glyph: "error", colour: "negative",
              paragraph: "my-mail couldn't write to its data on this computer; the disk may be full. The account wasn't added.",
              wait: "", note: "", primary: "Try again", secondary: "", back: true }
        ]
    }

    function test_states(data) {
        for (const dark of [false, true]) {
            Session.dark = dark
            const h = createTemporaryObject(harness, testCase)
            h.signIn.autoRetry = data.autoRetry ?? false
            h.signIn.state = data.state
            waitForRendering(h)
            verify(child(h, "signInState").visible)
            verify(!child(h, "consent").visible)

            const titleRow = child(h, "stateTitle")
            compare(findChild(titleRow, "titleText").text, data.title)
            compare(findChild(titleRow, "titleText").textStyle, Label.Title)
            const circle = findChild(titleRow, "statusCircle")
            compare(circle.visible, data.glyph.length > 0)
            if (data.glyph.length > 0) {
                const icon = circle.children[0]
                compare(icon.glyph, data.glyph)
                verify(Qt.colorEqual(icon.color, Theme[data.colour]))
                compare(circle.width, Theme.avatarMd)
                verify(Qt.colorEqual(circle.color, Theme.avatar))
                compare(icon.size, Theme.iconLg)
            }

            const paragraph = child(h, "stateParagraph")
            compare(paragraph.visible, data.paragraph.length > 0)
            compare(paragraph.text, data.paragraph)
            verify(Qt.colorEqual(paragraph.color, Theme.textSoft))

            const spinnerLine = child(h, "spinnerLine")
            compare(spinnerLine.visible, data.wait.length > 0)
            if (data.wait.length > 0)
                compare(spinnerLine.children[1].text, data.wait)

            const note = child(h, "stateNote")
            compare(note.visible, data.note.length > 0)
            compare(note.text, data.note)
            if (data.note.length > 0)
                verify(Qt.colorEqual(note.color, Theme.muted))

            const primary = child(h, "primaryAction")
            const secondary = child(h, "secondaryAction")
            compare(primary.visible, data.primary.length > 0)
            compare(primary.text, data.primary)
            compare(primary.variant, Button.Primary)
            compare(secondary.visible, data.secondary.length > 0)
            compare(secondary.text, data.secondary)
            compare(child(h, "stateButtons").visible,
                    data.primary.length > 0 || data.secondary.length > 0)
            compare(child(h, "back").visible, data.back)

            compare(child(h, "signedInParagraph").visible, data.state === "signed-in")
            compare(child(h, "existingAccount").visible,
                    data.state === "already-here" || data.state === "wrong-account")
            compare(child(h, "linkBox").visible, data.state === "browser-failed")
            compare(child(h, "codeBox").visible, data.state === "blocked")
            compare(child(h, "detailsButton").visible, data.state === "failed"
                    || data.state === "keyring-refused" || data.state === "storage-failed")
            compare(child(h, "openAgain").visible, data.state === "waiting")
            compare(child(h, "copyLink").visible, data.state === "waiting")

            compare(h.card.height, Theme.signInCardMinHeight, "the card is 480 tall")
            h.destroy()
        }
    }

    // Each button calls the core's invokable for it (ARCHITECTURE §9.2).
    function test_buttons_data() {
        return [
            { tag: "waiting Cancel", state: "waiting", button: "secondaryAction", call: "cancel" },
            { tag: "waiting Back", state: "waiting", button: "back", call: "cancel" },
            { tag: "failed Back", state: "failed", button: "back", call: "cancel" },
            { tag: "waiting Open it again", state: "waiting", button: "openAgain", call: "openAgain" },
            { tag: "waiting copy the link", state: "waiting", button: "copyLink", call: "copyLink" },
            { tag: "browser failed Try the browser again", state: "browser-failed",
              button: "primaryAction", call: "openAgain" },
            { tag: "browser failed Cancel", state: "browser-failed", button: "secondaryAction",
              call: "cancel" },
            { tag: "cancelled Try again", state: "cancelled", button: "primaryAction",
              call: "tryAgain" },
            { tag: "already here Go to it", state: "already-here", button: "primaryAction",
              call: "goToAccount" },
            { tag: "already here Add another account", state: "already-here",
              button: "secondaryAction", call: "start" },
            { tag: "offline Try again", state: "offline", button: "primaryAction", call: "tryAgain" },
            { tag: "blocked Try again", state: "blocked", button: "primaryAction", call: "tryAgain" },
            { tag: "failed Try again", state: "failed", button: "primaryAction", call: "tryAgain" },
            { tag: "locked Continue", state: "keyring-locked", button: "primaryAction",
              call: "continueSignIn" },
            { tag: "locked Cancel", state: "keyring-locked", button: "secondaryAction",
              call: "cancel" },
            { tag: "no keyring Try again", state: "no-keyring", button: "primaryAction",
              call: "tryAgain" },
            { tag: "wrong account Try again", state: "wrong-account", button: "primaryAction",
              call: "tryAgain" },
            { tag: "account gone Add it again", state: "account-gone", button: "primaryAction",
              call: "start" },
            { tag: "keyring refused Try again", state: "keyring-refused", button: "primaryAction",
              call: "tryAgain" },
            { tag: "storage failed Try again", state: "storage-failed", button: "primaryAction",
              call: "tryAgain" },
            { tag: "storage failed Back", state: "storage-failed", button: "back", call: "cancel" },
            { tag: "consent Try again", state: "needs-consent", button: "consentTryAgain",
              call: "tryAgain" },
            { tag: "consent Copy message", state: "needs-consent", button: "copyMessage",
              call: "copyConsentMessage" }
        ]
    }

    function test_buttons(data) {
        const h = make(data.state)
        const button = child(h, data.button)
        verify(button.visible)
        mouseClick(button)
        compare(h.signIn.calls, [data.call])
    }

    function test_the_same_buttons_from_the_keyboard() {
        const h = make("keyring-locked")
        tryVerify(() => child(h, "primaryAction").activeFocus, 1000,
                  "the state's primary action gets the focus")
        keyClick(Qt.Key_Tab)
        verify(child(h, "secondaryAction").activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(h.signIn, "calls", ["cancel"])
        compare(h.signIn.state, "first-start")
    }

    // The focus goes to the state's first action whenever the state changes.
    function test_focus_follows_the_state_data() {
        return [
            { tag: "waiting", state: "waiting", focused: "secondaryAction" },
            { tag: "browser failed", state: "browser-failed", focused: "primaryAction" },
            { tag: "signed in", state: "signed-in", focused: "" },
            { tag: "consent", state: "needs-consent", focused: "copyMessage" }
        ]
    }

    function test_focus_follows_the_state(data) {
        const h = make("offline")
        tryVerify(() => child(h, "primaryAction").activeFocus)
        h.signIn.state = data.state
        waitForRendering(h)
        if (data.focused.length > 0)
            tryVerify(() => child(h, data.focused).activeFocus, 1000, data.focused)
        else
            verify(!child(h, "back").visible, "signed in has nothing to focus")
    }

    function test_back_is_pulled_to_the_content_edge() {
        const h = make("cancelled")
        const back = child(h, "back")
        compare(back.x, -Theme.textButtonPadding)
        compare(back.y, -Theme.space12)
        compare(back.tone, TextButton.Muted)
        compare(back.iconName, "chevron-left")
        compare(back.iconSize, Theme.iconBack)
        compare(back.text, "Back")
        const chevron = findChild(back, "icon")
        const at = chevron.mapToItem(h.card, 0, 0)
        compare(at.x, Theme.space36, "the chevron lines up with the content")
        compare(back.contentItem.spacing, Theme.space4)
    }

    // State 3 names the account in plain runs: the name in 500 `text`, the address after it;
    // whatever the server called the account is shown as written, never as markup.
    function test_signed_in_names_the_account() {
        const h = make("signed-in")
        const name = child(h, "signedInName")
        const address = child(h, "signedInAddress")
        compare(name.text, "Alex Morgan")
        compare(name.weight, Theme.weightMedium)
        verify(Qt.colorEqual(name.color, Theme.text))
        compare(name.textFormat, Text.PlainText)
        compare(address.text, "<alex.morgan@example.com>.")
        verify(Qt.colorEqual(address.color, Theme.textSoft))
        compare(child(h, "signedInParagraph").Accessible.name,
                "Signed in as Alex Morgan <alex.morgan@example.com>. The main window opens in a moment and fills as mail arrives.")

        h.signIn.accountName = "<img src=x>"
        h.signIn.accountAddress = "\"<b>x</b>\"@example.com"
        compare(name.text, "<img src=x>")
        compare(name.textFormat, Text.PlainText)
        compare(address.text, "<\"<b>x</b>\"@example.com>.")
        compare(address.textFormat, Text.PlainText)

        h.signIn.accountName = ""
        compare(name.text, "\"<b>x</b>\"@example.com.", "no name: the address alone")
        verify(!address.visible)
    }

    // Nothing of the name or the address is cut off: the runs wrap, and a run longer than the
    // line wraps inside itself.
    function test_signed_in_runs_wrap_and_are_never_cut() {
        const h = make("signed-in")
        const name = child(h, "signedInName")
        const address = child(h, "signedInAddress")
        waitForRendering(h)
        verify(!name.truncated)
        verify(!address.truncated)
        compare(name.elide, Text.ElideNone)
        const paragraph = child(h, "signedInParagraph")
        h.signIn.accountAddress = "a.very.long.address.that.does.not.fit.on.one.line.of.the.card@subdomain.example.com"
        waitForRendering(h)
        verify(address.width <= paragraph.width, "never wider than the card")
        verify(address.height > name.height, "wraps onto more lines")
        verify(!address.truncated)
    }

    // State 1 offers its links only once the core has the page (not while starting or
    // finishing).
    function test_the_links_wait_for_the_page() {
        const h = make("waiting")
        verify(child(h, "linkActions").visible)
        h.signIn.linkReady = false
        verify(!child(h, "linkActions").visible)
        verify(!child(h, "openAgain").visible)
        verify(!child(h, "copyLink").visible)
        verify(child(h, "secondaryAction").visible, "Cancel stays")
        verify(child(h, "spinnerLine").visible)
    }

    // A card nobody sees (first start's behind Settings, or a closed dialog's) leaves the focus
    // where it is when the state changes.
    function test_a_hidden_card_does_not_take_the_focus() {
        const h = make("waiting")
        h.card.visible = false
        h.forceActiveFocus()
        h.signIn.state = "failed"
        wait(50)
        verify(h.activeFocus, "the focus stayed outside the card")
        verify(!child(h, "primaryAction").activeFocus)
        h.card.visible = true
        h.signIn.state = "cancelled"
        tryVerify(() => child(h, "primaryAction").activeFocus, 1000, "a shown card does")
    }

    function test_the_account_a_wrong_sign_in_was_for() {
        const h = make("wrong-account")
        const box = child(h, "existingAccount")
        compare(box.Accessible.name, "Alex Morgan, alex.morgan@example.com, Work")
        h.signIn.state = "account-gone"
        h.signIn.accountName = ""
        compare(child(h, "stateParagraph").text,
                "alex.morgan@example.com was removed from my-mail while you were signing in, so the sign-in wasn't kept.")
        // An add that met a removal names no one.
        h.signIn.accountAddress = ""
        compare(child(h, "stateParagraph").text,
                "This account was removed from my-mail while you were signing in, so the sign-in wasn't kept.")
    }

    // Details opens in every state that has it.
    function test_details_in_the_local_failures_data() {
        return [ { tag: "failed", state: "failed" }, { tag: "keyring refused", state: "keyring-refused" },
                 { tag: "storage failed", state: "storage-failed" } ]
    }

    function test_details_in_the_local_failures(data) {
        const h = make(data.state)
        verify(!child(h, "detailsBox").visible)
        mouseClick(child(h, "detailsButton"))
        verify(child(h, "detailsBox").visible)
        compare(child(h, "detailsBox").text, h.signIn.details)
        mouseClick(child(h, "detailsBox").button)
        compare(h.signIn.calls, ["copyDetails"])
        compare(h.signIn.copied, h.signIn.details)
    }



    function test_the_account_already_here() {
        const h = make("already-here")
        const box = child(h, "existingAccount")
        verify(Qt.colorEqual(box.color, Theme.window))
        compare(box.radius, Theme.radiusCard)
        compare(box.Accessible.name, "Alex Morgan, alex.morgan@example.com, Work")
        const avatar = box.children[0].children[0]
        compare(avatar.initials, "AM")
        compare(avatar.width, Theme.avatarSm)
        const column = box.children[0].children[1]
        compare(column.children[0].text, "Alex Morgan")
        compare(column.children[0].weight, Theme.weightMedium)
        compare(column.children[1].text, "alex.morgan@example.com · Work")
        verify(Qt.colorEqual(column.children[1].color, Theme.muted))
    }

    function test_the_link_and_the_code_are_copied_whole() {
        const h = make("browser-failed")
        const link = child(h, "linkBox")
        compare(link.text, h.signIn.authorizeUrl)
        compare(findChild(link, "copyBoxText").elide, Text.ElideMiddle)
        compare(link.button.Accessible.name, "Copy the sign-in link")
        mouseClick(link.button)
        compare(h.signIn.calls, ["copyLink"])
        compare(h.signIn.copied, h.signIn.authorizeUrl)
        compare(link.button.text, "Copied")

        h.signIn.state = "blocked"
        const code = child(h, "codeBox")
        compare(findChild(code, "copyBoxText").text, "AADSTS53003 · Access blocked by Conditional Access")
        mouseClick(code.button)
        compare(h.signIn.copied, h.signIn.errorSummary)
    }

    function test_copying_the_link_says_copied_for_a_while() {
        const h = make("waiting")
        const copy = child(h, "copyLink")
        compare(copy.text, "Copy the link to use another browser")
        mouseClick(copy)
        compare(copy.text, "Copied")
        compare(h.signIn.copied, h.signIn.authorizeUrl)
        tryCompare(copy, "text", "Copy the link to use another browser", Theme.copiedFeedback + 500)
    }

    function test_details_open_and_close() {
        const h = make("failed")
        const button = child(h, "detailsButton")
        const box = child(h, "detailsBox")
        verify(!box.visible, "closed by default")
        compare(button.iconName, "chevron-right")
        compare(button.tone, TextButton.Soft)
        verify(button.Accessible.expandable && !button.Accessible.expanded)
        mouseClick(button)
        verify(box.visible)
        compare(button.iconName, "chevron-down")
        verify(button.Accessible.expanded)
        verify(box.wrapping)
        compare(box.text, h.signIn.details)
        compare(box.button.text, "Copy details")
        compare(findChild(box, "copyBoxText").lineHeight, Theme.monoWrapLine)
        mouseClick(box.button)
        compare(h.signIn.calls, ["copyDetails"])
        compare(h.signIn.copied, h.signIn.details)

        // From the keyboard, and closed again by a new state.
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => !box.visible)
        keyClick(Qt.Key_Space)
        tryVerify(() => box.visible)
        h.signIn.state = "offline"
        h.signIn.state = "failed"
        verify(!box.visible, "a new state starts closed")
    }

    function test_consent_shows_our_client_id() {
        const h = make("needs-consent")
        verify(child(h, "consent").visible)
        compare(child(h, "consentClientId").text, "31fc2592-a617-428d-94d9-d556bbd1859e")
        compare(child(h, "consentClientId").font.family, Theme.monoFontFamily)
        const copy = child(h, "copyMessage")
        mouseClick(copy)
        compare(copy.text, "Copied")
        verify(h.signIn.copied.indexOf("Application (client) ID: 31fc2592-a617-428d-94d9-d556bbd1859e") > 0)
        tryCompare(copy, "text", "Copy message", Theme.copiedFeedback + 500)
        compare(child(h, "consentBack").visible, true)
        mouseClick(child(h, "consentBack"))
        compare(h.signIn.calls, ["copyConsentMessage", "cancel"])
    }

    // The words shown are the words copied: both come from SignIn, the id from the event.
    function test_the_consent_message_shown_is_the_one_copied() {
        const h = make("needs-consent")
        h.signIn.clientId = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
        const shown = ["consentLead", "consentLink", "consentAsks"].map(name => child(h, name).text).join("\n")
                      + "\n" + child(h, "consentIdLabel").text
                      + child(h, "consentClientId").text + "\n" + child(h, "consentClose").text
        compare(shown, h.signIn.consentMessage)
        mouseClick(child(h, "copyMessage"))
        compare(h.signIn.copied, shown)
        verify(shown.indexOf("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee") > 0)
    }

    // §3.3: the client id must be a GUID; the tenant a GUID or a domain. A wrong value shows the
    // problem under its field and gets the focus; the button stays enabled.
    function test_own_registration_data() {
        const guid = "0f8fad5b-d9cb-469f-a165-70867728950e"
        const problem = "This doesn't look like an ID: it has the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
        return [
            { tag: "both right, tenant a GUID", client: guid, tenant: " " + guid + " ",
              clientProblem: "", tenantProblem: "", focus: "", call: "startWith " + guid + " " + guid },
            { tag: "both right, tenant a domain", client: guid.toUpperCase(),
              tenant: "contoso.onmicrosoft.com", clientProblem: "", tenantProblem: "", focus: "",
              call: "startWith " + guid.toUpperCase() + " contoso.onmicrosoft.com" },
            { tag: "client not a GUID", client: "my-app", tenant: "example.org",
              clientProblem: problem, tenantProblem: "", focus: "clientIdField", call: "" },
            { tag: "client empty", client: "", tenant: guid, clientProblem: problem,
              tenantProblem: "", focus: "clientIdField", call: "" },
            { tag: "tenant wrong", client: guid, tenant: "not a domain", clientProblem: "",
              tenantProblem: problem, focus: "tenantField", call: "" },
            { tag: "both wrong", client: "x", tenant: "", clientProblem: problem,
              tenantProblem: problem, focus: "clientIdField", call: "" },
            { tag: "a GUID too short", client: guid.slice(0, -1), tenant: guid,
              clientProblem: problem, tenantProblem: "", focus: "clientIdField", call: "" }
        ]
    }

    function test_own_registration(data) {
        const h = make("needs-consent")
        const client = child(h, "clientIdField")
        const tenant = child(h, "tenantField")
        compare(client.label, "Application (client) ID")
        compare(tenant.label, "Directory (tenant) ID")
        compare(client.placeholder, "xxxxxxxx-xxxx-…")
        verify(client.mono)
        client.text = data.client
        tenant.text = data.tenant
        const button = child(h, "signInWithThese")
        mouseClick(button)
        compare(client.problem, data.clientProblem)
        compare(tenant.problem, data.tenantProblem)
        verify(button.enabled, "the button stays enabled")
        if (data.focus.length > 0)
            verify(child(h, data.focus).input.activeFocus, data.focus)
        compare(h.signIn.calls.filter(c => c.startsWith("startWith")),
                data.call.length > 0 ? [data.call] : [])
    }

    function test_enter_in_a_field_signs_in_with_these() {
        const h = make("needs-consent")
        const client = child(h, "clientIdField")
        child(h, "tenantField").text = "example.org"
        client.input.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        verify(client.invalid)
        client.text = "0f8fad5b-d9cb-469f-a165-70867728950e"
        keyClick(Qt.Key_Return)
        compare(h.signIn.calls, ["startWith 0f8fad5b-d9cb-469f-a165-70867728950e example.org"])
        compare(h.signIn.state, "waiting")
    }

    function test_problems_clear_with_a_new_state() {
        const h = make("needs-consent")
        mouseClick(child(h, "signInWithThese"))
        verify(child(h, "clientIdField").invalid)
        h.signIn.state = "waiting"
        h.signIn.state = "needs-consent"
        verify(!child(h, "clientIdField").invalid)
    }

    function test_unframed_inside_a_dialog() {
        const h = make("cancelled")
        h.card.framed = false
        compare(h.card.children[0].border.width, 0)
        compare(h.card.children[0].color.a, 0)
        compare(h.card.implicitHeight, Theme.signInCardMinHeight, "the minimum holds in a dialog too")
        h.card.framed = true
        compare(h.card.children[0].border.width, Theme.borderWidth)
        verify(Qt.colorEqual(h.card.children[0].color, Theme.pane))
    }

    // In a narrow window (§3.44): 24 px around, the buttons wrap with the main one first and stay in sight.
    function test_narrow() {
        const h = make("already-here")
        h.card.narrow = true
        h.card.width = 300
        waitForRendering(h)
        compare(h.card.children[0].border.width, 0, "no frame")
        const main = child(h, "primaryAction")
        const other = child(h, "secondaryAction")
        const at = item => item.mapToItem(h.card, 0, 0)
        compare(at(main).x, Theme.space24)
        verify(at(main).y <= at(other).y)
        verify(at(other).x + other.width <= 300 - Theme.space24)
        h.card.sight = h.card.height - 60
        compare(Math.round(Math.max(at(main).y + main.height, at(other).y + other.height)), Math.round(h.card.sight) - Theme.space24)
    }

    function test_narrow_the_consent_fields() {
        const h = make("consent")
        h.card.narrow = true
        h.card.width = 476
        waitForRendering(h)
        for (const name of ["copyMessage", "consentTryAgain", "signInWithThese", "clientIdField", "tenantField"]) {
            const button = findChild(h.card, name)
            if (button && button.visible)
                verify(button.mapToItem(h.card, button.width, 0).x <= 476 - Theme.space24, name)
        }
    }

    function test_the_spinner_turns_only_while_shown() {
        const h = make("waiting")
        const spinner = child(h, "spinnerLine").children[0]
        verify(spinner.visible)
        tryVerify(() => spinner.turning)
        h.signIn.state = "offline"
        tryVerify(() => !spinner.turning)
        Session.reduceMotion = true
        h.signIn.state = "waiting"
        verify(!spinner.visible, "reduced motion shows the words alone")
        verify(!spinner.turning)
    }

    // Every state is said by its own title, an error above all: not by the one before it.
    function test_each_state_says_its_own_title() {
        const h = make("waiting")
        const said = []
        h.card.announced.connect(text => said.push(text))
        const expected = []
        for (const state of ["browser-failed", "failed", "waiting", "offline", "keyring-locked", "waiting"]) {
            h.signIn.state = state
            const title = h.card.titles[state]
            verify(title.length > 0, state)
            compare(h.card.title, title)
            expected.push(title)
        }
        compare(said, expected)
    }
}
