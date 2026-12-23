//! What the message view shows and what its engine may ask for, in plain Rust (ARCHITECTURE §7.2).
//!
//! A message to be shown is [`publish`]ed as a [`Page`]; QML only ever gets its name. Each time a
//! view shows it, the page is loaded under an address made for that one load
//! (`my-mail-message://l7/`). The engine reports every request it wants to make to [`judge`], and those
//! that pass are answered by [`answer`] from the load they belong to: its page once, the parts of its
//! message, and the remote pictures of a message whose reader allowed them, which my-mail fetches
//! itself. A request that belongs to no load, or to one that is over, gets nothing.
//!
//! All of it lives on Qt's thread, where the engine asks.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use my_mail_pictures::{FetchError, Pending, Picture, PictureLoader, PictureProblem, PictureRoom};
use my_mail_sanitize::{
    MAX_MESSAGE_PIXELS, PageColours, RemoteContent, Sanitized, content_id_of, remote_picture_url,
};

/// The scheme of a page's address.
const MESSAGE_SCHEME: &str = "my-mail-message";

/// The address a remote picture's request is turned into: an inline part without a name, which no
/// message has (`content_id_of` gives none for it and the sanitiser writes none).
const PICTURE_ADDRESS: &str = "my-mail-cid:?picture=";

/// How many requests for remote pictures one load may make. A large newsletter has a hundred.
const MAX_REMOTE_PICTURES: usize = 1000;

/// The most pixels the pictures of one conversation may have in the views there are at one time: those
/// of two messages that are as full as one may be. The views far from the screen are gone, but messages
/// of a line each stand on it by the dozen.
const MAX_LIVE_PIXELS: u64 = 2 * MAX_MESSAGE_PIXELS;

/// The most bytes of fetched pictures that are kept for one conversation, for the views that come back.
const MAX_KEPT_BYTES: usize = 64 * 1024 * 1024;

/// What the pictures of all messages shown together share.
#[derive(Clone, Default)]
pub(crate) struct SharedRoom(Arc<Mutex<Used>>);

#[derive(Default)]
struct Used {
    pixels: u64,
    bytes: usize,
}

