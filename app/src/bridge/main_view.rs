//! `MainView`: the QML singleton for how the main window is laid out (ARCHITECTURE §9.3). The values
//! are the user's settings, which the core keeps between runs; a change shows at once.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use my_mail_core::{Density, Event, SettingChange, Settings};

use super::hub;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(i32, folder_pane_width, READ, NOTIFY)]
        #[qproperty(i32, list_pane_width, READ, NOTIFY)]
        #[qproperty(bool, folder_pane_shown, READ, NOTIFY)]
        #[qproperty(bool, reading_pane_shown, READ, NOTIFY)]
        #[qproperty(bool, message_opened, READ, NOTIFY)]
        #[qproperty(bool, previews, READ, NOTIFY)]
        type MainView = super::MainViewRust;

        /// The folder pane's width as the user dragged it.
        #[qinvokable]
        fn set_folder_pane_width(self: Pin<&mut MainView>, width: i32);

        /// The message list's width, the same way.
        #[qinvokable]
        fn set_list_pane_width(self: Pin<&mut MainView>, width: i32);

        /// Shows or hides the folder pane in a window wide enough for it.
        #[qinvokable]
        fn set_folder_pane_shown(self: Pin<&mut MainView>, shown: bool);

        /// Shows or hides the reading pane, in a window wide enough for it.
        #[qinvokable]
        fn set_reading_pane_shown(self: Pin<&mut MainView>, shown: bool);

        /// The window has room for one pane only, or for more again; the keyboard is on the message, or is
        /// not.
        #[qinvokable]
        fn set_one_pane(self: Pin<&mut MainView>, one_pane: bool, on_message: bool);

        /// Back from the message that stands in the list's place.
        #[qinvokable]
        fn back_to_list(self: Pin<&mut MainView>);

        /// Shows or hides the first words of each message.
        #[qinvokable]
        fn set_previews(self: Pin<&mut MainView>, shown: bool);

        /// Compact or comfortable; it is read back from `Session.compactDensity`.
        #[qinvokable]
        fn set_compact(self: Pin<&mut MainView>, compact: bool);
    }

    impl cxx_qt::Threading for MainView {}
    impl cxx_qt::Initialize for MainView {}
}

/// The Rust side of `MainView`.
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub struct MainViewRust {
    folder_pane_width: i32,
    list_pane_width: i32,
    folder_pane_shown: bool,
    reading_pane_shown: bool,
    message_opened: bool,
    previews: bool,
}

impl Default for MainViewRust {
    fn default() -> Self {
        Self::of(&hub::settings(), hub::room().opened())
    }
}

impl MainViewRust {
    fn of(settings: &Settings, message_opened: bool) -> Self {
        Self {
            folder_pane_width: shown_width(settings.folder_pane_width),
            list_pane_width: shown_width(settings.list_pane_width),
            folder_pane_shown: settings.folder_pane_shown,
            reading_pane_shown: settings.reading_pane_shown,
            message_opened,
            previews: settings.previews,
        }
    }
}

/// A width as QML reads it: 0 is the design's own.
fn shown_width(width: Option<u32>) -> i32 {
    width.map_or(0, |width| i32::try_from(width).unwrap_or(i32::MAX))
}

/// A width QML set.
fn kept_width(width: i32) -> Option<u32> {
    u32::try_from(width).ok().filter(|width| *width > 0)
}

impl cxx_qt::Initialize for qobject::MainView {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_main_view(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("MainView created without an application context: nothing is kept");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let Event::Settings(settings) = event else {
                return Delivery::Delivered;
            };
            let settings = *settings;
            match thread.queue(move |_| hub::settings_told(settings)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::MainView {
    /// Shows the settings as they are now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let next = MainViewRust::of(&hub::settings(), hub::room().opened());
        if self.folder_pane_width != next.folder_pane_width {
            self.as_mut().rust_mut().folder_pane_width = next.folder_pane_width;
            self.as_mut().folder_pane_width_changed();
        }
        if self.list_pane_width != next.list_pane_width {
            self.as_mut().rust_mut().list_pane_width = next.list_pane_width;
            self.as_mut().list_pane_width_changed();
        }
        if self.folder_pane_shown != next.folder_pane_shown {
            self.as_mut().rust_mut().folder_pane_shown = next.folder_pane_shown;
            self.as_mut().folder_pane_shown_changed();
        }
        if self.reading_pane_shown != next.reading_pane_shown {
            self.as_mut().rust_mut().reading_pane_shown = next.reading_pane_shown;
            self.as_mut().reading_pane_shown_changed();
        }
        if self.message_opened != next.message_opened {
            self.as_mut().rust_mut().message_opened = next.message_opened;
            self.as_mut().message_opened_changed();
        }
        if self.previews != next.previews {
            self.as_mut().rust_mut().previews = next.previews;
            self.previews_changed();
        }
    }

    fn change(self: Pin<&mut Self>, change: SettingChange) {
        hub::change_setting(change);
        self.refresh();
    }

    fn set_folder_pane_width(self: Pin<&mut Self>, width: i32) {
        self.change(SettingChange::FolderPaneWidth(kept_width(width)));
    }

    fn set_list_pane_width(self: Pin<&mut Self>, width: i32) {
        self.change(SettingChange::ListPaneWidth(kept_width(width)));
    }

    fn set_folder_pane_shown(self: Pin<&mut Self>, shown: bool) {
        self.change(SettingChange::FolderPaneShown(shown));
    }

    fn set_reading_pane_shown(self: Pin<&mut Self>, shown: bool) {
        self.change(SettingChange::ReadingPaneShown(shown));
    }

    fn set_one_pane(self: Pin<&mut Self>, one_pane: bool, on_message: bool) {
        hub::set_one_pane(one_pane, on_message);
        self.refresh();
    }

    fn back_to_list(self: Pin<&mut Self>) {
        hub::back_to_list();
        self.refresh();
    }

    fn set_previews(self: Pin<&mut Self>, shown: bool) {
        self.change(SettingChange::Previews(shown));
    }

    fn set_compact(self: Pin<&mut Self>, compact: bool) {
        let density = if compact {
            Density::Compact
        } else {
            Density::Comfortable
        };
        self.change(SettingChange::Density(density));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_width_is_the_designs() {
        assert_eq!(shown_width(None), 0);
        assert_eq!(shown_width(Some(260)), 260);
        assert_eq!(shown_width(Some(u32::MAX)), i32::MAX);
        assert_eq!(kept_width(260), Some(260));
        assert_eq!(kept_width(0), None);
        assert_eq!(kept_width(-5), None);
    }
}
