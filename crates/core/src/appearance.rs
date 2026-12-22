//! How the interface looks: the desktop's appearance preferences, resolved with the user's theme
//! choice.
//!
//! The desktop's preferences come from the freedesktop Settings portal
//! (`org.freedesktop.portal.Settings`, namespace `org.freedesktop.appearance`), which every
//! desktop that follows the freedesktop standards offers: `color-scheme`, `contrast` and, where
//! the portal has them, `reduced-motion` and `accent-color`. Nothing desktop-specific is read.
//! Without a session bus or a portal the interface is light and blue, with normal contrast and
//! motion on, unless the settings say otherwise.

use std::collections::HashMap;
use std::sync::Arc;

use futures_util::StreamExt as _;
use tokio::sync::{mpsc, oneshot, watch};
use zbus::{OwnedVariant, Variant};

use crate::accent::{AccentColour, AccentTokens, Rgb};
use crate::event::EventSink;
use crate::settings::{AccentPreference, MotionPreference};
use crate::{Event, ThemePreference};

/// The portal's namespace for appearance settings.
pub(crate) const NAMESPACE: &str = "org.freedesktop.appearance";

/// How the interface should look, resolved from the user's theme choice and the desktop's
/// preferences. These are the only appearance facts the interface receives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Appearance {
    /// Use the dark theme.
    pub dark: bool,
    /// Use stronger borders and secondary text (the desktop asks for higher contrast).
    pub high_contrast: bool,
    /// Make movement instant and keep fades short.
    pub reduce_motion: bool,
    /// The colours of what is in the accent.
    pub accent: AccentTokens,
}

/// The user's choices about how it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Look {
    /// Light or dark.
    pub theme: ThemePreference,
    /// The accent colour.
    pub accent: AccentPreference,
    /// How much moves.
    pub motion: MotionPreference,
}

impl Look {
    /// The choices of `settings`, but with `theme` when this run has one of its own.
    pub(crate) fn of(theme: Option<ThemePreference>, settings: &crate::Settings) -> Self {
        Self {
            theme: theme.unwrap_or(settings.theme),
            accent: settings.accent,
            motion: settings.motion,
        }
    }
}

impl Appearance {
    /// Resolves the user's choices against the desktop's preferences: a choice of ours wins;
    /// `System` follows the desktop, and a desktop without a preference is light, blue and moves.
    /// Contrast always follows the desktop.
    #[must_use]
    pub fn resolve(look: Look, system: SystemAppearance) -> Self {
        let dark = match look.theme {
            ThemePreference::Light => false,
            ThemePreference::Dark => true,
            ThemePreference::System => system.color_scheme == ColorScheme::PreferDark,
        };
        Self {
            dark,
            high_contrast: system.contrast == Contrast::High,
            reduce_motion: match look.motion {
                MotionPreference::System => system.motion == Motion::Reduced,
                MotionPreference::Reduced => true,
                MotionPreference::Full => false,
            },
            accent: AccentTokens::of(
                match look.accent {
                    AccentPreference::System => {
                        system.accent.unwrap_or(AccentColour::default().base())
                    }
                    AccentPreference::Colour(colour) => colour.base(),
                },
                dark,
            ),
        }
    }
}

/// The desktop's light/dark preference (the portal's `color-scheme`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorScheme {
    /// No preference (0), and every value the portal does not define.
    #[default]
    NoPreference,
    /// Prefer dark (1).
    PreferDark,
    /// Prefer light (2).
    PreferLight,
}

/// The desktop's contrast preference (the portal's `contrast`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Contrast {
    /// No preference (0), and every value the portal does not define.
    #[default]
    Normal,
    /// Higher contrast (1).
    High,
}

/// The desktop's motion preference (the portal's `reduced-motion`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Motion {
    /// No preference (0), and every value the portal does not define.
    #[default]
    Normal,
    /// Reduced motion (1).
    Reduced,
}