impl SharedRoom {
    fn used<T>(&self, change: impl FnOnce(&mut Used) -> T) -> T {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// What one load has of the [`SharedRoom`]. It goes back with the load, and with the last fetch that
/// was on its way for it.
struct Share {
    room: SharedRoom,
    taken: Mutex<u64>,
    /// A picture was left out for want of room here: another time it may have some.
    starved: AtomicBool,
}

impl Share {
    fn of(room: &SharedRoom) -> Self {
        Self {
            room: room.clone(),
            taken: Mutex::default(),
            starved: AtomicBool::default(),
        }
    }

    fn take(&self, pixels: u64) -> bool {
        let fits = self.room.used(|used| {
            let with = used.pixels.saturating_add(pixels);
            let fits = with <= MAX_LIVE_PIXELS;
            if fits {
                used.pixels = with;
            }
            fits
        });
        if fits {
            *self.taken.lock().unwrap_or_else(PoisonError::into_inner) += pixels;
        } else {
            self.starved.store(true, Ordering::Relaxed);
        }
        fits
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let taken = *self.taken.get_mut().unwrap_or_else(PoisonError::into_inner);
        self.room.used(|used| used.pixels -= taken);
    }
}

/// The remote pictures a page has had, by their addresses: a view that comes back shows them again
/// without asking for them, so its sender learns nothing from the scrolling and they stay without a
/// connection.
struct Kept {
    room: SharedRoom,
    pictures: Mutex<HashMap<String, Picture>>,
}

impl Kept {
    fn get(&self, url: &str) -> Option<Picture> {
        let pictures = self.pictures.lock().unwrap_or_else(PoisonError::into_inner);
        pictures.get(url).cloned()
    }

    fn keep(&self, url: String, picture: &Picture) {
        let mut pictures = self.pictures.lock().unwrap_or_else(PoisonError::into_inner);
        if pictures.contains_key(&url) {
            return;
        }
        let size = picture.bytes().len();
        let fits = self.room.used(|used| {
            let fits = used.bytes + size <= MAX_KEPT_BYTES;
            if fits {
                used.bytes += size;
            }
            fits
        });
        if fits {
            pictures.insert(url, picture.clone());
        }
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let pictures = self
            .pictures
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        let size: usize = pictures.values().map(|kept| kept.bytes().len()).sum();
        self.room.used(|used| used.bytes -= size);
    }
}

/// A message as it is shown.
pub(crate) struct Page {
    html: Html,
    remote: RemoteContent,
    parts: Arc<HashMap<String, Picture>>,
    kept: Arc<Kept>,
}

enum Html {
    Message(Arc<Sanitized>),
    /// Markup nobody cleaned, to test that the view needs no help from the sanitiser.
    #[cfg(feature = "test-endpoints")]
    Raw(String),
}

impl Page {
    /// The page of `message`, sanitised with `remote` as its policy. `parts` are its inline pictures by
    /// Content-ID (without angle brackets); what is no picture has no place in it. `room` is shared with
    /// the messages that are shown together with it.
    pub(crate) fn new(
        message: impl Into<Arc<Sanitized>>,
        remote: RemoteContent,
        parts: impl Into<Arc<HashMap<String, Picture>>>,
        room: &SharedRoom,
    ) -> Self {
        Self {
            html: Html::Message(message.into()),
            remote,
            parts: parts.into(),
            kept: Self::kept(room),
        }
    }

    #[cfg(feature = "test-endpoints")]
    pub(crate) fn raw(
        html: String,
        remote: RemoteContent,
        parts: HashMap<String, Picture>,
    ) -> Self {
        Self {
            html: Html::Raw(html),
            remote,
            parts: parts.into(),
            kept: Self::kept(&SharedRoom::default()),
        }
    }

    fn kept(room: &SharedRoom) -> Arc<Kept> {
        Arc::new(Kept {
            room: room.clone(),
            pictures: Mutex::default(),
        })
    }

    /// The pixels of the message's own pictures: those in its HTML and its parts.
    fn own_pixels(&self) -> u64 {
        let inside = match &self.html {
            Html::Message(message) => message.report().data_pixels,
            #[cfg(feature = "test-endpoints")]
            Html::Raw(_) => 0,
        };
        self.parts
            .values()
            .fold(inside, |sum, part| sum.saturating_add(part.pixels()))
    }

    /// What the message's own pictures leave for remote ones.
    fn room(&self) -> PictureRoom {
        let mut room = match &self.html {
            Html::Message(message) => PictureRoom::beside(message.report().data_pixels),
            #[cfg(feature = "test-endpoints")]
            Html::Raw(_) => PictureRoom::default(),
        };
        for part in self.parts.values() {
            // The core lets none in that has no room.
            let _ = room.take(part);
        }
        room
    }

    fn html(&self, colours: &PageColours) -> String {
        match &self.html {
            Html::Message(message) => message.page(colours),
            #[cfg(feature = "test-endpoints")]
            Html::Raw(html) => html.clone(),
        }
    }

    /// The policy that goes with the page. The page brings one of its own; this one also holds for
    /// markup before it is read and for what a page cannot forbid itself: `sandbox` takes scripts,
    /// forms, frames' tricks and `<meta http-equiv="refresh">` away. Without `own` pictures the engine
    /// does not even read those inside the HTML.
    fn policy(&self, own: bool) -> String {
        let data = if own { " data:" } else { "" };
        let https = match self.remote {
            RemoteContent::Block => "",
            RemoteContent::Allow => " https:",
        };
        format!(
            "default-src 'none'; img-src my-mail-cid:{data}{https}; style-src 'unsafe-inline'; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'none'; \
             sandbox allow-same-origin allow-popups"
        )
    }
}

impl fmt::Debug for Page {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Page")
            .field("remote", &self.remote)
            .field("parts", &self.parts.len())
            .finish_non_exhaustive()
    }
}

/// What a request is for, as the engine says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// The page itself.
    Page,
    /// A picture in it.
    Picture,
    /// Anything else: frames, style sheets, fonts, media, scripts, prefetches, icons…
    Other,
}

