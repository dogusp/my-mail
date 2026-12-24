//! Linux: the freedesktop Settings portal.

use std::collections::HashMap;

use futures_util::StreamExt as _;
use tokio::sync::mpsc;
use zbus::{OwnedVariant, Variant};

use super::{AppearanceSource, ColorScheme, Contrast, Motion, SystemAppearance};
use crate::accent::Rgb;

/// The portal's namespace for appearance settings.
const NAMESPACE: &str = "org.freedesktop.appearance";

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

/// Tells the desktop's preferences to `told`, at least once, until the portal goes away.
pub(super) async fn read(source: AppearanceSource, told: &mpsc::UnboundedSender<SystemAppearance>) {
    let mut system = SystemAppearance::default();
    // The receiver is gone only when the core stops.
    let connection = match source {
        AppearanceSource::None | AppearanceSource::Application(_) => {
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
    if let Err(error) = follow(&connection, &mut system, told).await {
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
    use super::*;

    fn system(color_scheme: ColorScheme, contrast: Contrast, motion: Motion) -> SystemAppearance {
        SystemAppearance {
            color_scheme,
            contrast,
            motion,
            accent: None,
            contrast_theme: None,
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
}