/// The desktop's appearance preferences as the portal reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SystemAppearance {
    /// Light or dark.
    pub color_scheme: ColorScheme,
    /// Normal or higher contrast.
    pub contrast: Contrast,
    /// Normal or reduced motion.
    pub motion: Motion,
    /// The accent colour, where the desktop has one (the portal's `accent-color`).
    pub accent: Option<Rgb>,
}

impl SystemAppearance {
    /// Applies one portal setting. Settings of other namespaces and keys are ignored; a value of
    /// the wrong type or out of range counts as "no preference", as the portal's specification
    /// says for values it does not define. Returns whether the setting was one of ours.
    pub fn apply(&mut self, namespace: &str, key: &str, value: &Variant<'_>) -> bool {
        if namespace != NAMESPACE {
            return false;
        }
        let number = value.downcast_ref::<u32>().ok();
        match key {
            "color-scheme" => {
                self.color_scheme = match number {
                    Some(1) => ColorScheme::PreferDark,
                    Some(2) => ColorScheme::PreferLight,
                    _ => ColorScheme::NoPreference,
                };
            }
            "contrast" => {
                self.contrast = match number {
                    Some(1) => Contrast::High,
                    _ => Contrast::Normal,
                };
            }
            "reduced-motion" => {
                self.motion = match number {
                    Some(1) => Motion::Reduced,
                    _ => Motion::Normal,
                };
            }
            "accent-color" => {
                self.accent = <(f64, f64, f64)>::try_from(unwrapped(value))
                    .ok()
                    .and_then(|(red, green, blue)| Rgb::from_portal(red, green, blue));
            }
            _ => return false,
        }
        true
    }
}

/// The value inside `value`, which some portals wrap once more.
fn unwrapped<'v>(value: &'v Variant<'v>) -> &'v Variant<'v> {
    match value {
        Variant::Variant(inner) => inner,
        value => value,
    }
}

/// Where the core reads the desktop's appearance preferences.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AppearanceSource {
    /// Nowhere: the defaults (light, normal contrast, motion on), adjusted by the theme choice.
    #[default]
    None,
    /// The Settings portal on the user's session bus (`DBUS_SESSION_BUS_ADDRESS`).
    SessionBus,
    /// The Settings portal on the bus at this D-Bus address (tests use a private bus).
    Address(String),
}

/// Reads the current [`Appearance`] from any thread, without waiting.
#[derive(Debug, Clone)]
pub struct AppearanceReader {
    current: watch::Receiver<Appearance>,
}

impl AppearanceReader {
    pub(crate) fn new(current: watch::Receiver<Appearance>) -> Self {
        Self { current }
    }

    /// The appearance now.
    #[must_use]
    pub fn current(&self) -> Appearance {
        *self.current.borrow()
    }
}

