//! What a screen reader gets of HTML messages from the running app, read from its AT-SPI tree on a desk of
//! its own ([`desk`]) while it is used with the keyboard. The engine and every view of a message begin
//! after the screen reader in most tests, and before it in one.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use std::time::{Duration, Instant};

use desk::pointer::Eyes;
use desk::{App, Desk, PATIENCE, Visit, first_sign_in, keysym};
use serde_json::json;
use zbus::OwnedObjectPath;
use zbus::proxy::CacheProperties;

/// AT-SPI's numbers for states, as bits of the first word.
const FOCUSABLE: u32 = 1 << 11;
const FOCUSED: u32 = 1 << 12;
const SHOWING: u32 = 1 << 25;

/// An object of the app: whose it is and its path.
type Object = (String, OwnedObjectPath);

#[derive(Debug, Clone)]
struct Seen {
    role: String,
    name: String,
    states: u32,
    /// Inside an HTML message.
    in_page: bool,
    object: Object,
}

impl Seen {
    fn is(&self, role: &str, name: &str) -> bool {
        self.role == role && self.name.trim() == name && self.has(SHOWING)
    }

    fn has(&self, state: u32) -> bool {
        self.states & state != 0
    }
}

struct Reader {
    _eyes: Eyes,
    connection: zbus::Connection,
}

impl Reader {
    fn open(desk: &mut Desk) -> Option<Self> {
        let Some(eyes) = Eyes::open(desk) else {
            assert!(
                std::env::var_os("CI").is_none(),
                "CI must have at-spi2-core for this test"
            );
            return None;
        };
        let connection = desk.connection();
        Some(Self {
            _eyes: eyes,
            connection,
        })
    }