/// What becomes of a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// It ends here.
    Refuse,
    /// It goes on to [`answer`].
    Pass,
    /// It goes on under this address.
    Redirect(String),
}

/// What a request is answered with.
pub(crate) enum Answer {
    /// Nothing.
    Refuse,
    /// The page's HTML and its policy.
    Page {
        /// The HTML.
        html: String,
        /// Its Content-Security-Policy.
        policy: String,
    },
    /// An inline part.
    Part(Picture),
    /// A remote picture on its way; the load's `deliver` gets it.
    Later,
}

#[derive(Default)]
struct Registry {
    next: Cell<u64>,
    pages: RefCell<HashMap<String, Arc<Page>>>,
    loads: RefCell<HashMap<String, Rc<LoadState>>>,
}

thread_local! {
    static REGISTRY: Registry = Registry::default();
}

impl Registry {
    fn number(&self) -> u64 {
        self.next.replace(self.next.get() + 1)
    }
}

/// A message that can be shown, for as long as this lives. The views know it by [`name`](Self::name).
#[derive(Debug)]
#[must_use = "a page is gone when this is dropped"]
pub(crate) struct PublishedPage {
    name: String,
}

impl PublishedPage {
    /// The page's name: what `MailBodyView.page` takes.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for PublishedPage {
    fn drop(&mut self) {
        // Not there any more when Qt's thread ends.
        let _ = REGISTRY.try_with(|registry| registry.pages.borrow_mut().remove(&self.name));
    }
}

/// Makes `page` available to the views. Call it on Qt's thread.
pub(crate) fn publish(page: Page) -> PublishedPage {
    REGISTRY.with(|registry| {
        let name = format!("page-{}", registry.number());
        registry
            .pages
            .borrow_mut()
            .insert(name.clone(), Arc::new(page));
        PublishedPage { name }
    })
}

/// One showing of a page in one view. Dropped, its address leads nowhere and its pictures are no
/// longer fetched.
#[derive(Debug)]
#[must_use = "a load is over when this is dropped"]
pub(crate) struct Load {
    host: String,
}

struct LoadState {
    page: Arc<Page>,
    colours: PageColours,
    deliver: Deliver,
    /// The page was handed out: it is, once.
    served: Cell<bool>,
    /// The remote pictures asked for, by the number in their address.
    remote: RefCell<HashMap<u64, String>>,
    asked: Cell<usize>,
    /// What is left for them. The loader's thread takes from it.
    room: Arc<Mutex<PictureRoom>>,
    share: Arc<Share>,
    /// There was room for the message's own pictures.
    own: bool,
    /// Pictures on their way, by the engine's request.
    pending: RefCell<HashMap<u64, Pending>>,
}

impl Load {
    /// Prepares to show the page called `name`; `None` when there is none (any more).
    pub(crate) fn start(name: &str, colours: PageColours, deliver: Deliver) -> Option<Self> {
        REGISTRY.with(|registry| {
            let page = registry.pages.borrow().get(name).map(Arc::clone)?;
            let host = format!("l{}", registry.number());
            let share = Share::of(&page.kept.room);
            let state = LoadState {
                own: share.take(page.own_pixels()),
                share: Arc::new(share),
                room: Arc::new(Mutex::new(page.room())),
                page,
                colours,
                deliver,
                served: Cell::new(false),
                remote: RefCell::default(),
                asked: Cell::new(0),
                pending: RefCell::default(),
            };
            registry
                .loads
                .borrow_mut()
                .insert(host.clone(), Rc::new(state));
            Some(Self { host })
        })
    }

    /// Where the page is.
    pub(crate) fn address(&self) -> String {
        address_of(&self.host)
    }

    /// Whether `url` is in this load's page: the page, or a place in it.
    pub(crate) fn holds(&self, url: &str) -> bool {
        let page = url.split_once('#').map_or(url, |(page, _)| page);
        page == self.address()
    }