#[zbus::proxy(
    interface = "org.freedesktop.portal.Settings",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait Settings {
    /// Every setting of the given namespaces.
    fn read_all(
        &self,
        namespaces: &[&str],
    ) -> zbus::Result<HashMap<String, HashMap<String, OwnedVariant>>>;

    /// A setting changed.
    #[zbus(signal)]
    fn setting_changed(&self, namespace: &str, key: &str, value: Variant<'_>) -> zbus::Result<()>;
}

/// Publishes resolved appearances: to the [`AppearanceReader`]s, and as [`Event::Appearance`]
/// once the interface may already have read an earlier value.
pub(crate) struct Publisher {
    /// The theme of this run (`--theme`), which wins over the settings.
    theme: Option<ThemePreference>,
    settings: watch::Receiver<crate::Settings>,
    system: SystemAppearance,
    current: Arc<watch::Sender<Appearance>>,
    events: EventSink,
    /// Told when the first reading is in; dropped after that. While it exists, nobody has read
    /// the appearance yet, so no event is needed for a change.
    first: Option<oneshot::Sender<()>>,
}

impl Publisher {
    pub(crate) fn new(
        theme: Option<ThemePreference>,
        settings: watch::Receiver<crate::Settings>,
        current: Arc<watch::Sender<Appearance>>,
        events: EventSink,
        first: oneshot::Sender<()>,
    ) -> Self {
        Self {
            theme,
            settings,
            system: SystemAppearance::default(),
            current,
            events,
            first: Some(first),
        }
    }

    /// Publishes what `system` resolves to.
    pub(crate) fn publish(&mut self, system: SystemAppearance) {
        self.system = system;
        // The first reading is announced only if `Core::start` stopped waiting for it.
        let resolved = self.resolved();
        let changed = self.replace(resolved);
        let announced_by_start = self
            .first
            .take()
            .is_some_and(|first| first.send(()).is_ok());
        if changed && !announced_by_start {
            self.announce(resolved);
        }
    }

    /// Publishes what the settings resolve to now.
    fn publish_settings(&mut self) {
        let resolved = self.resolved();
        if self.replace(resolved) {
            self.announce(resolved);
        }
    }

    fn resolved(&mut self) -> Appearance {
        let look = Look::of(self.theme, &self.settings.borrow_and_update());
        Appearance::resolve(look, self.system)
    }

    fn replace(&self, resolved: Appearance) -> bool {
        self.current.send_if_modified(|current| {
            let changed = *current != resolved;
            *current = resolved;
            changed
        })
    }

    fn announce(&self, resolved: Appearance) {
        tracing::debug!(
            dark = resolved.dark,
            high_contrast = resolved.high_contrast,
            reduce_motion = resolved.reduce_motion,
            accent = %resolved.accent.accent,
            "appearance changed"
        );
        self.events.emit(Event::Appearance(resolved));
    }
}

/// Reads the desktop's preferences from `source`, follows their changes until the portal goes
/// away, and follows the settings until the core stops. Nothing here is an error for the user:
/// without a bus or a portal the defaults stay, and a debug line says why.
pub(crate) async fn watch(source: AppearanceSource, mut publisher: Publisher) {
    let (told, mut desktop) = mpsc::unbounded_channel();
    let mut settings = publisher.settings.clone();
    let reading = read(source, told);
    tokio::pin!(reading);
    let (mut desktop_ended, mut settings_ended) = (false, false);
    while !(desktop_ended && settings_ended) {
        tokio::select! {
            () = &mut reading, if !desktop_ended => {
                desktop_ended = true;
                while let Ok(system) = desktop.try_recv() {
                    publisher.publish(system);
                }
            }
            Some(system) = desktop.recv(), if !desktop_ended => publisher.publish(system),
            changed = settings.changed(), if !settings_ended => match changed {
                Ok(()) => publisher.publish_settings(),
                Err(_) => settings_ended = true,
            },
        }
    }
}

/// Tells the desktop's preferences to `told`, at least once, until the portal goes away.
async fn read(source: AppearanceSource, told: mpsc::UnboundedSender<SystemAppearance>) {
    let mut system = SystemAppearance::default();
    // The receiver is gone only when the core stops.
    let connection = match source {
        AppearanceSource::None => {
            let _ = told.send(system);
            return;
        }
        AppearanceSource::SessionBus => zbus::Connection::session().await,
        AppearanceSource::Address(address) => {
            zbus::connection::Builder::address(address.as_str())
                .build()
                .await
        }
    };
    let connection = match connection {
        Ok(connection) => connection,
        Err(error) => {
            tracing::debug!(%error, "no D-Bus session bus; the desktop has no preferences");
            let _ = told.send(system);
            return;
        }
    };
    if let Err(error) = follow(&connection, &mut system, &told).await {
        tracing::debug!(%error, "no settings portal; the desktop has no preferences");
        let _ = told.send(system);
    }
}

/// Reads the settings, tells them and follows `SettingChanged` until the stream ends.
async fn follow(
    connection: &zbus::Connection,
    system: &mut SystemAppearance,
    told: &mpsc::UnboundedSender<SystemAppearance>,
) -> zbus::Result<()> {
    let portal = SettingsProxy::new(connection).await?;
    // Subscribe first, so that no change between the reading and the subscription is lost.
    let mut changes = portal.receive_setting_changed().await?;
    let all = portal.read_all(&[NAMESPACE]).await?;
    if let Some(settings) = all.get(NAMESPACE) {
        for (key, value) in settings {
            system.apply(NAMESPACE, key, value);
        }
    }
    tracing::debug!(?system, "settings portal read");
    let _ = told.send(*system);

    while let Some(change) = changes.next().await {
        let Ok(args) = change.args() else {
            continue;
        };
        if system.apply(args.namespace(), args.key(), args.value()) {
            let _ = told.send(*system);
        }
    }
    tracing::debug!("the settings portal went away; the last appearance stays");
    Ok(())
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc;

    use super::*;
    use crate::Events;

    fn system(color_scheme: ColorScheme, contrast: Contrast, motion: Motion) -> SystemAppearance {
        SystemAppearance {
            color_scheme,
            contrast,
            motion,
            accent: None,
        }
    }

    fn theme(theme: ThemePreference) -> Look {
        Look {
            theme,
            ..Look::default()
        }
    }

    #[test]
    fn color_scheme_values_follow_the_portal_specification() {
        for (value, expected) in [
            (0, ColorScheme::NoPreference),
            (1, ColorScheme::PreferDark),
            (2, ColorScheme::PreferLight),
            (3, ColorScheme::NoPreference),
            (u32::MAX, ColorScheme::NoPreference),
        ] {
            let mut appearance = system(ColorScheme::PreferDark, Contrast::Normal, Motion::Normal);
            assert!(appearance.apply(NAMESPACE, "color-scheme", &Variant::U32(value)));
            assert_eq!(appearance.color_scheme, expected, "color-scheme {value}");
        }
    }

    #[test]
    fn contrast_and_reduced_motion_values() {
        let mut appearance = SystemAppearance::default();
        assert!(appearance.apply(NAMESPACE, "contrast", &Variant::U32(1)));
        assert!(appearance.apply(NAMESPACE, "reduced-motion", &Variant::U32(1)));
        assert_eq!(appearance.contrast, Contrast::High);
        assert_eq!(appearance.motion, Motion::Reduced);
        assert!(appearance.apply(NAMESPACE, "contrast", &Variant::U32(0)));
        assert!(appearance.apply(NAMESPACE, "reduced-motion", &Variant::U32(7)));
        assert_eq!(appearance, SystemAppearance::default());
    }

    #[test]
    fn a_value_of_the_wrong_type_means_no_preference() {
        let mut appearance = system(ColorScheme::PreferDark, Contrast::High, Motion::Reduced);
        assert!(appearance.apply(NAMESPACE, "color-scheme", &Variant::from("dark")));
        assert!(appearance.apply(NAMESPACE, "contrast", &Variant::Bool(true)));
        assert!(appearance.apply(NAMESPACE, "reduced-motion", &Variant::I32(1)));
        assert_eq!(appearance, SystemAppearance::default());
    }

    #[test]
    fn a_value_wrapped_in_a_variant_is_unwrapped() {
        // The portal's older `Read` method wraps every value once more.
        let mut appearance = SystemAppearance::default();
        let wrapped = Variant::new(Variant::U32(1));
        assert!(appearance.apply(NAMESPACE, "color-scheme", &wrapped));
        assert_eq!(appearance.color_scheme, ColorScheme::PreferDark);
    }

    #[test]
    fn other_namespaces_and_keys_are_ignored() {
        let mut appearance = SystemAppearance::default();
        assert!(!appearance.apply("org.kde.kdeglobals", "color-scheme", &Variant::U32(1)));
        assert!(!appearance.apply(NAMESPACE, "Color-Scheme", &Variant::U32(1)));
        assert_eq!(appearance, SystemAppearance::default());
    }

    #[test]
    fn the_theme_choice_wins_over_the_desktop_for_light_and_dark_only() {
        let desktop = system(ColorScheme::PreferDark, Contrast::High, Motion::Reduced);
        assert_eq!(
            Appearance::resolve(theme(ThemePreference::Light), desktop),
            Appearance {
                dark: false,
                high_contrast: true,
                reduce_motion: true,
                ..Appearance::default()
            }
        );
        let light_desktop = system(ColorScheme::PreferLight, Contrast::Normal, Motion::Normal);
        assert!(Appearance::resolve(theme(ThemePreference::Dark), light_desktop).dark);
    }

    #[test]
    fn following_the_desktop_without_a_preference_is_light() {
        for (scheme, dark) in [
            (ColorScheme::NoPreference, false),
            (ColorScheme::PreferLight, false),
            (ColorScheme::PreferDark, true),
        ] {
            let resolved = Appearance::resolve(
                Look::default(),
                system(scheme, Contrast::Normal, Motion::Normal),
            );
            assert_eq!(resolved.dark, dark, "{scheme:?}");
        }
        assert_eq!(
            Appearance::resolve(Look::default(), SystemAppearance::default()),
            Appearance::default()
        );
    }

    fn accent(red: f64, green: f64, blue: f64) -> Variant<'static> {
        Variant::from((red, green, blue))
    }

    #[test]
    fn the_desktops_accent_is_taken_when_it_has_one() {
        let mut appearance = SystemAppearance::default();
        assert!(appearance.apply(NAMESPACE, "accent-color", &accent(0.0, 0.5, 1.0)));
        assert_eq!(appearance.accent, Some(Rgb(0, 128, 255)));
        let wrapped = Variant::new(accent(1.0, 0.0, 0.0));
        assert!(appearance.apply(NAMESPACE, "accent-color", &wrapped));
        assert_eq!(appearance.accent, Some(Rgb(255, 0, 0)));
        for none in [
            accent(-1.0, -1.0, -1.0),
            Variant::U32(1),
            Variant::from("red"),
        ] {
            appearance.accent = Some(Rgb(1, 2, 3));
            assert!(appearance.apply(NAMESPACE, "accent-color", &none));
            assert_eq!(appearance.accent, None);
        }
    }

    #[test]
    fn our_choices_of_accent_and_motion_win_over_the_desktops() {
        let desktop = SystemAppearance {
            motion: Motion::Reduced,
            accent: Some(Rgb(1, 2, 3)),
            ..SystemAppearance::default()
        };
        let resolved = Appearance::resolve(Look::default(), desktop);
        assert_eq!(resolved.accent, AccentTokens::of(Rgb(1, 2, 3), false));
        assert!(resolved.reduce_motion);
        let look = Look {
            theme: ThemePreference::Dark,
            accent: AccentPreference::Colour(AccentColour::Olive),
            motion: MotionPreference::Full,
        };
        let resolved = Appearance::resolve(look, desktop);
        let olive = AccentTokens::of(AccentColour::Olive.base(), true);
        assert_eq!(resolved.accent, olive);
        assert!(!resolved.reduce_motion);
        let look = Look {
            motion: MotionPreference::Reduced,
            ..Look::default()
        };
        assert!(Appearance::resolve(look, SystemAppearance::default()).reduce_motion);
    }

    /// A setting changes the look at once, with and without a desktop that tells its own; the
    /// theme of this run stays.
    #[tokio::test]
    async fn the_settings_are_followed() {
        let settings = watch::Sender::new(crate::Settings::default());
        let (current, reader) = watch::channel(Appearance::default());
        let (first, started) = oneshot::channel();
        let (sink, events) = mpsc::unbounded_channel();
        let mut events = Events::new(events);
        let publisher = Publisher::new(
            None,
            settings.subscribe(),
            Arc::new(current),
            EventSink::new(sink),
            first,
        );
        let watching = tokio::spawn(watch(AppearanceSource::None, publisher));
        // The first reading is told to the start, not as an event: what changes after it is one.
        started.await.unwrap();
        settings.send_modify(|settings| settings.theme = ThemePreference::Dark);
        let Some(Event::Appearance(now)) = events.recv().await else {
            panic!("no appearance");
        };
        assert!(now.dark);
        assert_eq!(reader.borrow().accent, now.accent);
        // Another setting is no news.
        settings.send_modify(|settings| settings.previews = false);
        settings.send_modify(|settings| {
            settings.accent = AccentPreference::Colour(AccentColour::Red);
        });
        let Some(Event::Appearance(now)) = events.recv().await else {
            panic!("no appearance");
        };
        assert_eq!(now.accent, AccentTokens::of(AccentColour::Red.base(), true));
        drop(settings);
        watching.await.unwrap();
        assert_eq!(events.recv().await, None);
    }

    fn publisher(
        theme: ThemePreference,
    ) -> (Publisher, oneshot::Receiver<()>, Events, AppearanceReader) {
        let settings = watch::Sender::new(crate::Settings::default()).subscribe();
        let (current, reader) = watch::channel(Appearance::default());
        let (first_tx, first_rx) = oneshot::channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let publisher = Publisher::new(
            Some(theme),
            settings,
            Arc::new(current),
            EventSink::new(event_tx),
            first_tx,
        );
        (
            publisher,
            first_rx,
            Events::new(event_rx),
            AppearanceReader::new(reader),
        )
    }

    #[test]
    fn the_first_reading_is_read_not_announced_while_start_waits_for_it() {
        let (mut publisher, mut first, mut events, reader) = publisher(ThemePreference::System);
        let dark = system(ColorScheme::PreferDark, Contrast::Normal, Motion::Normal);
        publisher.publish(dark);
        assert_eq!(first.try_recv(), Ok(()), "start is told the reading is in");
        assert!(reader.current().dark);
        assert_eq!(events.try_recv(), None, "no event: start reads it");

        // Every later change is an event, and only a change.
        publisher.publish(dark);
        assert_eq!(events.try_recv(), None);
        publisher.publish(SystemAppearance::default());
        assert_eq!(
            events.try_recv(),
            Some(Event::Appearance(Appearance::default()))
        );
        assert!(!reader.current().dark);
    }

    #[test]
    fn a_first_reading_after_start_gave_up_waiting_is_announced() {
        let (mut publisher, first, mut events, reader) = publisher(ThemePreference::System);
        drop(first);
        let dark = system(ColorScheme::PreferDark, Contrast::Normal, Motion::Normal);
        publisher.publish(dark);
        let now = reader.current();
        assert!(now.dark);
        assert_ne!(now.accent, Appearance::default().accent, "the dark one");
        assert_eq!(events.try_recv(), Some(Event::Appearance(now)));
    }

    #[test]
    fn a_change_the_theme_choice_hides_is_not_announced() {
        let (mut publisher, _first, mut events, reader) = publisher(ThemePreference::Light);
        publisher.publish(SystemAppearance::default());
        publisher.publish(system(
            ColorScheme::PreferDark,
            Contrast::Normal,
            Motion::Normal,
        ));
        assert_eq!(
            events.try_recv(),
            None,
            "still light: nothing changed for the interface"
        );
        publisher.publish(system(
            ColorScheme::PreferDark,
            Contrast::High,
            Motion::Normal,
        ));
        assert_eq!(
            events.try_recv(),
            Some(Event::Appearance(Appearance {
                dark: false,
                high_contrast: true,
                ..Appearance::default()
            }))
        );
        assert!(reader.current().high_contrast);
    }

    #[test]
    fn without_a_source_the_defaults_are_published_at_once() {
        let (publisher, mut first, mut events, reader) = publisher(ThemePreference::Dark);
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(watch(AppearanceSource::None, publisher));
        assert_eq!(first.try_recv(), Ok(()));
        assert!(
            reader.current().dark,
            "the theme choice applies to the defaults"
        );
        assert_eq!(events.try_recv(), None);
    }

    #[test]
    fn an_unusable_bus_address_falls_back_to_the_defaults() {
        for address in [
            "not a d-bus address",
            "unix:path=/nonexistent/my-mail-test-bus",
        ] {
            let (publisher, mut first, _events, reader) = publisher(ThemePreference::System);
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(watch(
                    AppearanceSource::Address(address.to_owned()),
                    publisher,
                ));
            assert_eq!(first.try_recv(), Ok(()), "{address}");
            assert_eq!(reader.current(), Appearance::default(), "{address}");
        }
    }
}
