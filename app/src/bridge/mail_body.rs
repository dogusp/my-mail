//! What one message view does, in plain Rust: which page it loads, when that is on screen, what went
//! wrong and where its links lead ([`MailBody`](super::mail_view) only carries it to QML).

use my_mail_sanitize::PageColours;

use super::mail_engine::EngineProblem;
use super::mail_page::{Deliver, Load, Missing, ask_again};

/// What the engine shows when there is no page: the message before is gone from its memory.
const EMPTY_PAGE: &str = "about:blank";

/// Why a message is not shown: DESIGN §3.1's "Body error", in plain words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The process that shows the page ended.
    Crashed,
    /// The page did not load, or is gone.
    NotLoaded,
    /// There is no engine to show it with.
    Engine(EngineProblem),
}

impl Failure {
    /// The reason under "Couldn't load this message."
    pub(crate) const fn reason(self) -> &'static str {
        match self {
            Self::Crashed => {
                "Something in it stopped the part of my-mail that shows formatted messages. Trying \
                 again usually helps."
            }
            Self::NotLoaded => "It couldn't be prepared for showing. Trying again usually helps.",
            Self::Engine(EngineProblem::Sandbox) => {
                "my-mail shows formatted messages only inside a sandbox, and this system doesn't \
                 allow one."
            }
            Self::Engine(EngineProblem::Environment | EngineProblem::Profile) => {
                "The part of my-mail that shows formatted messages couldn't be started safely."
            }
        }
    }

    /// Whether trying again can help.
    pub(crate) const fn can_retry(self) -> bool {
        !matches!(self, Self::Engine(_))
    }
}

/// Where the page is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Nothing to show.
    #[default]
    Empty,
    /// On its way: what the engine draws may still be the page before.
    Loading,
    /// The engine has left the page before; the first picture of this one is on its way.
    Arrived,
    /// On screen.
    Shown,
    /// Not shown.
    Failed(Failure),
}

impl Stage {
    /// Its name for QML.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Loading | Self::Arrived => "loading",
            Self::Shown => "shown",
            Self::Failed(_) => "failed",
        }
    }
}

/// What the engine says about loading an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Loaded {
    /// The page and everything in it.
    Succeeded,
    /// It did not come.
    Failed,
}

/// The state of one message view.
#[derive(Debug, Default)]
pub(crate) struct Body {
    page: String,
    colours: Option<PageColours>,
    load: Option<Load>,
    stage: Stage,
}

impl Body {
    /// Where the page is.
    pub(crate) const fn stage(&self) -> Stage {
        self.stage
    }

    /// The address the engine is to load.
    pub(crate) fn address(&self) -> String {
        self.load
            .as_ref()
            .map_or_else(|| EMPTY_PAGE.to_owned(), Load::address)
    }

    /// Shows the page called `page` in `colours`, or nothing when the name is empty. False when that
    /// is what is shown already.
    pub(crate) fn show(&mut self, page: &str, colours: PageColours, deliver: Deliver) -> bool {
        let same = self.page == page && (page.is_empty() || self.colours == Some(colours));
        if same {
            return false;
        }
        page.clone_into(&mut self.page);
        self.colours = Some(colours);
        self.start(deliver);
        true
    }

    /// Loads the page again after a failure that may pass. False when there was none.
    pub(crate) fn retry(&mut self, deliver: Deliver) -> bool {
        let again = matches!(self.stage, Stage::Failed(failure) if failure.can_retry());
        if again {
            self.start(deliver);
        }
        again
    }

    /// Whether it is shown without some of its pictures, which other messages have the room of.
    pub(crate) fn is_starved(&self) -> bool {
        self.load.as_ref().is_some_and(Load::is_starved)
    }

    /// Whether it is shown without pictures that [`feed`](Self::feed) may bring when the reader asks.
    pub(crate) fn lacks_pictures(&self) -> bool {
        self.load.as_ref().is_some_and(Load::lacks_pictures)
    }