    /// Whether the engine may go to `url` by itself: only to this load's page, and only the first
    /// time.
    pub(crate) fn may_open(&self, url: &str) -> bool {
        url == self.address() && !self.was_served()
    }

    /// Whether it had to do without a picture because other messages have the room now.
    pub(crate) fn is_starved(&self) -> bool {
        find(&self.host).is_some_and(|load| load.share.starved.load(Ordering::Relaxed))
    }

    /// Whether the engine has been given the page.
    pub(crate) fn was_served(&self) -> bool {
        find(&self.host).is_some_and(|load| load.served.get())
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        let gone = REGISTRY.try_with(|registry| registry.loads.borrow_mut().remove(&self.host));
        // Dropped here, after the registry is free again: cancelling runs code of the runtime's.
        drop(gone);
    }
}

fn address_of(host: &str) -> String {
    format!("{MESSAGE_SCHEME}://{host}/")
}

fn find(host: &str) -> Option<Rc<LoadState>> {
    REGISTRY.with(|registry| registry.loads.borrow().get(host).map(Rc::clone))
}

/// The load whose page is, or is at, `url`.
fn load_of(url: &str) -> Option<Rc<LoadState>> {
    let rest = url.strip_prefix(MESSAGE_SCHEME)?.strip_prefix("://")?;
    find(rest.split('/').next()?)
}

/// What becomes of the engine's request for `url`, made by the page at `initiator`.
pub(crate) fn judge(url: &str, purpose: Purpose, initiator: &str) -> Verdict {
    match purpose {
        Purpose::Page => {
            let load = load_of(url).filter(|load| !load.served.get());
            match load.and_then(|_| url.strip_suffix('/')) {
                Some(_) if url.matches('/').count() == 3 => Verdict::Pass,
                _ => Verdict::Refuse,
            }
        }
        Purpose::Picture => {
            let Some(load) = load_of(initiator) else {
                return Verdict::Refuse;
            };
            if url.starts_with(PICTURE_ADDRESS) || content_id_of(url).is_some() {
                return Verdict::Pass;
            }
            load.redirect(url)
        }
        Purpose::Other => Verdict::Refuse,
    }
}

impl LoadState {
    /// A remote picture, if the reader allowed them: fetched by my-mail under an address of its
    /// own.
    fn redirect(&self, url: &str) -> Verdict {
        if self.page.remote != RemoteContent::Allow
            || !url.starts_with("https:")
            || self.asked.get() >= MAX_REMOTE_PICTURES
        {
            return Verdict::Refuse;
        }
        let Some(url) = remote_picture_url(url) else {
            return Verdict::Refuse;
        };
        self.asked.set(self.asked.get() + 1);
        let number = REGISTRY.with(Registry::number);
        self.remote.borrow_mut().insert(number, url.into());
        Verdict::Redirect(format!("{PICTURE_ADDRESS}{number}"))
    }

    /// Gets the remote picture at `url`: the one there was before, or a new one.
    fn remote_picture<'loader>(
        &self,
        url: String,
        request: u64,
        loader: impl FnOnce() -> Option<&'loader PictureLoader>,
    ) -> Answer {
        if let Some(picture) = self.page.kept.get(&url) {
            let fits = fitting(&self.room, &self.share, &picture).is_ok();
            return if fits {
                Answer::Part(picture)
            } else {
                Answer::Refuse
            };
        }
        loader()
            .and_then(|loader| self.fetch(url, request, loader))
            .map_or(Answer::Refuse, |()| Answer::Later)
    }

    fn fetch(&self, url: String, request: u64, loader: &PictureLoader) -> Option<()> {
        let (deliver, room) = (Arc::clone(&self.deliver), Arc::clone(&self.room));
        let (share, kept) = (Arc::clone(&self.share), Arc::clone(&self.page.kept));
        let address = url.clone();
        let fitting = move |picture: Picture| {
            kept.keep(address, &picture);
            fitting(&room, &share, &picture)?;
            Ok(picture)
        };
        match loader.load(url, move |result| {
            deliver(request, result.and_then(fitting));
        }) {
            Ok(pending) => {
                self.pending.borrow_mut().insert(request, pending);
                Some(())
            }
            Err(error) => {
                tracing::error!(%error, "no remote pictures");
                None
            }
        }
    }
}

