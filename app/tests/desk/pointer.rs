//! The eyes and ears of a desk. The pointer finds what it presses the way a screen reader does, by the role and the
//! name on the accessibility bus (AT-SPI), so a control that says nothing of itself cannot be found.

use std::pin::Pin;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use std::sync::{Arc, Mutex};

use zbus::OwnedObjectPath;
use zbus::export::futures_core::Stream;
use zbus::proxy::CacheProperties;

use super::{Desk, PATIENCE, guarded, stop};

/// Where distributions put the registry every program with an interface reports to.
const REGISTRIES: [&str; 3] = [
    "/usr/libexec/at-spi2-registryd",
    "/usr/lib/at-spi2-core/at-spi2-registryd",
    "/usr/lib/at-spi2-registryd",
];

/// AT-SPI's number for "showing", in the first word of an object's states.
const SHOWING: u32 = 1 << 25;

/// An object of the app: whose it is and its path.
type Object = (String, OwnedObjectPath);

pub(crate) struct Eyes {
    registry: Child,
    connection: zbus::Connection,
    heard: Arc<Mutex<Vec<String>>>,
}

impl Eyes {
    /// To be opened before the app starts, which reports to it then. The desk's own bus is the
    /// accessibility bus too: the usual launcher would have the user's session start the registry. `None`
    /// when AT-SPI is not installed.
    pub(crate) fn open(desk: &mut Desk) -> Option<Self> {
        let registry = REGISTRIES
            .iter()
            .find(|path| std::path::Path::new(path).exists())?;
        let registry = guarded(registry)
            .env("AT_SPI_BUS_ADDRESS", &desk.address)
            .env("DBUS_SESSION_BUS_ADDRESS", &desk.address)
            .env("XDG_RUNTIME_DIR", desk.folder.join("run"))
            .env("HOME", desk.folder.join("home"))
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        desk.is_read_aloud = true;
        let connection = desk.connection();
        let eyes = Self {
            registry,
            connection,
            heard: Arc::default(),
        };
        desk.wait_until("the registry runs", |desk| {
            !desk.runtime.block_on(eyes.look()).is_empty()
        });
        let ears = desk.connection();
        desk.runtime.block_on(eyes.listen(ears));
        Some(eyes)
    }

    /// Notes what a screen reader hears: what is announced, and each control that gets the keyboard with
    /// its role, its name and its description. The events have a connection of their own: one that is full of
    /// them brings no answers, and each event is asked about.
    async fn listen(&self, ears: zbus::Connection) {
        let registry = OwnedObjectPath::try_from("/org/a11y/atspi/registry").unwrap();
        let registry = ("org.a11y.atspi.Registry".to_owned(), registry);
        let registry = self.proxy(&registry, "org.a11y.atspi.Registry").await;
        for event in ["object:announcement", "object:state-changed:focused"] {
            let none: [&str; 0] = [];
            let () = registry
                .call("RegisterEvent", &(event, &none[..], ""))
                .await
                .unwrap();
        }
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.a11y.atspi.Event.Object")
            .build()
            .unwrap();
        let mut events = zbus::MessageStream::for_match_rule(rule, &ears, None)
            .await
            .unwrap();
        let (connection, heard) = (self.connection.clone(), Arc::clone(&self.heard));
        tokio::spawn(async move {
            while let Some(Ok(event)) =
                std::future::poll_fn(|context| Pin::new(&mut events).poll_next(context)).await
            {
                if let Some(words) = words_of(&connection, &event).await {
                    heard.lock().unwrap().push(words);
                }
            }
        });
    }

