import QtQuick
import QtTest
import MyMail

// Run by mail_view.rs in the application's engine, with messages it published; the numbers below are
// their order there. Every check that fails is printed, and the exit code is how many did. "KILL"
// and a process id asks the parent to check and to end that process.
Window {
    id: root

    readonly property var pages: @PAGES@
    readonly property int harmless: @HARMLESS@
    readonly property var names: ["plain", "tall", "long", "red", "green", "foreign", "blocked", "allowed",
                                  "links", "busy", "wide", "mixed", "empty", "letter",
                                  "spelled", "crowded", "marked", "clobbered", "moving"]
    // What is read of "marked" and "clobbered", each with where the search finds its words.
    readonly property var searched: @SEARCHED@
    property int failed: 0
    property var activated: []
    property var pointed: []
    property var menus: []
    property var finds: []
    property var keys: []

    width: 600
    height: 500
    visible: true
    color: "#ff00ff"

    function page(name: string): string {
        return pages[names.indexOf(name)]
    }

    function check(name: string, holds: bool, more: var) {
        if (!holds) {
            console.info("FAILED " + name + (more === undefined ? "" : ": " + more))
            failed += 1
        }
    }

    function until(name: string, holds: var): bool {
        for (let waited = 0; waited < 20000; waited += 10) {
            if (holds())
                return true
            test.wait(10)
        }
        check(name, false, "waited for in vain; the view is " + view.bodyState + " and " + view.contentHeight + " high")
        return false
    }

    function show(name: string) {
        view.page = page(name)
        test.wait(0)
        until("the page " + name, () => view.shown)
    }

    function pixel(x: int, y: int): string {
        return test.grabImage(root.contentItem).pixel(x, y).toString()
    }

    // The engine draws in its own time.
    function untilPixel(name: string, x: int, y: int, wanted: color) {
        for (let waited = 0; waited < 5000; waited += 50) {
            if (pixel(x, y) === wanted.toString())
                return
            test.wait(50)
        }
        check(name, false, pixel(x, y) + " is not " + wanted)
    }

    function key(key: int, modifiers: int) {
        test.keyClick(key, modifiers ?? Qt.NoModifier)
        test.wait(150)
    }

    TestCase {
        id: test

        name: "MailBodyView"
        when: false
    }

    Flickable {
        id: scroller

        anchors.fill: parent
        contentHeight: view.height + 900
        interactive: true
        Keys.onPressed: (event) => root.keys.push(event.key)

        MailBodyView {
            id: view

            width: 400
            height: implicitHeight
            onLinkActivated: (url) => root.activated.push(url)
            onLinkPointed: (url) => root.pointed.push(url)
            onContextMenuRequested: (position, url, selection) => root.menus.push([position, url, selection])
            onFound: (matches, current) => root.finds.push([matches, current])
        }
    }

    QtObject {
        id: search

        property bool active: false
        property int marking: 0
        property var asked: []

        function marksOf(field: string, text: string): string {
            asked.push(field + ":" + text)
            for (const [known, marks] of root.searched)
                if (known === text)
                    return marks
            return ""
        }
    }

    TextEdit {
        id: clipboard

        // The stop of Tab after the message.
        activeFocusOnTab: true
        width: 1
        height: 1
        textFormat: Text.PlainText
    }

    // The hostile messages, eight at a time.
    Grid {
        columns: 4

        Repeater {
            id: parked

            delegate: MailBodyView {
                width: 150
                height: 150
                onLinkActivated: root.check("no link acts by itself", false)
            }
        }
    }

    function showHostile() {
        const count = pages.length - harmless
        parked.model = count > 0 ? 16 : 0
        for (let first = 0; first < count; first += parked.count) {
            const used = Math.min(parked.count, count - first)
            for (let at = 0; at < used; ++at)
                (parked.itemAt(at) as MailBodyView).page = pages[harmless + first + at]
            test.wait(0)
            for (let at = 0; at < used; ++at) {
                const one = parked.itemAt(at) as MailBodyView
                until("hostile message " + (first + at), () => one.shown)
                check("the title of " + (first + at), one.engine.title !== "script ran")
            }
            // Time for what comes after the page: a refresh, a script, an autoplay.
            test.wait(60)
            for (let at = 0; at < used; ++at) {
                const one = parked.itemAt(at) as MailBodyView
                check("message " + (first + at) + " stays", one.shown
                      && one.engine.url.toString().startsWith("my-mail-message://"))
            }
        }
        parked.model = 0
    }

    function showColours() {
        check("nothing at first", view.bodyState === "empty" && view.implicitHeight === 0 && !view.engine)
        show("plain")
        untilPixel("the theme's ground", 390, 5, Theme.pane)
        view.paper = true
        test.wait(0)
        until("on paper", () => view.shown)
        untilPixel("white paper", 390, 5, "#ffffff")
        const address = view.engine.url.toString()
        view.darkened = true
        untilPixel("dark paper", 390, 5, Theme.paperDark)
        check("the same page", view.shown && view.engine.url.toString() === address)
        view.darkened = false
        untilPixel("white paper again", 390, 5, "#ffffff")
        view.paper = false
        test.wait(0)
        until("off paper", () => view.shown)
    }

    function showSettings() {
        const settings = view.engine.settings
        check("no other program without a click", settings.unknownUrlSchemePolicy === 2)
        for (const name of ["javascriptEnabled", "pluginsEnabled", "localStorageEnabled", "webGLEnabled",
                            "localContentCanAccessFileUrls", "localContentCanAccessRemoteUrls",
                            "pdfViewerEnabled", "dnsPrefetchEnabled", "errorPageEnabled", "navigateOnDropEnabled",
                            "autoLoadIconsForPage", "fullScreenSupportEnabled", "hyperlinkAuditingEnabled"])
            check(name + " is off", settings[name] === false)
        const profile = view.engine.profile
        check("nothing is kept", profile.offTheRecord && !profile.spellCheckEnabled)
        view.engine.url = "http://example.com/"
        view.engine.reload()
        test.wait(200)
        check("no other address", view.shown && !view.engine.url.toString().startsWith("http"))
        view.engine.url = Qt.binding(() => view.engine.body.address)
        show("tall")
    }

    function showHeights() {
        show("tall")
        check("as high as the message", view.contentHeight === 700, view.contentHeight)
        check("but no higher than the window", view.implicitHeight === 500, view.implicitHeight)
        view.maximumHeight = 2000
        check("or as it may be", view.implicitHeight === 700)
        view.zoom = 2
        until("zoomed in", () => Math.abs(view.contentHeight - 1400) < 2)
        view.zoom = 2.5
        until("and further", () => Math.abs(view.contentHeight - 1750) < 2)
        view.zoom = 1
        until("zoomed out again", () => Math.abs(view.contentHeight - 700) < 2)
        // On a busy computer the page comes to its new zoom long after it was given.
        view.engine.wantedZoom = 2
        view.zoom = 2
        until("zoomed in, once more", () => !view.zooming && Math.abs(view.contentHeight - 1400) < 2)
        view.zoom = 1
        // It is measured only then.
        test.wait(700)
        check("as high as before until then", Math.abs(view.contentHeight - 1400) < 2, view.contentHeight)
        view.engine.wantedZoom = 1
        until("zoomed out, late", () => Math.abs(view.contentHeight - 700) < 2)
        // On its way out it is for a while in a zoom between: that is not the end of it.
        view.zoom = 3
        view.engine.wantedZoom = 3
        until("far in", () => Math.abs(view.contentHeight - 2100) < 2)
        view.engine.wantedZoom = 2.5
        view.zoom = 1
        test.wait(1500)
        check("still on its way", view.zooming)
        view.engine.wantedZoom = 1
        until("all the way out", () => !view.zooming && Math.abs(view.contentHeight - 700) < 2)
        // One that never comes to its zoom is not asked for ever.
        view.zoom = 2
        view.zoomAsks = view.patientZoomAsks
        until("left alone", () => !view.zooming && !view.measuring)
        check("and as high as it is", Math.abs(view.contentHeight - 700) < 2, view.contentHeight)
        view.zoom = 1
        test.wait(600)
        view.engine.wantedZoom = Qt.binding(() => view.pageZoom)
        show("long")
        const narrow = view.contentHeight
        view.width = 100
        until("narrower is higher", () => view.contentHeight > narrow)
        view.width = 400
        until("wider is lower again", () => Math.abs(view.contentHeight - narrow) < 2)
        check("as low as before", Math.abs(view.contentHeight - narrow) < 2, view.contentHeight + " and not " + narrow)
        show("empty")
        check("an empty message is low", view.contentHeight < 60, view.contentHeight)
        view.maximumHeight = 400
    }

    function showParts() {
        show("red")
        untilPixel("its own part", 20, 20, "#c80000")
        view.page = page("green")
        test.wait(0)
        for (let look = 0; look < 12 && !view.shown; ++look)
            check("never the page before", pixel(20, 20) !== "#c80000")
        until("the next page", () => view.shown)
        check("not the part before", pixel(20, 20) !== "#c80000", pixel(20, 20))
        untilPixel("the same name, its own part", 20, 20, "#009600")
        show("foreign")
        test.wait(300)
        check("no part of another message", pixel(20, 20) !== "#c80000" && pixel(20, 20) !== "#009600", pixel(20, 20))
        show("blocked")
        test.wait(300)
        check("no picture unasked", pixel(20, 20) !== "#0000c8")
        show("allowed")
        untilPixel("an allowed picture", 20, 20, "#0000c8")
        const before = view.contentHeight
        until("a picture that comes later makes it higher", () => view.contentHeight > before + 10)
        show("crowded")
        test.wait(600)
        check("no room beside its own large pictures", pixel(20, 20) !== "#0000c8", pixel(20, 20))
        show("mixed")
        test.wait(300)
    }

    // A picture with two frames, that never stops by itself.
    function showMoving() {
        show("moving")
        untilPixel("the first frame", 20, 20, "#c80000")
        untilPixel("the second", 20, 20, "#0000c8")
        untilPixel("and the first again", 20, 20, "#c80000")
        view.engine.still = true
        show("plain")
        show("moving")
        untilPixel("a still picture", 20, 20, "#c80000")
        for (let look = 0; look < 30; ++look) {
            check("it does not move", pixel(20, 20) === "#c80000", pixel(20, 20))
            test.wait(50)
        }
        view.engine.still = Qt.binding(() => Theme.reduceMotion)
        show("plain")
    }

    function showLinks() {
        show("links")
        activated = []
        pointed = []
        test.mouseMove(view, 200, 200)
        test.mouseMove(view, 10, 27)
        until("the link pointed at", () => pointed[pointed.length - 1] === "https://example.com/one?a=b#c")
        test.mouseClick(view, 10, 27)
        until("the link clicked", () => activated.length === 1)
        check("its address", activated[0] === "https://example.com/one?a=b#c")
        test.mouseClick(view, 10, 27, Qt.MiddleButton)
        until("with the middle button", () => activated.length === 2)
        check("its address again", activated[1] === "https://example.com/one?a=b#c")
        test.mouseMove(view, 390, 200)
        until("pointed at nothing", () => pointed[pointed.length - 1] === "")
        check("a click is no focus by keyboard", view.activeFocus && !view.byKeyboard)
        test.mouseClick(view, 10, 27, Qt.RightButton)
        until("the menu", () => menus.length === 1)
        check("its link", menus[0][1] === "https://example.com/one?a=b#c")

        scroller.forceActiveFocus()
        activated = []
        view.forceActiveFocus(Qt.TabFocusReason)
        check("focus by keyboard", view.byKeyboard)
        key(Qt.Key_Return)
        until("Enter on a link", () => activated.length === 1)
        check("the first one", activated[0] === "https://example.com/one?a=b#c", activated[0])
        key(Qt.Key_Tab)
        key(Qt.Key_Return)
        until("Enter on the next", () => activated.length === 2)
        check("which is not a web page", activated[1] === "mailto:a@example.com", activated[1])
        key(Qt.Key_Tab)
        key(Qt.Key_Return)
        until("a place in the message", () => view.engine.scrollPosition.y > 1000)
        check("is told to nobody", activated.length === 2 && view.shown)
        keys = []
        key(Qt.Key_Escape)
        until("Esc goes on", () => keys.includes(Qt.Key_Escape))
        key(Qt.Key_F5)
        until("and what the page has no use for", () => keys.includes(Qt.Key_F5))
        // The engine goes on from the first link after the jump.
        for (let link = 0; link < 4 && view.activeFocus; ++link)
            key(Qt.Key_Tab)
        until("Tab leaves", () => !view.activeFocus)
    }

    // The test's parent looks each of them up in the message, as the core does.
    function showSpelling() {
        show("spelled")
        for (let line = 0; line < 6; ++line) {
            pointed = []
            activated = []
            test.mouseMove(view, 300, 250)
            test.mouseMove(view, 10, 10 + 20 * line)
            until("pointed at link " + line, () => pointed.length > 0 && pointed[pointed.length - 1] !== "")
            test.mouseClick(view, 10, 10 + 20 * line)
            until("chose link " + line, () => activated.length === 1)
            test.mouseClick(view, 10, 10 + 20 * line, Qt.MiddleButton)
            until("chose link " + line + " again", () => activated.length === 2)
            menus = []
            test.mouseClick(view, 10, 10 + 20 * line, Qt.RightButton)
            until("the menu of link " + line, () => menus.length === 1)
            for (const address of [pointed[pointed.length - 1], ...activated, menus[0][1]])
                console.info("LINK " + line + " " + address)
        }
        menus = []
    }

    // The answer of the isolated world, where the marks are.
    function beside(script: string): var {
        let answer
        view.engine.runBeside(script, (value) => answer = value ?? null)
        until("an answer", () => answer !== undefined)
        return answer
    }

    function markedWords(): string {
        return beside("[...CSS.highlights.get('my-mail-search') ?? []].map((one) => { const range = new Range();"
                      + "range.setStart(one.startContainer, one.startOffset);"
                      + "range.setEnd(one.endContainer, one.endOffset); return range.toString() }).join('|')")
    }

    function pixelsOf(colour: color): int {
        const image = test.grabImage(root.contentItem)
        let found = 0
        for (let y = 0; y < 220; ++y)
            for (let x = 0; x < 400; ++x)
                if (image.pixel(x, y).toString() === colour.toString())
                    ++found
        return found
    }

    function pixelsNear(colour: color): int {
        const image = test.grabImage(root.contentItem)
        let found = 0
        for (let y = 0; y < 220; ++y) {
            for (let x = 0; x < 400; ++x) {
                const one = image.pixel(x, y)
                if (Math.abs(one.r - colour.r) + Math.abs(one.g - colour.g) + Math.abs(one.b - colour.b) < 0.05)
                    ++found
            }
        }
        return found
    }

    function showMarks() {
        const words = "budgets|İSTANBUL|ıstanbul|Cafés|cafe|budget|budget"
        view.search = search
        show("marked")
        test.wait(300)
        check("nothing is read without a search", search.asked.length === 0)
        check("nor kept", beside("typeof myMailPieces") === "undefined")
        const markup = beside("document.documentElement.outerHTML")

        search.active = true
        search.marking += 1
        until("the words", () => markedWords() === words)
        check("what was read", search.asked.every((text) => text === "body:" + searched[0][0]), JSON.stringify(search.asked))
        until("their bands", () => pixelsOf(Theme.selection) > 2000)
        check("the page is as it was", beside("document.documentElement.outerHTML") === markup)

        view.paper = true
        until("marked on paper too", () => view.shown && markedWords() === words)
        until("in the light theme's colour", () => pixelsOf(Theme.paperSelection) > 2000)
        // White on the band, the word would not read.
        const white = pixelsOf("#ffffff")
        search.active = false
        until("the bands go", () => pixelsOf(Theme.paperSelection) === 0)
        // The black box holds the white word again, and the paper has the ground of the bands.
        check("the word's own colour is not used", pixelsOf("#ffffff") > white)
        view.darkened = true
        search.active = true
        until("marked on dark paper", () => markedWords() === words)
        const thin = Theme.paperDarkSelection
        const solid = Qt.rgba(thin.r * thin.a + Theme.paperDark.r * (1 - thin.a), thin.g * thin.a + Theme.paperDark.g * (1 - thin.a),
                              thin.b * thin.a + Theme.paperDark.b * (1 - thin.a), 1)
        until("in a band as dark as it is meant", () => pixelsNear(solid) > 2000)
        view.darkened = false
        view.paper = false

        show("clobbered")
        until("the next message", () => markedWords() === "budget")
        check("as it reads", search.asked[search.asked.length - 1] === "body:" + searched[1][0],
              JSON.stringify(search.asked))
        search.asked = []
        show("plain")
        until("one without the words", () => search.asked.includes("body:Hello"))
        check("has none", markedWords() === "")

        show("marked")
        until("back again", () => markedWords() === words)
        search.active = false
        until("the search is over", () => markedWords() === "")
        until("and the bands go", () => pixelsOf(Theme.selection) === 0)
        view.search = null
    }

    // The scroll bar is over the message: from it the pointer comes without having moved in there.
    function showEntering() {
        view.maximumHeight = 300
        show("links")
        for (let time = 0; time < 3; ++time) {
            test.mouseMove(view, 395, 100 + time)
            test.wait(200)
            pointed = []
            test.mouseMove(view, 10 + time, 27)
            until("the link the pointer comes to", () => pointed.includes("https://example.com/one?a=b#c"))
        }
        view.maximumHeight = 400
    }

    function showScrolling() {
        show("long")
        scroller.contentY = 0
        check("it scrolls in here", view.scrolls && view.height === 400)
        check("a step", view.scrollPage(100))
        until("the step", () => Math.abs(view.engine.scrollPosition.y - 100) < 2)
        check("back", view.scrollPage(-500))
        until("at the top", () => view.engine.scrollPosition.y === 0)
        check("not above it", !view.scrollPage(-10))
        view.scrollPage(1e6)
        until("at the end", () => !view.scrollPage(10))
        check("the message's scroll bar", Math.abs(test.findChild(view, "mailScrollBar").position
                                                   + test.findChild(view, "mailScrollBar").size - 1) < 0.01)
        check("what is around it stays", scroller.contentY === 0)
        test.mouseWheel(view, 200, 200, 0, -240)
        until("the wheel goes on at the end", () => scroller.contentY > 0)
        scroller.cancelFlick()
        scroller.contentY = 0
        test.mouseWheel(view, 200, 200, 0, 120)
        until("and back in the message", () => !view.scrolls || view.engine.scrollPosition.y < view.contentHeight - 410)
        check("which has it alone", scroller.contentY === 0)
        // A view that takes the place of one that went goes on where that was.
        view.scrollPage(-1e6)
        until("at the top again", () => view.engine.scrollPosition.y === 0)
        // To a place, however quick the jumps are after each other.
        const end = view.contentHeight - view.height
        for (const jump of [100, 700, 200, 900, 300, 1e6, 50, 400, 1e6]) {
            view.scrollTo(jump)
            test.wait(5)
        }
        until("at the last place, the end", () => view.wanted < 0 && Math.abs(view.engine.scrollPosition.y - end) < 2)
        view.scrollTo(1e6)
        view.scrollTo(120)
        until("at the place that was asked for last",
              () => view.wanted < 0 && Math.abs(view.engine.scrollPosition.y - 120) < 2)
        view.scrollTo(-50)
        until("never above the top", () => view.wanted < 0 && view.engine.scrollPosition.y === 0)
        // Whoever scrolls takes over.
        view.scrollTo(900)
        view.scrollPage(-1)
        check("the jump is given up", view.wanted < 0)
        view.scrollTo(0)
        until("at the top after both", () => view.wanted < 0 && view.engine.scrollPosition.y === 0)
        view.scrollPage(300)
        until("some way down", () => Math.abs(view.place.y - 300) < 2)
        show("plain")
        check("another page is at its top", view.place.y === 0)
        view.place = Qt.point(0, 200)
        view.page = ""
        until("no page", () => view.bodyState === "empty")
        view.place = Qt.point(0, 200)
        show("long")
        until("on where it was", () => Math.abs(view.engine.scrollPosition.y - 200) < 2)
        check("nothing is missing", !view.starved)
        show("plain")
        test.mouseWheel(view, 20, 20, 0, -240)
        until("a message that fits scrolls what is around it", () => scroller.contentY > 0)
        scroller.cancelFlick()
        scroller.contentY = 0
        show("wide")
        check("a wide message scrolls sideways", test.findChild(view, "mailWideScrollBar").size < 0.5)
    }

    function showText() {
        show("plain")
        view.forceActiveFocus(Qt.TabFocusReason)
        view.selectAll()
        test.wait(200)
        view.copy()
        test.wait(300)
        clipboard.text = ""
        clipboard.paste()
        check("copied", clipboard.text.trim() === "Hello", clipboard.text.length)
        clipboard.forceActiveFocus(Qt.TabFocusReason)
        test.wait(300)
        check("what is selected keeps the view", view.inUse)
        show("letter")
        check("until the page goes", !view.inUse)
        view.forceActiveFocus(Qt.TabFocusReason)
        check("so does the keyboard", view.inUse)
        clipboard.forceActiveFocus(Qt.TabFocusReason)
        until("and with neither it can go", () => !view.inUse)
        show("long")
        finds = []
        view.find("needle", false)
        until("found", () => finds.length > 0 && finds[finds.length - 1][0] > 300)
        view.find("needle", false)
        until("the next one", () => finds[finds.length - 1][1] === 2)
        view.find("needle", true)
        until("the one before", () => finds[finds.length - 1][1] === 1)
        view.find("", false)
        show("letter")
        let size = -1
        view.printToPdf((bytes) => size = bytes.byteLength)
        until("a PDF", () => size > 1000)
    }

    function showBusy() {
        activated = []
        show("busy")
        test.wait(500)
        check("it stays as it came", view.shown && view.engine.title === "quiet", view.engine.title)
        check("and asks for nothing", activated.length === 0)
    }

    function showCrash() {
        view.zoom = 1.5
        show("tall")
        until("zoomed", () => Math.abs(view.contentHeight - 1050) < 2)
        console.info("KILL " + view.engine.renderProcessPid)
        until("the crash is told", () => view.bodyState === "failed")
        const retry = test.findChild(view, "mailRetry")
        check("with a way on", retry.visible && view.implicitHeight > 0)
        check("and its reason", test.findChild(view, "mailReason").text.length > 0)
        retry.clicked()
        until("it is back", () => view.shown)
        check("as large as before", Math.abs(view.contentHeight - 1050) < 2, view.contentHeight)
        view.zoom = 1

        view.page = "page-that-never-was"
        until("a page that is gone", () => view.bodyState === "failed")
        view.page = ""
        until("nothing", () => view.bodyState === "empty")
        until("the engine forgets", () => view.engine.url.toString() === "about:blank")
        show("plain")
    }

    Timer {
        interval: 0
        running: true
        onTriggered: {
            test.waitForRendering(root.contentItem)
            for (const part of [root.showColours, root.showSettings, root.showHeights, root.showParts, root.showMoving,
                                root.showLinks, root.showSpelling, root.showEntering, root.showMarks, root.showScrolling,
                                root.showText, root.showBusy, root.showCrash,
                                root.showHostile]) {
                const start = Date.now()
                try {
                    part()
                } catch (error) {
                    root.check(part.name, false, error)
                }
                console.info("done: " + part.name + " in " + (Date.now() - start) + " ms")
            }
            console.info("DONE")
            Qt.exit(root.failed)
        }
    }
}