/// Takes the room for a remote `picture`: what its own message leaves, and what the others do.
fn fitting(
    room: &Mutex<PictureRoom>,
    share: &Share,
    picture: &Picture,
) -> Result<(), PictureProblem> {
    let mut room = room.lock().unwrap_or_else(PoisonError::into_inner);
    let mut left = *room;
    left.take(picture)?;
    if !share.take(picture.pixels()) {
        return Err(PictureProblem::NoRoom);
    }
    *room = left;
    Ok(())
}

/// Takes a remote picture, or why there is none, for one of the engine's requests. It is called on
/// the loader's thread.
pub(crate) type Deliver = Arc<dyn Fn(u64, Result<Picture, FetchError>) + Send + Sync>;

/// The answer to the engine's `request` that [`judge`] let pass; it is checked here once more, since
/// this is where something is given away. `loader` fetches remote pictures; it is only asked for when
/// there is one to fetch.
pub(crate) fn answer<'loader>(
    url: &str,
    initiator: &str,
    request: u64,
    loader: impl FnOnce() -> Option<&'loader PictureLoader>,
) -> Answer {
    if url.starts_with(MESSAGE_SCHEME) {
        let Some(load) = load_of(url).filter(|load| !load.served.replace(true)) else {
            return Answer::Refuse;
        };
        return Answer::Page {
            html: load.page.html(&load.colours),
            policy: load.page.policy(load.own),
        };
    }
    let Some(load) = load_of(initiator) else {
        return Answer::Refuse;
    };
    if let Some(number) = url.strip_prefix(PICTURE_ADDRESS) {
        let url = number
            .parse()
            .ok()
            .and_then(|number: u64| load.remote.borrow_mut().remove(&number));
        return url.map_or(Answer::Refuse, |url| {
            load.remote_picture(url, request, loader)
        });
    }
    content_id_of(url)
        .filter(|_| load.own)
        .and_then(|id| load.page.parts.get(&id).cloned())
        .map_or(Answer::Refuse, Answer::Part)
}

