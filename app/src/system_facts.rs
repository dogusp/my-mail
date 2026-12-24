//! How the system looks and whether there is a network: from the portals, which the core asks itself, or from
//! Qt on the systems that have none.

use std::sync::OnceLock;

use my_mail_core::{
    AccountsConfig, AppearanceSource, ColorScheme, Contrast, ContrastTheme, Motion, Reach, Rgb,
    SystemAppearance, SystemNetwork, SystemTeller, system_facts,
};

use crate::bridge::system_facts::ffi::{SystemReach, SystemScheme, follow_system};

/// Whether Qt is asked. Linux and its relatives have the portals, inside Flatpak too, and the platform theme
/// my-mail takes there knows nothing of the desktop.
const FROM_QT: bool = cfg!(any(windows, target_os = "macos"));

/// Who hears what Qt says.
static TELLER: OnceLock<SystemTeller> = OnceLock::new();

/// Where the core learns of the look and, in `accounts`, of the network. The teller is for [`follow`].
pub(crate) fn sources(
    accounts: AccountsConfig,
) -> (AccountsConfig, AppearanceSource, Option<SystemTeller>) {
    if FROM_QT {
        let (teller, facts) = system_facts();
        let look = AppearanceSource::Application(facts.clone());
        (accounts.with_facts(facts), look, Some(teller))
    } else {
        (accounts, AppearanceSource::SessionBus, None)
    }
}

/// Tells `teller` the look now, and from then on everything Qt says. Once, when the application object exists.
pub(crate) fn follow(teller: SystemTeller) {
    if TELLER.set(teller).is_ok() {
        follow_system();
    }
}

pub(crate) fn tell_system_look(
    scheme: SystemScheme,
    high_contrast: bool,
    reduced_motion: bool,
    accent: u32,
) {
    if let Some(teller) = TELLER.get() {
        let mut look = look(scheme, high_contrast, reduced_motion, accent);
        look.contrast_theme = high_contrast.then(contrast_theme).flatten();
        teller.look(look);
    }
}

fn look(
    scheme: SystemScheme,
    high_contrast: bool,
    reduced_motion: bool,
    accent: u32,
) -> SystemAppearance {
    let [_, red, green, blue] = accent.to_be_bytes();
    SystemAppearance {
        color_scheme: match scheme {
            SystemScheme::Dark => ColorScheme::PreferDark,
            SystemScheme::Light => ColorScheme::PreferLight,
            _ => ColorScheme::NoPreference,
        },
        contrast: if high_contrast {
            Contrast::High
        } else {
            Contrast::Normal
        },
        motion: if reduced_motion {
            Motion::Reduced
        } else {
            Motion::Normal
        },
        accent: Some(Rgb(red, green, blue)),
        contrast_theme: None,
    }
}

/// The colours of the contrast theme that is on. Only Windows has such.
#[cfg(windows)]
#[allow(clippy::unnecessary_wraps)] // the other systems have none
fn contrast_theme() -> Option<ContrastTheme> {
    use my_mail_system::contrast::{Colour, colour};
    let one = |which| {
        let [red, green, blue] = colour(which);
        Rgb(red, green, blue)
    };
    Some(ContrastTheme {
        window: one(Colour::Window),
        window_text: one(Colour::WindowText),
        highlight: one(Colour::Highlight),
        highlight_text: one(Colour::HighlightText),
        hotlight: one(Colour::Hotlight),
        gray_text: one(Colour::GrayText),
    })
}

/// The same.
#[cfg(not(windows))]
fn contrast_theme() -> Option<ContrastTheme> {
    None
}

pub(crate) fn tell_system_network(reach: SystemReach, captive: bool, metered: bool) {
    if let Some(teller) = TELLER.get() {
        teller.network(network(reach, captive, metered));
    }
}

fn network(reach: SystemReach, captive: bool, metered: bool) -> SystemNetwork {
    SystemNetwork {
        reach: match reach {
            SystemReach::Nowhere => Reach::Nowhere,
            SystemReach::Nearby => Reach::Nearby,
            SystemReach::Internet => Reach::Internet,
            _ => Reach::Unknown,
        },
        captive,
        metered,
    }
}

pub(crate) fn no_system_network() {
    tracing::warn!("Qt cannot say whether there is a network; my-mail finds out by trying");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_qt_says_of_the_look_arrives_whole() {
        assert_eq!(
            look(SystemScheme::Dark, true, false, 0xff12_34ab),
            SystemAppearance {
                color_scheme: ColorScheme::PreferDark,
                contrast: Contrast::High,
                motion: Motion::Normal,
                accent: Some(Rgb(0x12, 0x34, 0xab)),
                contrast_theme: None,
            }
        );
        let plain = look(SystemScheme::Unknown, false, true, 0xff00_0000);
        assert_eq!(plain.color_scheme, ColorScheme::NoPreference);
        assert_eq!(
            (plain.contrast, plain.motion),
            (Contrast::Normal, Motion::Reduced)
        );
        let light = look(SystemScheme::Light, false, false, 0);
        assert_eq!(light.color_scheme, ColorScheme::PreferLight);
    }

    #[test]
    fn what_qt_says_of_the_network_arrives_whole() {
        for (said, expected) in [
            (SystemReach::Unknown, Reach::Unknown),
            (SystemReach::Nowhere, Reach::Nowhere),
            (SystemReach::Nearby, Reach::Nearby),
            (SystemReach::Internet, Reach::Internet),
        ] {
            let heard = network(said, true, false);
            assert_eq!(
                (heard.reach, heard.captive, heard.metered),
                (expected, true, false)
            );
        }
        assert!(network(SystemReach::Internet, false, true).metered);
    }
}