    async fn proxy(&self, object: &Object, interface: &'static str) -> zbus::Proxy<'static> {
        zbus::proxy::Builder::new(&self.connection)
            .destination(object.0.clone())
            .path(object.1.clone())
            .interface(interface)
            .cache_properties(CacheProperties::No)
            .build()
            .await
            .unwrap()
    }

    /// All that shows, in the order it is read. Something may go while it is looked at: that is not there.
    async fn walk(&self) -> Vec<Seen> {
        let root = OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root").unwrap();
        let mut left = vec![(("org.a11y.atspi.Registry".to_owned(), root), false)];
        let mut seen = Vec::new();
        while let Some((object, in_page)) = left.pop() {
            let it = self.proxy(&object, "org.a11y.atspi.Accessible").await;
            let role: String = it.call("GetRoleName", &()).await.unwrap_or_default();
            let states: Vec<u32> = it.call("GetState", &()).await.unwrap_or_default();
            let states = states.first().copied().unwrap_or_default();
            if states & SHOWING == 0
                && !matches!(&*role, "desktop frame" | "application")
                && !in_page
            {
                continue;
            }
            let name: String = it.get_property("Name").await.unwrap_or_default();
            let is_page = in_page || role == "web document";
            let children: Vec<Object> = it.call("GetChildren", &()).await.unwrap_or_default();
            left.extend(children.into_iter().rev().map(|child| (child, is_page)));
            seen.push(Seen {
                role,
                name,
                states,
                in_page,
                object,
            });
        }
        seen
    }

    /// The tree once it is as `is` wants it.
    fn wait(&self, desk: &Desk, what: &str, is: impl Fn(&[Seen]) -> bool) -> Vec<Seen> {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let seen = desk.runtime.block_on(self.walk());
            if is(&seen) {
                return seen;
            }
            assert!(Instant::now() < deadline, "never {what}: {seen:#?}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// A page with everything that must not come out of it: what the message hides, what is taken out of it, and
/// words for screen readers that differ from those on the screen.
const PAGE: &str = "<div style=\"display:none\">Hidden words</div><h1>The harvest is in</h1>\
    <p>Read <a href=\"https://example.com/one\">the story</a> or \
    <a href=\"https://example.com/two\">the figures</a>.</p>\
    <img src=\"https://pictures.example.com/a.png\" alt=\"A blocked picture\" width=\"80\" height=\"40\">\
    <script>document.write('Script words')</script><form><input value=\"Form words\"></form>\
    <iframe src=\"https://example.com/frame\" title=\"Frame words\"></iframe>\
    <p aria-label=\"Other words\">Last words</p>";

/// How many paragraphs the long message has: 100 KB.
const PARAGRAPHS: usize = 1300;

/// The messages, the newest first: two alone, a conversation of three, one without markup, a long one, and two
/// of one endless word, without markup and with it.
fn fill(desk: &Desk) {
    let long: Vec<String> = (0..PARAGRAPHS)
        .map(|at| {
            format!("<p>Paragraph {at} of it: the light was better than I remembered, and dry.</p>")
        })
        .collect();
    let long = long.concat();
    let word = "x".repeat(1_000_000);
    let word_in_html = format!("<p>{word}</p>");
    let mut mailbox = desk.graph.mailbox();
    for (order, (id, html)) in [
        ("first", PAGE),
        (
            "second",
            "<p>Another one, <a href=\"https://example.com/more\">more</a></p>",
        ),
        ("talk-3", "<p>Third of the talk</p>"),
        ("talk-2", "<p>Second of the talk</p>"),
        ("talk-1", "<p>First of the talk</p>"),
        (
            "plain",
            "Hello,\r\n\r\n> read https://example.com/plan\r\n\r\nPriya",
        ),
        ("long", &long),
        ("word", &word),
        ("word-html", &word_in_html),
    ]
    .into_iter()
    .enumerate()
    {
        mailbox.add_message(id, "f-inbox", 1_000_000 - u32::try_from(order).unwrap());
        let message = mailbox.messages.get_mut(id).unwrap();
        let is_talk = id.starts_with("talk");
        // The unread ones of a conversation are open.
        message.read = !is_talk;
        if is_talk {
            "c-talk".clone_into(&mut message.conversation);
        }
        message.properties.insert(
            "body".to_owned(),
            json!({"contentType": if matches!(id, "plain" | "word") { "text" } else { "html" }, "content": html}),
        );
    }
}

/// The app with a screen reader, on the first message.
fn begin() -> Option<(Desk, Reader, App)> {
    let mut desk = Desk::new()?;
    let reader = Reader::open(&mut desk)?;
    fill(&desk);
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    app.press(&[keysym::HOME]);
    Some((desk, reader, app))
}

/// How a desktop tells its programs that a screen reader runs.
struct Bus(String);

#[zbus::interface(name = "org.a11y.Bus")]
impl Bus {
    fn get_address(&self) -> &str {
        &self.0
    }
}

struct Status(bool);

#[zbus::interface(name = "org.a11y.Status")]
impl Status {
    #[zbus(property)]
    fn is_enabled(&self) -> bool {
        self.0
    }

    #[zbus(property)]
    fn screen_reader_enabled(&self) -> bool {
        self.0
    }
}

/// Where something is in the tree, which is the order it is read in.
fn place(seen: &[Seen], role: &str, name: &str) -> usize {
    seen.iter()
        .position(|one| one.is(role, name))
        .unwrap_or_else(|| panic!("no {role} {name:?} among {seen:#?}"))
}

#[test]
fn every_html_message_is_read_in_its_order() {
    let Some((desk, reader, app)) = begin() else {
        return;
    };
    let seen = reader.wait(&desk, "the first message", |seen| {
        seen.iter().any(|one| one.is("label", "Last words"))
    });
    let order = [
        ("heading", "Subject first"),
        ("label", "Someone"),
        ("push button", "Show once"),
        ("web document", "Message text"),
        ("heading", "The harvest is in"),
        ("link", "the story"),
        ("link", "the figures"),
        ("graphic", "A blocked picture"),
        ("label", "Last words"),
    ]
    .map(|(role, name)| place(&seen, role, name));
    assert!(order.is_sorted(), "{order:?} in {seen:#?}");
    for hidden in ["Hidden", "Script", "Form", "Frame", "Other"] {
        let found = seen
            .iter()
            .find(|one| one.in_page && one.name.contains(hidden));
        assert!(found.is_none(), "{found:?}");
    }
    let nameless: Vec<&Seen> = seen
        .iter()
        .filter(|one| one.in_page && one.has(FOCUSABLE) && one.name.is_empty())
        .collect();
    assert!(nameless.is_empty(), "{nameless:#?}");

    // The next message, and one after the other the views of a conversation.
    app.press(&[keysym::DOWN]);
    let seen = reader.wait(&desk, "the second message", |seen| {
        seen.iter().any(|one| one.is("link", "more"))
    });
    assert!(
        !seen.iter().any(|one| one.name.contains("harvest")),
        "the message before is still there: {seen:#?}"
    );
    app.press(&[keysym::DOWN]);
    let words = ["Third", "Second", "First"].map(|which| format!("{which} of the talk"));
    let seen = reader.wait(&desk, "the conversation", |seen| {
        words
            .iter()
            .all(|words| seen.iter().any(|one| one.is("label", words)))
    });
    let order = words.map(|words| place(&seen, "label", &words));
    assert!(order.is_sorted(), "{order:?} in {seen:#?}");
}

#[test]
fn the_keyboard_goes_through_the_links_of_a_message() {
    let Some((desk, reader, mut app)) = begin() else {
        return;
    };
    reader.wait(&desk, "the first message", |seen| {
        seen.iter().any(|one| one.is("link", "the figures"))
    });
    app.press(&[keysym::RETURN]);
    app.focus("readingAloud");
    for item in [
        "senderRow",
        "senderDetailsArrow",
        "picturesOnce",
        "picturesAlways",
    ] {
        app.press(&[keysym::TAB]);
        app.focus(item);
    }
    let on = |role: &str, name: &str| {
        reader.wait(&desk, &format!("the keyboard on {name:?}"), |seen| {
            seen.iter()
                .any(|one| one.is(role, name) && one.has(FOCUSED))
        })
    };
    app.press(&[keysym::TAB]);
    on("link", "the story");
    app.press(&[keysym::TAB]);
    on("link", "the figures");
    desk.visits.lock().unwrap().push(Visit::Stay);
    app.press(&[keysym::RETURN]);
    desk.wait_until("the link is opened", |desk| {
        desk.opened()
            .last()
            .is_some_and(|(_, url)| url == "https://example.com/two")
    });
    // Out again, backwards.
    app.press(&[keysym::SHIFT, keysym::TAB]);
    on("link", "the story");
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.focus("picturesAlways");
    on("push button", "Always for Someone");

    // What a screen reader presses goes the way of a click: the message can still open nothing itself.
    let seen = on("push button", "Always for Someone");
    let link = seen[place(&seen, "link", "the story")].object.clone();
    desk.visits.lock().unwrap().push(Visit::Stay);
    let pressed: bool = desk.runtime.block_on(async {
        let link = reader.proxy(&link, "org.a11y.atspi.Action").await;
        let count: i32 = link.get_property("NActions").await.unwrap();
        let mut press = None;
        for index in 0..count {
            let name: String = link.call("GetName", &(index,)).await.unwrap();
            if name == "Press" {
                press = Some(index);
            }
        }
        link.call("DoAction", &(press.expect("a link can be pressed"),))
            .await
            .unwrap()
    });
    assert!(pressed);
    desk.wait_until("the link is opened", |desk| {
        desk.opened()
            .last()
            .is_some_and(|(_, url)| url == "https://example.com/one")
    });
}

/// The text where the keyboard is, which is what a screen reader walks through.
struct Text {
    proxy: zbus::Proxy<'static>,
}

impl Text {
    fn wait(desk: &Desk, reader: &Reader) -> Self {
        let is_it = |one: &Seen| one.is("label", "Message text") && one.has(FOCUSED);
        let seen = reader.wait(desk, "the text with the keyboard", |seen| {
            seen.iter().any(is_it)
        });
        let it = seen.iter().find(|one| is_it(one)).unwrap();
        // The last thing in the message: reading on ends with it.
        let after = seen.iter().skip_while(|one| !is_it(one)).nth(1);
        assert!(after.is_none_or(|one| !one.in_page), "{after:?}");
        let proxy = reader.proxy(&it.object, "org.a11y.atspi.Text");
        Self {
            proxy: desk.runtime.block_on(proxy),
        }
    }

    /// All of it; `None` when another text took its place meanwhile, as one does when a body arrives.
    fn all(&self, desk: &Desk) -> Option<String> {
        let read = async {
            let length: i32 = self.proxy.get_property("CharacterCount").await?;
            let text: String = self.proxy.call("GetText", &(0, length)).await?;
            Ok::<_, zbus::Error>((length, text))
        };
        match desk.runtime.block_on(read) {
            Ok((length, text)) => {
                assert_eq!(
                    text.encode_utf16().count(),
                    usize::try_from(length).unwrap()
                );
                // What Qt ends a line with.
                Some(text.replace('\u{2029}', "\n"))
            }
            Err(error) if is_gone(&error) => None,
            Err(error) => panic!("the text cannot be read: {error}"),
        }
    }

    /// The line at a place, and where it begins and ends.
    fn line(&self, desk: &Desk, place: i32) -> (String, i32, i32) {
        const LINE: u32 = 3;
        let asked = (place, LINE);
        let line = self.proxy.call("GetStringAtOffset", &asked);
        desk.runtime.block_on(line).unwrap()
    }

    /// The line that begins at a place in `all`, and where the next one does; none after the last.
    fn line_and_next(&self, desk: &Desk, all: &str, place: i32) -> (String, Option<i32>) {
        let (line, start, end) = self.line(desk, place);
        assert!(
            start == place && end >= place,
            "{line:?} from {start} to {end}, not from {place}"
        );
        let units: Vec<u16> = all.encode_utf16().collect();
        // A paragraph's mark is between its last line and the next one.
        let next = match units.get(usize::try_from(end).unwrap()) {
            None => None,
            Some(&mark) if mark == u16::from(b'\n') => Some(end + 1),
            Some(_) => Some(end),
        };
        (line.replace(['\n', '\u{2029}'], ""), next)
    }

    fn go_to(&self, desk: &Desk, place: i32) {
        let asked = (place,);
        let gone = self.proxy.call::<_, _, bool>("SetCaretOffset", &asked);
        assert!(desk.runtime.block_on(gone).unwrap());
        assert_eq!(self.place(desk), place);
    }

    fn place(&self, desk: &Desk) -> i32 {
        let place = self.proxy.get_property("CaretOffset");
        desk.runtime.block_on(place).unwrap()
    }
}

/// Whether an object is not there any more.
fn is_gone(error: &zbus::Error) -> bool {
    use zbus::fdo::Error::{UnknownInterface, UnknownObject};
    match error {
        zbus::Error::FDO(error) => matches!(**error, UnknownInterface(_) | UnknownObject(_)),
        zbus::Error::MethodError(name, ..) => matches!(
            name.as_str(),
            "org.freedesktop.DBus.Error.UnknownInterface"
                | "org.freedesktop.DBus.Error.UnknownObject"
        ),
        _ => false,
    }
}

/// The next message, with the keyboard on it.
fn open_next(app: &mut App) {
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    app.press(&[keysym::DOWN]);
    app.expect("message shown");
    app.press(&[keysym::RETURN]);
    app.focus("readingAloud");
}

/// The text once it holds the last words of a message.
fn read_to(desk: &Desk, reader: &Reader, words: &str) -> (Text, String) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        // With the body comes another text.
        let text = Text::wait(desk, reader);
        let all = text.all(desk);
        if let Some(all) = &all
            && all.contains(words)
        {
            return (text, all.clone());
        }
        assert!(Instant::now() < deadline, "no {words:?} in {all:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_message_is_walked_through_by_line_and_letter() {
    let Some((desk, reader, mut app)) = begin() else {
        return;
    };
    app.expect_all(&["message shown", "body=\"html\""]);
    app.press(&[keysym::RETURN]);
    app.focus("readingAloud");
    let (text, all) = read_to(&desk, &reader, "Last words");
    let lines: Vec<&str> = all.lines().collect();
    assert!(lines[0].starts_with("Someone, "), "{lines:?}");
    let word = lines[2].trim_end_matches('.').rsplit(' ').next().unwrap();
    assert_eq!(
        lines[1..],
        [
            "Pictures blocked to protect your privacy.",
            &format!("Message text begins, {word}."),
            "The harvest is in",
            "Read the story or the figures.",
            "A blocked picture",
            "Last words",
            &format!("Message text ends, {word}."),
        ]
    );
    // It is walked through from its start, line by line, and nothing of it is passed over.
    assert_eq!(text.place(&desk), 0);
    let mut at = Some(0);
    let mut walked = String::new();
    while let Some(place) = at {
        text.go_to(&desk, place);
        let (line, next) = text.line_and_next(&desk, &all, place);
        walked.push_str(&line);
        at = next;
    }
    assert_eq!(walked, all.replace('\n', ""));

    // A conversation from its top, then one without markup.
    open_next(&mut app);
    read_to(&desk, &reader, "Another one, more");
    open_next(&mut app);
    let (_, all) = read_to(&desk, &reader, "First of the talk");
    let order = ["Third", "Second", "First"].map(|which| all.find(&format!("{which} of the talk")));
    assert!(order[0].is_some() && order.is_sorted(), "{all:?}");
    open_next(&mut app);
    let (_, all) = read_to(&desk, &reader, "\nPriya");
    assert!(
        all.contains("Hello,\n") && all.contains("read https://example.com/plan\n"),
        "{all:?}"
    );
}

#[test]
fn a_long_message_is_walked_through_to_its_end() {
    let Some((desk, reader, mut app)) = begin() else {
        return;
    };
    // The last of ours.
    for _ in 0..4 {
        app.press(&[keysym::DOWN]);
    }
    reader.wait(&desk, "the long message", |seen| {
        seen.iter()
            .any(|one| one.name.starts_with("Paragraph 0 of it"))
    });
    app.press(&[keysym::RETURN]);
    app.focus("readingAloud");
    let last = format!("Paragraph {} of it", PARAGRAPHS - 1);
    let (text, all) = read_to(&desk, &reader, &last);
    assert!(all.len() > 80_000, "{}", all.len());
    let length = i32::try_from(all.encode_utf16().count()).unwrap();
    let started = Instant::now();
    let mut at = 0;
    // Two lines of ours come first: who it is by, and that the message begins.
    for _ in 0..101 {
        at = text.line_and_next(&desk, &all, at).1.unwrap();
        text.go_to(&desk, at);
    }
    let (line, _) = text.line_and_next(&desk, &all, at);
    assert!(line.starts_with("Paragraph 99 of it"), "{line:?}");
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "100 lines took {took:?}");
    text.go_to(&desk, length - 5);
    let (end, ..) = text.line(&desk, length - 5);
    assert!(end.starts_with("Message text ends, "), "{end:?}");
    // The message came along.
    reader.wait(&desk, "the end on the screen", |seen| {
        seen.iter().any(|one| {
            one.is(
                "label",
                &format!("{last}: the light was better than I remembered, and dry."),
            )
        })
    });
}

/// Words that never end, which Qt lays out many times over: the window answers all the same, and what is read
/// says that there is more.
#[test]
fn an_endless_word_does_not_stop_the_window() {
    let Some((desk, reader, mut app)) = begin() else {
        return;
    };
    for _ in 0..4 {
        app.press(&[keysym::DOWN]);
    }
    app.expect("message shown");
    app.press(&[keysym::RETURN]);
    app.focus("readingAloud");
    let started = Instant::now();
    for _ in 0..2 {
        open_next(&mut app);
        let (text, all) = read_to(&desk, &reader, "too long to read here to its end");
        assert!(all.len() < 210_000, "{}", all.len());
        let place = i32::try_from(all.find("xxx").unwrap()).unwrap();
        assert!(text.line(&desk, place).0.starts_with("xxx"));
    }
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    let took = started.elapsed();
    assert!(took < Duration::from_secs(12), "it took {took:?}");
    let is_collected = |line: &String| line.contains("collected for a screen reader");
    assert!(app.seen.iter().any(is_collected));
}

#[test]
fn a_screen_reader_that_starts_later_reads_what_is_shown() {
    const PLACE: &str = "/org/a11y/bus";
    let Some(mut desk) = Desk::new() else {
        return;
    };
    let Some(reader) = Reader::open(&mut desk) else {
        return;
    };
    // The app is not told; it asks, as on a real desktop.
    desk.is_read_aloud = false;
    let desktop = desk
        .runtime
        .block_on(
            zbus::connection::Builder::address(desk.address.as_str())
                .name("org.a11y.Bus")
                .serve_at(PLACE, Bus(desk.address.clone()))
                .serve_at(PLACE, Status(false))
                .build(),
        )
        .unwrap();
    fill(&desk);
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    app.press(&[keysym::HOME]);
    app.expect_all(&["message shown", "body=\"html\""]);
    // The view is made and its page is drawn.
    std::thread::sleep(Duration::from_secs(2));
    let seen = desk.runtime.block_on(reader.walk());
    assert!(!seen.iter().any(|one| one.role == "frame"), "{seen:#?}");

    desk.runtime.block_on(async {
        let status = desktop
            .object_server()
            .interface::<_, Status>(PLACE)
            .await
            .unwrap();
        status.get_mut().await.0 = true;
        let status_now = status.get().await;
        status_now
            .is_enabled_changed(status.signal_emitter())
            .await
            .unwrap();
        status_now
            .screen_reader_enabled_changed(status.signal_emitter())
            .await
            .unwrap();
    });
    reader.wait(&desk, "the message that was there", |seen| {
        seen.iter().any(|one| one.is("link", "the story"))
    });
    app.press(&[keysym::RETURN]);
    app.focus("readingAloud");
    read_to(&desk, &reader, "Last words");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    app.press(&[keysym::DOWN]);
    reader.wait(&desk, "the message after it", |seen| {
        seen.iter().any(|one| one.is("link", "more"))
    });
}