/// The engine's `request` for a remote picture is over: answered, or no longer wanted. A fetch that
/// still runs is stopped.
pub(crate) fn over(request: u64) {
    let pending = REGISTRY.try_with(|registry| {
        let loads = registry.loads.borrow();
        loads
            .values()
            .find_map(|load| load.pending.borrow_mut().remove(&request))
    });
    drop(pending);
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use my_mail_pictures::Fetcher;
    use my_mail_sanitize::{Colour, Policy, sanitize};

    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x03\0\0\0\x02";

    const COLOURS: PageColours = PageColours {
        background: Colour {
            red: 1,
            green: 2,
            blue: 3,
        },
        text: Colour {
            red: 4,
            green: 5,
            blue: 6,
        },
        link: Colour {
            red: 7,
            green: 8,
            blue: 9,
        },
        dark: true,
    };

    fn page(html: &str, remote: RemoteContent, parts: &[&str]) -> Page {
        let policy = Policy {
            remote_content: remote,
            ..Policy::default()
        };
        let picture = Picture::read(PNG.to_vec()).unwrap();
        let parts: HashMap<_, _> = parts
            .iter()
            .map(|id| ((*id).to_owned(), picture.clone()))
            .collect();
        Page::new(
            sanitize(html, &policy),
            remote,
            parts,
            &SharedRoom::default(),
        )
    }

    fn start(name: &str) -> Option<Load> {
        Load::start(name, COLOURS, Arc::new(|_, _| {}))
    }

    /// The answer when remote pictures are on their way to nowhere: no name has an address.
    fn answer(url: &str, initiator: &str) -> Answer {
        let nowhere = SocketAddr::from(([127, 0, 0, 1], 9));
        let certificate = rcgen::generate_simple_self_signed([]).unwrap();
        let fetcher = Fetcher::for_tests(HashMap::new(), nowhere, certificate.cert.der()).unwrap();
        let loader = PictureLoader::new(fetcher);
        super::answer(url, initiator, 1, || Some(&loader))
    }

    fn is_refused(url: &str, initiator: &str) -> bool {
        matches!(answer(url, initiator), Answer::Refuse)
    }

    #[test]
    fn a_page_is_served_once_and_only_as_the_page() {
        let published = publish(page("<p>hello", RemoteContent::Block, &[]));
        let load = start(published.name()).unwrap();
        let address = load.address();
        assert!(load.may_open(&address));
        assert!(!load.may_open("https://example.com/"));
        for purpose in [Purpose::Picture, Purpose::Other] {
            assert_eq!(judge(&address, purpose, &address), Verdict::Refuse);
        }
        for other in [
            format!("{address}x"),
            format!("{address}?x"),
            "my-mail-message://l999999/".to_owned(),
            "my-mail-message:l1".to_owned(),
            "https://example.com/".to_owned(),
            "file:///etc/hostname".to_owned(),
        ] {
            assert_eq!(judge(&other, Purpose::Page, ""), Verdict::Refuse, "{other}");
        }
        assert_eq!(judge(&address, Purpose::Page, ""), Verdict::Pass);
        let Answer::Page { html, policy } = answer(&address, "") else {
            panic!("the page is served");
        };
        assert!(html.contains("<p>hello</p>") && html.contains("#010203"));
        assert!(policy.contains("sandbox") && !policy.contains("https:"));

        // Going back to it, reloading it, framing it.
        assert!(!load.may_open(&address));
        assert_eq!(judge(&address, Purpose::Page, ""), Verdict::Refuse);
        assert!(is_refused(&address, ""));
    }

    #[test]
    fn a_place_in_the_page_is_in_the_page() {
        let published = publish(page("x", RemoteContent::Block, &[]));
        let load = start(published.name()).unwrap();
        assert!(load.holds(&load.address()));
        assert!(load.holds(&format!("{}#place", load.address())));
        assert!(!load.holds("https://example.com/#place"));
    }

    #[test]
    fn parts_are_given_to_their_own_message_only() {
        let first = publish(page("x", RemoteContent::Block, &["a@example.com"]));
        let second = publish(page("x", RemoteContent::Block, &["b@example.com"]));
        let one = start(first.name()).unwrap();
        let two = start(second.name()).unwrap();
        let url = "my-mail-cid:a@example.com";
        assert_eq!(judge(url, Purpose::Picture, &one.address()), Verdict::Pass);
        assert!(matches!(answer(url, &one.address()), Answer::Part(_)));
        assert!(is_refused(url, &two.address()));
        assert!(is_refused("my-mail-cid:b@example.com", &one.address()));
        for initiator in ["", "null", "https://example.com", "my-mail-message://"] {
            assert_eq!(judge(url, Purpose::Picture, initiator), Verdict::Refuse);
            assert!(is_refused(url, initiator), "{initiator}");
        }
        assert_eq!(judge(url, Purpose::Other, &one.address()), Verdict::Refuse);
        assert_eq!(judge(url, Purpose::Page, ""), Verdict::Refuse);
        let over = one.address();
        drop(one);
        assert!(is_refused(url, &over));
    }

    #[test]
    fn remote_pictures_are_fetched_only_when_they_are_allowed() {
        let blocked = publish(page("x", RemoteContent::Block, &[]));
        let allowed = publish(page("x", RemoteContent::Allow, &[]));
        let no = start(blocked.name()).unwrap();
        let yes = start(allowed.name()).unwrap();
        let url = "https://example.com/a.png";
        assert_eq!(judge(url, Purpose::Picture, &no.address()), Verdict::Refuse);
        assert_eq!(judge(url, Purpose::Other, &yes.address()), Verdict::Refuse);
        for never in [
            "http://example.com/a.png",
            "https://127.0.0.1/a.png",
            "https://router.lan/a.png",
            "ftp://example.com/a.png",
            "file:///etc/hostname",
            "data:text/html,x",
        ] {
            let verdict = judge(never, Purpose::Picture, &yes.address());
            assert_eq!(verdict, Verdict::Refuse, "{never}");
        }
        let Verdict::Redirect(address) = judge(url, Purpose::Picture, &yes.address()) else {
            panic!("the picture is fetched");
        };
        assert_eq!(
            judge(&address, Purpose::Picture, &yes.address()),
            Verdict::Pass
        );
        // The address is no other message's, and good for one answer.
        assert!(is_refused(&address, &no.address()));
        assert!(matches!(answer(&address, &yes.address()), Answer::Later));
        assert!(is_refused(&address, &yes.address()));
        assert!(is_refused("my-mail-cid:?picture=x", &yes.address()));
    }

    #[test]
    fn remote_pictures_get_the_room_the_messages_own_leave() {
        let picture = |side: u32| {
            let mut bytes = PNG[..16].to_vec();
            bytes.extend([side.to_be_bytes(), side.to_be_bytes()].concat());
            Picture::read(bytes).unwrap()
        };
        let policy = Policy::allowing_remote_pictures();
        let parts = |count: usize| -> HashMap<_, _> {
            (0..count).map(|n| (n.to_string(), picture(8000))).collect()
        };
        // Two of them fill it.
        for own in 0..=2 {
            let page = Page::new(
                sanitize("x", &policy),
                RemoteContent::Allow,
                parts(own),
                &SharedRoom::default(),
            );
            let published = publish(page);
            let load = start(published.name()).unwrap();
            let state = find(&load.host).unwrap();
            let mut room = state.room.lock().unwrap();
            for _ in own..2 {
                assert!(room.take(&picture(8000)).is_ok(), "{own}");
            }
            assert!(room.take(&picture(1)).is_err(), "{own}");
        }
    }

    /// A picture of `side` × `side` pixels.
    fn square(side: u32) -> Picture {
        let mut bytes = PNG[..16].to_vec();
        bytes.extend([side.to_be_bytes(), side.to_be_bytes()].concat());
        Picture::read(bytes).unwrap()
    }

    /// A message with two parts that fill it, beside the others in `room`.
    fn full(room: &SharedRoom) -> PublishedPage {
        let parts: HashMap<_, _> = ["a", "b"].map(|id| (id.to_owned(), square(8000))).into();
        let message = sanitize("x", &Policy::allowing_remote_pictures());
        publish(Page::new(message, RemoteContent::Allow, parts, room))
    }

    fn policy_of(load: &Load) -> String {
        let Answer::Page { policy, .. } = answer(&load.address(), "") else {
            panic!("the page is served");
        };
        policy
    }

    #[test]
    fn the_messages_shown_together_share_the_room_for_pictures() {
        let room = SharedRoom::default();
        let pages = [full(&room), full(&room), full(&room)];
        let part = |load: &Load| answer("my-mail-cid:a", &load.address());
        let first = start(pages[0].name()).unwrap();
        let second = start(pages[1].name()).unwrap();
        let third = start(pages[2].name()).unwrap();
        for load in [&first, &second] {
            assert!(!load.is_starved());
            assert!(policy_of(load).contains(" data:"));
            assert!(matches!(part(load), Answer::Part(_)));
        }
        // It is shown without: neither its parts nor what is inside its HTML.
        assert!(third.is_starved());
        assert!(!policy_of(&third).contains("data:"));
        assert!(matches!(part(&third), Answer::Refuse));
        let state = find(&third.host).unwrap();
        assert_eq!(
            fitting(&Mutex::default(), &state.share, &square(1)),
            Err(PictureProblem::NoRoom)
        );
        // Another conversation has its own.
        assert!(
            !start(full(&SharedRoom::default()).name())
                .unwrap()
                .is_starved()
        );

        // What one gives back is there for the next.
        drop(first);
        let again = start(pages[2].name()).unwrap();
        assert!(!again.is_starved());
        drop((state, second, third, again));
        assert_eq!(room.used(|used| used.pixels), 0);
    }

    #[test]
    fn a_remote_picture_takes_from_both_rooms_or_from_none() {
        let shared = SharedRoom::default();
        let share = Share::of(&shared);
        let message = Mutex::new(PictureRoom::beside(MAX_MESSAGE_PIXELS - 1));
        assert!(fitting(&message, &share, &square(2)).is_err());
        assert!(
            !share.starved.load(Ordering::Relaxed),
            "it is its message's limit"
        );
        assert_eq!(shared.used(|used| used.pixels), 0);
        assert!(share.take(MAX_LIVE_PIXELS));
        assert!(fitting(&message, &share, &square(1)).is_err());
        assert!(share.starved.load(Ordering::Relaxed));
        assert_eq!(
            *message.lock().unwrap(),
            PictureRoom::beside(MAX_MESSAGE_PIXELS - 1)
        );
        assert!(!share.take(u64::MAX));
        drop(share);
        assert_eq!(shared.used(|used| used.pixels), 0);
    }

    #[test]
    fn a_view_that_comes_back_does_not_ask_for_its_pictures_again() {
        let room = SharedRoom::default();
        let page = |room| {
            let message = sanitize("x", &Policy::allowing_remote_pictures());
            publish(Page::new(
                message,
                RemoteContent::Allow,
                HashMap::new(),
                room,
            ))
        };
        let published = page(&room);
        let url = "https://example.com/a.png";
        let ask = |load: &Load| {
            let Verdict::Redirect(address) = judge(url, Purpose::Picture, &load.address()) else {
                panic!("the picture is asked for");
            };
            answer(&address, &load.address())
        };
        let load = start(published.name()).unwrap();
        assert!(matches!(ask(&load), Answer::Later));
        let kept = Arc::clone(&find(&load.host).unwrap().page.kept);
        kept.keep(url.to_owned(), &square(3));
        kept.keep(url.to_owned(), &square(3));
        assert_eq!(
            room.used(|used| used.bytes),
            square(3).bytes().len(),
            "once"
        );
        drop(load);
        let load = start(published.name()).unwrap();
        let Answer::Part(picture) = ask(&load) else {
            panic!("it is there already");
        };
        assert_eq!(picture, square(3));
        // It counts like any other, and is not shown without room.
        assert_eq!(room.used(|used| used.pixels), 9);
        let rest = Share::of(&room);
        assert!(rest.take(MAX_LIVE_PIXELS - 9));
        assert!(matches!(ask(&load), Answer::Refuse));

        // There is an end to what is kept, and it goes with the page.
        room.used(|used| used.bytes += MAX_KEPT_BYTES);
        kept.keep("https://example.com/b.png".to_owned(), &square(3));
        assert!(kept.get("https://example.com/b.png").is_none());
        room.used(|used| used.bytes -= MAX_KEPT_BYTES);
        drop((published, load, kept));
        assert_eq!(room.used(|used| used.bytes), 0);
    }

    #[test]
    fn a_message_cannot_ask_for_pictures_without_end() {
        let published = publish(page("x", RemoteContent::Allow, &[]));
        let load = start(published.name()).unwrap();
        for number in 0..MAX_REMOTE_PICTURES + 5 {
            let url = format!("https://example.com/{number}.png");
            let passes = judge(&url, Purpose::Picture, &load.address()) != Verdict::Refuse;
            assert_eq!(passes, number < MAX_REMOTE_PICTURES);
        }
    }

    #[test]
    fn a_page_lives_as_long_as_it_is_published_or_shown() {
        let published = publish(page("x", RemoteContent::Block, &["a"]));
        let name = published.name().to_owned();
        let load = start(&name).unwrap();
        drop(published);
        assert!(start(&name).is_none());
        assert!(matches!(answer(&load.address(), ""), Answer::Page { .. }));
        assert!(matches!(
            answer("my-mail-cid:a", &load.address()),
            Answer::Part(_)
        ));
        assert!(start("").is_none());
    }

    #[test]
    fn debug_output_says_nothing_about_the_message() {
        let page = page("<p>secret", RemoteContent::Allow, &["secret@example.com"]);
        assert_eq!(format!("{page:?}"), "Page { remote: Allow, parts: 1, .. }");
    }
}