    /// Waits until something with these words was heard; what was heard before it is forgotten.
    pub(crate) fn hears(&self, words: &str) -> String {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let mut heard = self.heard.lock().unwrap();
            if let Some(place) = heard.iter().position(|said| said.contains(words)) {
                return heard.drain(..=place).next_back().unwrap();
            }
            assert!(
                Instant::now() < deadline,
                "{words:?} is not among {heard:#?}"
            );
            drop(heard);
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// What was heard since the last time.
    pub(crate) fn heard(&self) -> Vec<String> {
        std::mem::take(&mut self.heard.lock().unwrap())
    }

    /// Whether something that shows has these words in its name.
    pub(crate) fn sees(&self, desk: &Desk, words: &str) -> bool {
        let seen = desk.runtime.block_on(self.look());
        seen.iter().any(|(_, name, _)| name.contains(words))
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

    /// Whether the button with this name is on, for a screen reader; `None` when it is none that can be on.
    pub(crate) fn is_on(&self, desk: &Desk, name: &str) -> Option<bool> {
        const CHECKED: u32 = 1 << 4;
        const CHECKABLE: u32 = 1 << (41 - 32);
        let states: Vec<u32> = desk.runtime.block_on(async {
            for object in self.showing().await {
                let it = self.proxy(&object, "org.a11y.atspi.Accessible").await;
                let said: String = it.get_property("Name").await.unwrap_or_default();
                if said == name {
                    return it.call("GetState", &()).await.unwrap_or_default();
                }
            }
            Vec::new()
        });
        let [low, high] = states[..] else {
            panic!("nothing is called {name:?}");
        };
        (high & CHECKABLE != 0).then_some(low & CHECKED != 0)
    }

    /// Everything that shows, what stands above the rest last. Something may go while it is looked at: that is
    /// not there.
    async fn showing(&self) -> Vec<Object> {
        let root = OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root").unwrap();
        let mut left = vec![("org.a11y.atspi.Registry".to_owned(), root)];
        let mut seen = Vec::new();
        while let Some(object) = left.pop() {
            let it = self.proxy(&object, "org.a11y.atspi.Accessible").await;
            let role: String = it.call("GetRoleName", &()).await.unwrap_or_default();
            let states: Vec<u32> = it.call("GetState", &()).await.unwrap_or_default();
            let shows = states.first().is_some_and(|states| states & SHOWING != 0);
            // The registry and the application are no part of the screen.
            if !shows && !matches!(&*role, "desktop frame" | "application") {
                continue;
            }
            let children: Vec<Object> = it.call("GetChildren", &()).await.unwrap_or_default();
            // The windows that opened last come last, and stand above the others.
            left.extend(children.into_iter().rev());
            seen.push(object);
        }
        seen
    }

    /// Everything that shows: its role, its name and its middle.
    async fn look(&self) -> Vec<(String, String, (i32, i32))> {
        let mut seen = Vec::new();
        for object in self.showing().await {
            let it = self.proxy(&object, "org.a11y.atspi.Accessible").await;
            let role: String = it.call("GetRoleName", &()).await.unwrap_or_default();
            let name: String = it.get_property("Name").await.unwrap_or_default();
            let place = self.proxy(&object, "org.a11y.atspi.Component").await;
            let place: Result<((i32, i32, i32, i32),), _> =
                place.call("GetExtents", &(0_u32,)).await;
            if let Ok(((x, y, width, height),)) = place {
                seen.push((role, name, (x + width / 2, y + height / 2)));
            }
        }
        seen
    }

    /// Every name that shows.
    pub(crate) fn names(&self, desk: &Desk) -> Vec<String> {
        let seen = desk.runtime.block_on(self.look());
        seen.into_iter().map(|(_, name, _)| name).collect()
    }

    /// Where the button or the field with this name is on the screen, once it shows and stands still;
    /// the one that opened last when there are several.
    pub(crate) fn place(&self, desk: &Desk, name: &str) -> (i32, i32) {
        self.place_of(desk, name, |role, said| {
            matches!(role, "push button" | "button menu" | "text") && said == name
        })
    }

    /// Where the row of a list with these words is.
    pub(crate) fn row(&self, desk: &Desk, words: &str) -> (i32, i32) {
        self.place_of(desk, words, |role, said| {
            role == "list item" && said.contains(words)
        })
    }

    /// The same for whatever has a role and a name that `is` says yes to.
    pub(crate) fn place_of(
        &self,
        desk: &Desk,
        what: &str,
        is: impl Fn(&str, &str) -> bool,
    ) -> (i32, i32) {
        let deadline = Instant::now() + PATIENCE;
        let mut before = None;
        loop {
            let seen = desk.runtime.block_on(self.look());
            let now = seen
                .iter()
                .rfind(|(role, said, _)| is(role, said))
                .map(|(_, _, place)| *place);
            if let Some(place) = now
                && now == before
            {
                return place;
            }
            before = now;
            assert!(Instant::now() < deadline, "no {what:?} among {seen:#?}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// What an event of AT-SPI is to somebody who listens.
async fn words_of(connection: &zbus::Connection, event: &zbus::Message) -> Option<String> {
    let header = event.header();
    let body = event.body();
    let body: zbus::Structure<'_> = body.deserialize().ok()?;
    let fields = body.fields();
    match header.member()?.as_str() {
        "Announcement" => match fields.get(3)? {
            zbus::Variant::Variant(words) => words.downcast_ref::<String>().ok(),
            words => words.downcast_ref::<String>().ok(),
        }
        .map(|words| format!("announced: {words}")),
        "StateChanged" => {
            let detail: String = fields.first()?.downcast_ref().ok()?;
            let on: i32 = fields.get(1)?.downcast_ref().ok()?;
            if detail != "focused" || on != 1 {
                return None;
            }
            let it = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(connection)
                .destination(header.sender()?.to_owned())
                .path(header.path()?.to_owned())
                .interface("org.a11y.atspi.Accessible")
                .cache_properties(CacheProperties::No)
                .build()
                .await
                .ok()?;
            let role: String = it.call("GetRoleName", &()).await.ok()?;
            let name: String = it.get_property("Name").await.ok()?;
            let more: String = it.get_property("Description").await.unwrap_or_default();
            Some(format!("focus: {role} {name:?} {more:?}"))
        }
        _ => None,
    }
}

impl Drop for Eyes {
    fn drop(&mut self) {
        stop(&mut self.registry);
    }
}
