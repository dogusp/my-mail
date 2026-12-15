//! How the interface looks: the desktop's appearance preferences, resolved with the user's theme
//! choice.
//!
//! The desktop's preferences come from the freedesktop Settings portal
//! (`org.freedesktop.portal.Settings`, namespace `org.freedesktop.appearance`), which every
//! desktop that follows the freedesktop standards offers: `color-scheme`, `contrast` and, where
//! the portal has it, `reduced-motion`. Nothing desktop-specific is read. Without a session bus
//! or a portal the interface is light, with normal contrast and motion on.

use std::collections::HashMap;
use std::sync::Arc;

use futures_util::StreamExt as _;
use tokio::sync::{oneshot, watch};
use zbus::{OwnedVariant, Variant};

use crate::Event;
use crate::ThemePreference;
use crate::event::EventSink;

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
    /// Make movement instant and keep fades short (the desktop asks for reduced motion).
    pub reduce_motion: bool,
}

impl Appearance {
    /// Resolves the user's `theme` choice against the desktop's preferences: an explicit light or
    /// dark choice wins; `System` follows the desktop, and a desktop without a preference is
    /// light. Contrast and motion always follow the desktop.
    #[must_use]
    pub fn resolve(theme: ThemePreference, system: SystemAppearance) -> Self {
        let dark = match theme {
            ThemePreference::Light => false,
            ThemePreference::Dark => true,
            ThemePreference::System => system.color_scheme == ColorScheme::PreferDark,
        };
        Self {
            dark,
            high_contrast: system.contrast == Contrast::High,
            reduce_motion: system.motion == Motion::Reduced,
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
            _ => return false,
        }
        true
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
    theme: ThemePreference,
    current: Arc<watch::Sender<Appearance>>,
    events: EventSink,
    /// Told when the first reading is in; dropped after that. While it exists, nobody has read
    /// the appearance yet, so no event is needed for a change.
    first: Option<oneshot::Sender<()>>,
}

impl Publisher {
    pub(crate) fn new(
        theme: ThemePreference,
        current: Arc<watch::Sender<Appearance>>,
        events: EventSink,
        first: oneshot::Sender<()>,
    ) -> Self {
        Self {
            theme,
            current,
            events,
            first: Some(first),
        }
    }

    /// Publishes what `system` resolves to.
    pub(crate) fn publish(&mut self, system: SystemAppearance) {
        let resolved = Appearance::resolve(self.theme, system);
        let changed = self.current.send_if_modified(|current| {
            let changed = *current != resolved;
            *current = resolved;
            changed
        });
        // The first reading is announced only if `Core::start` stopped waiting for it.
        let announced_by_start = self
            .first
            .take()
            .is_some_and(|first| first.send(()).is_ok());
        if changed && !announced_by_start {
            tracing::debug!(
                dark = resolved.dark,
                high_contrast = resolved.high_contrast,
                reduce_motion = resolved.reduce_motion,
                "appearance changed"
            );
            self.events.emit(Event::Appearance(resolved));
        }
    }
}

/// Reads the desktop's preferences from `source` and follows their changes until the portal goes
/// away or the core stops. Nothing here is an error for the user: without a bus or a portal the
/// defaults stay, and a debug line says why.
pub(crate) async fn watch(source: AppearanceSource, mut publisher: Publisher) {
    let connection = match source {
        AppearanceSource::None => {
            publisher.publish(SystemAppearance::default());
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
            tracing::debug!(%error, "no D-Bus session bus; light, normal contrast, motion on");
            publisher.publish(SystemAppearance::default());
            return;
        }
    };

    let mut system = SystemAppearance::default();
    let followed = follow(&connection, &mut system, &mut publisher).await;
    if let Err(error) = followed {
        tracing::debug!(%error, "no settings portal; light, normal contrast, motion on");
        publisher.publish(system);
    }
}

/// Reads the settings, publishes them and follows `SettingChanged` until the stream ends.
async fn follow(
    connection: &zbus::Connection,
    system: &mut SystemAppearance,
    publisher: &mut Publisher,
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
    publisher.publish(*system);

    while let Some(change) = changes.next().await {
        let Ok(args) = change.args() else {
            continue;
        };
        if system.apply(args.namespace(), args.key(), args.value()) {
            publisher.publish(*system);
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
        assert!(!appearance.apply(NAMESPACE, "accent-color", &Variant::U32(1)));
        assert!(!appearance.apply(NAMESPACE, "Color-Scheme", &Variant::U32(1)));
        assert_eq!(appearance, SystemAppearance::default());
    }

    #[test]
    fn the_theme_choice_wins_over_the_desktop_for_light_and_dark_only() {
        let desktop = system(ColorScheme::PreferDark, Contrast::High, Motion::Reduced);
        assert_eq!(
            Appearance::resolve(ThemePreference::Light, desktop),
            Appearance {
                dark: false,
                high_contrast: true,
                reduce_motion: true
            }
        );
        let light_desktop = system(ColorScheme::PreferLight, Contrast::Normal, Motion::Normal);
        assert!(Appearance::resolve(ThemePreference::Dark, light_desktop).dark);
    }

    #[test]
    fn following_the_desktop_without_a_preference_is_light() {
        for (scheme, dark) in [
            (ColorScheme::NoPreference, false),
            (ColorScheme::PreferLight, false),
            (ColorScheme::PreferDark, true),
        ] {
            let resolved = Appearance::resolve(
                ThemePreference::System,
                system(scheme, Contrast::Normal, Motion::Normal),
            );
            assert_eq!(resolved.dark, dark, "{scheme:?}");
        }
        assert_eq!(
            Appearance::resolve(ThemePreference::System, SystemAppearance::default()),
            Appearance::default()
        );
    }

    fn publisher(
        theme: ThemePreference,
    ) -> (Publisher, oneshot::Receiver<()>, Events, AppearanceReader) {
        let (current, reader) = watch::channel(Appearance::default());
        let (first_tx, first_rx) = oneshot::channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let publisher =
            Publisher::new(theme, Arc::new(current), EventSink::new(event_tx), first_tx);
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
        assert!(reader.current().dark);
        assert_eq!(
            events.try_recv(),
            Some(Event::Appearance(Appearance {
                dark: true,
                ..Appearance::default()
            }))
        );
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
                reduce_motion: false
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