    /// The page's name and what is to be said of its pictures. `None` while that is not known: with no page,
    /// and until it is drawn, when nothing was missed so far.
    pub(crate) fn missing(&self) -> Option<(&str, Missing)> {
        let missing = self.load.as_ref()?.missing();
        let is_known = missing != Missing::Nothing || self.stage == Stage::Shown;
        is_known.then_some((&*self.page, missing))
    }

    /// Loads the page again for the pictures there may be room for now: by itself those that are here,
    /// and when the reader `asked` also those that have to be fetched once more. False when it lacks none.
    pub(crate) fn feed(&mut self, asked: bool, deliver: Deliver) -> bool {
        let again = self.is_starved() || (asked && self.lacks_pictures());
        if again && asked {
            ask_again(&self.page);
        }
        if again {
            self.start(deliver);
        }
        again
    }

    fn start(&mut self, deliver: Deliver) {
        // The load before is over first: nothing answers its page any more.
        self.load = None;
        self.stage = Stage::Empty;
        if self.page.is_empty() {
            return;
        }
        self.load = self
            .colours
            .and_then(|colours| Load::start(&self.page, colours, deliver));
        self.stage = match self.load {
            Some(_) => Stage::Loading,
            None => Stage::Failed(Failure::NotLoaded),
        };
    }

    /// The page cannot be shown.
    pub(crate) fn fail(&mut self, failure: Failure) {
        if self.stage != Stage::Empty {
            self.load = None;
            self.stage = Stage::Failed(failure);
        }
    }

    /// The engine has left the page before and begun this one (its title changed, which only a new
    /// page does with scripts off).
    pub(crate) fn arrived(&mut self) {
        if self.stage == Stage::Loading && self.load.as_ref().is_some_and(Load::was_served) {
            self.stage = Stage::Arrived;
        }
    }

    /// The engine has drawn something. It is this page's once it has [`arrived`](Self::arrived).
    pub(crate) fn drawn(&mut self) {
        if self.stage == Stage::Arrived {
            self.stage = Stage::Shown;
        }
    }

    /// The engine is done with `url`. A link that was not followed ends here too, and says nothing
    /// about the page.
    pub(crate) fn loaded(&mut self, url: &str, how: Loaded) {
        if !self.load.as_ref().is_some_and(|load| load.holds(url)) {
            return;
        }
        match (how, self.stage) {
            // Loaded is not drawn: what is on screen can still be the page before.
            (Loaded::Succeeded, Stage::Loading) => self.stage = Stage::Arrived,
            (Loaded::Failed, Stage::Loading | Stage::Arrived) => self.fail(Failure::NotLoaded),
            _ => {}
        }
    }

    /// Whether the engine may go to `url`: to the page it was told to load, once, and nowhere else.
    /// With no page to load, that is the empty one.
    pub(crate) fn may_open(&self, url: &str) -> bool {
        match &self.load {
            Some(load) => load.may_open(url),
            None => url == EMPTY_PAGE,
        }
    }

    /// The address to report for a link at `url` that the pointer or the keyboard is on, or that was
    /// chosen; `None` for a place in the message itself and for whatever is no link to the outside.
    pub(crate) fn link(url: &str) -> Option<&str> {
        const OUTSIDE: [&str; 3] = ["https:", "http:", "mailto:"];
        let scheme_ends = url.find(':')? + 1;
        let scheme = url[..scheme_ends].to_ascii_lowercase();
        OUTSIDE.contains(&&*scheme).then_some(url)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use my_mail_sanitize::{Colour, Policy, RemoteContent, sanitize};

    use super::*;
    use crate::bridge::mail_page::{Page, PublishedPage, SharedRoom, answer, publish};

    const BLACK: Colour = Colour {
        red: 0,
        green: 0,
        blue: 0,
    };
    const DARK: PageColours = PageColours {
        background: BLACK,
        text: BLACK,
        link: BLACK,
        quote: BLACK,
        dark: true,
    };
    const LIGHT: PageColours = PageColours {
        dark: false,
        ..DARK
    };

    fn page() -> PublishedPage {
        let message = sanitize("<p>x", &Policy::default());
        let room = SharedRoom::default();
        publish(Page::new(
            message,
            RemoteContent::Block,
            HashMap::new(),
            &room,
        ))
    }

    fn nobody() -> Deliver {
        Arc::new(|_, _| {})
    }

    #[test]
    fn a_page_without_its_pictures_is_loaded_again_when_there_is_room() {
        let room = SharedRoom::default();
        let picture = |side: u32| {
            let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
            bytes.extend([side.to_be_bytes(), side.to_be_bytes()].concat());
            my_mail_pictures::Picture::read(bytes).unwrap()
        };
        let pages: Vec<_> = (0..3)
            .map(|_| {
                let parts: HashMap<_, _> =
                    ["a", "b"].map(|id| (id.to_owned(), picture(8000))).into();
                let message = sanitize("x", &Policy::default());
                publish(Page::new(message, RemoteContent::Block, parts, &room))
            })
            .collect();
        let mut bodies = [Body::default(), Body::default(), Body::default()];
        for (body, page) in bodies.iter_mut().zip(&pages) {
            assert!(!body.is_starved() && !body.feed(false, nobody()));
            body.show(page.name(), DARK, nobody());
        }
        let [first, second, third] = &mut bodies;
        assert!(!first.is_starved() && !second.is_starved() && third.is_starved());
        assert_eq!(first.missing(), None, "it is not drawn yet");
        assert_eq!(third.missing(), Some((pages[2].name(), Missing::Askable)));
        assert!(
            third.feed(true, nobody()) && third.lacks_pictures(),
            "still no room"
        );
        let before = third.address();
        first.show("", DARK, nobody());
        assert!(third.feed(false, nobody()) && !third.is_starved());
        assert_ne!(third.address(), before);
        assert_eq!(third.stage(), Stage::Loading);
        assert!(
            !third.lacks_pictures() && !third.feed(true, nobody()),
            "it has them all"
        );
        assert_eq!(third.missing(), None);
        serve(third);
        third.arrived();
        third.drawn();
        assert_eq!(third.missing(), Some((pages[2].name(), Missing::Nothing)));
        first.show("", LIGHT, nobody());
        assert_eq!(first.missing(), None, "it shows nothing");
    }

    /// The engine asks for the page.
    fn serve(body: &Body) {
        answer(&body.address(), "", 1, || None);
    }

    #[test]
    fn a_page_is_on_screen_only_when_the_engine_draws_this_one() {
        let page = page();
        let mut body = Body::default();
        assert_eq!(
            (body.stage().name(), &*body.address()),
            ("empty", EMPTY_PAGE)
        );
        assert!(body.show(page.name(), DARK, nobody()));
        assert_eq!(body.stage(), Stage::Loading);
        assert!(body.may_open(&body.address()));
        assert!(!body.may_open(EMPTY_PAGE) && !body.may_open("https://example.com/"));

        // The engine still draws the page before, and its title may still change.
        body.drawn();
        body.arrived();
        body.drawn();
        assert_eq!(body.stage(), Stage::Loading);

        serve(&body);
        assert!(!body.may_open(&body.address()));
        body.drawn();
        assert_eq!(body.stage(), Stage::Loading);
        body.arrived();
        assert_eq!(body.stage(), Stage::Arrived);
        assert_eq!(body.stage().name(), "loading");
        body.drawn();
        assert_eq!(body.stage(), Stage::Shown);
        body.arrived();
        assert_eq!(body.stage(), Stage::Shown);
    }

    #[test]
    fn a_page_that_is_all_there_has_arrived_whatever_else_was_said() {
        let page = page();
        let mut body = Body::default();
        body.show(page.name(), DARK, nobody());
        serve(&body);
        body.loaded("https://example.com/", Loaded::Failed);
        body.loaded("my-mail-message://l0/", Loaded::Succeeded);
        assert_eq!(body.stage(), Stage::Loading);
        body.loaded(&body.address(), Loaded::Succeeded);
        assert_eq!(body.stage(), Stage::Arrived);
        body.loaded(&body.address(), Loaded::Succeeded);
        assert_eq!(body.stage(), Stage::Arrived);
        body.drawn();
        assert_eq!(body.stage(), Stage::Shown);
        // A link that was not followed.
        body.loaded(&body.address(), Loaded::Failed);
        assert_eq!(body.stage(), Stage::Shown);
    }

    #[test]
    fn another_page_or_theme_is_another_load() {
        let (first, second) = (page(), page());
        let mut body = Body::default();
        body.show(first.name(), DARK, nobody());
        let one = body.address();
        assert!(!body.show(first.name(), DARK, nobody()));
        assert_eq!(body.address(), one);
        assert!(body.show(first.name(), LIGHT, nobody()));
        let two = body.address();
        assert!(body.show(second.name(), LIGHT, nobody()));
        assert!(two != one && body.address() != two);
        assert!(!body.may_open(&two));

        assert!(body.show("", LIGHT, nobody()));
        assert_eq!((body.stage(), &*body.address()), (Stage::Empty, EMPTY_PAGE));
        assert!(!body.show("", DARK, nobody()));
        body.fail(Failure::Crashed);
        assert_eq!(body.stage(), Stage::Empty);
    }

    #[test]
    fn a_crash_is_told_and_can_be_tried_again() {
        let page = page();
        let mut body = Body::default();
        assert!(!body.retry(nobody()));
        body.show(page.name(), DARK, nobody());
        serve(&body);
        body.loaded(&body.address(), Loaded::Succeeded);
        body.drawn();
        assert!(!body.retry(nobody()));
        let before = body.address();
        body.fail(Failure::Crashed);
        assert_eq!(body.stage().name(), "failed");
        assert_eq!(body.address(), EMPTY_PAGE);
        assert!(body.may_open(EMPTY_PAGE));
        assert!(body.retry(nobody()));
        assert_eq!(body.stage(), Stage::Loading);
        assert!(body.may_open(&body.address()) && body.address() != before);
    }

    #[test]
    fn a_page_that_is_gone_or_has_no_engine_fails() {
        let gone = page().name().to_owned();
        let mut body = Body::default();
        body.show(&gone, DARK, nobody());
        assert_eq!(body.stage(), Stage::Failed(Failure::NotLoaded));
        body.retry(nobody());
        assert_eq!(body.stage(), Stage::Failed(Failure::NotLoaded));

        let page = page();
        body.show(page.name(), DARK, nobody());
        body.fail(Failure::Engine(EngineProblem::Sandbox));
        assert!(!body.retry(nobody()));

        body.show(page.name(), LIGHT, nobody());
        serve(&body);
        body.loaded(&body.address(), Loaded::Failed);
        assert_eq!(body.stage(), Stage::Failed(Failure::NotLoaded));
    }

    #[test]
    fn every_failure_has_its_words() {
        let all = [
            Failure::Crashed,
            Failure::NotLoaded,
            Failure::Engine(EngineProblem::Sandbox),
            Failure::Engine(EngineProblem::Environment),
            Failure::Engine(EngineProblem::Profile),
        ];
        for failure in all {
            assert!(failure.reason().ends_with('.'));
            let promises = failure.reason().contains("Trying again");
            assert_eq!(promises, failure.can_retry());
        }
    }

    #[test]
    fn only_links_to_the_outside_are_reported() {
        for link in [
            "https://example.com/a?b#c",
            "HTTP://example.com/",
            "mailto:a@example.com",
        ] {
            assert_eq!(Body::link(link), Some(link));
        }
        for other in [
            "my-mail-message://l1/#place",
            "",
            "javascript:alert(1)",
            "file:///etc/hostname",
            "my-mail-cid:a",
            "tel:1",
            "chrome://crash/",
            "nonsense",
        ] {
            assert_eq!(Body::link(other), None, "{other}");
        }
    }
}
