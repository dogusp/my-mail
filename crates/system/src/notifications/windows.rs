//! Windows' toasts. The installer writes my-mail's name and icon to the registry under its id; without that Windows shows
//! none. A click reaches the program that showed the toast as long as it runs; my-mail takes all of them away at its end.

use std::collections::HashMap;

use tokio::sync::mpsc;
use windows::Data::Xml::Dom::{XmlDocument, XmlElement};
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    NotificationSetting, ToastActivatedEventArgs, ToastDismissalReason, ToastDismissedEventArgs,
    ToastNotification, ToastNotificationManager, ToastNotifier,
};
use windows::core::{HSTRING, IInspectable, Interface as _, Result, h};

use super::{NotShown, Notification, Reaction};

/// The application's id: the installer registers its name and icon under it.
const APP_ID: &str = "io.github.dogusp.my-mail";

/// All of ours are in one group, so that a tag is a key alone.
const GROUP: &str = "my-mail";

pub(super) struct Center {
    notifier: ToastNotifier,
    told: mpsc::UnboundedSender<Reaction>,
    /// What is shown: Windows hears of clicks only while its object is there.
    shown: HashMap<u64, ToastNotification>,
}

impl Center {
    pub(super) fn open(
        told: mpsc::UnboundedSender<Reaction>,
    ) -> std::result::Result<Self, NotShown> {
        let id = HSTRING::from(APP_ID);
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&id)
            .map_err(|error| failed(&error))?;
        // Fails for a program that is not registered, which is what has to be known before.
        let setting = notifier.Setting().map_err(|error| {
            failed(&error);
            NotShown::NotInstalled
        })?;
        if setting != NotificationSetting::Enabled {
            return Err(NotShown::NotAllowed);
        }
        if let Err(error) = ToastNotificationManager::History().and_then(|all| all.ClearWithId(&id))
        {
            failed(&error);
        }
        Ok(Self {
            notifier,
            told,
            shown: HashMap::new(),
        })
    }

    pub(super) fn show(
        &mut self,
        notification: &Notification<'_>,
    ) -> std::result::Result<(), NotShown> {
        let toast = self.toast(notification).map_err(|error| failed(&error))?;
        self.notifier.Show(&toast).map_err(|error| failed(&error))?;
        self.shown.insert(notification.key, toast);
        Ok(())
    }

    fn toast(&self, notification: &Notification<'_>) -> Result<ToastNotification> {
        let key = notification.key;
        let toast = ToastNotification::CreateToastNotification(&document(notification)?)?;
        toast.SetTag(&HSTRING::from(key.to_string()))?;
        toast.SetGroup(&HSTRING::from(GROUP))?;
        toast.SetExpiresOnReboot(true)?;
        // One with the same tag takes the place of the earlier one.
        toast.SetSuppressPopup(notification.is_quiet)?;
        let told = self.told.clone();
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
            move |_, about| {
                let name = about.ok()?.cast::<ToastActivatedEventArgs>()?.Arguments()?;
                let button = (!name.is_empty()).then(|| name.to_string_lossy());
                // Nobody listens once my-mail ends.
                let _ = told.send(Reaction::Pressed { key, button });
                Ok(())
            },
        ))?;
        let told = self.told.clone();
        toast.Dismissed(&TypedEventHandler::<
            ToastNotification,
            ToastDismissedEventArgs,
        >::new(move |_, about| {
            // Otherwise it only left the screen, and is in the notification centre now, or we took it away.
            if about.ok()?.Reason()? == ToastDismissalReason::UserCanceled {
                let _ = told.send(Reaction::Dismissed { key });
            }
            Ok(())
        }))?;
        Ok(toast)
    }

    pub(super) fn withdraw(&mut self, key: u64) {
        let Some(toast) = self.shown.remove(&key) else {
            return;
        };
        // From the screen, and from the notification centre. It is in one of them, or the user put it away.
        let hidden = self.notifier.Hide(&toast);
        let removed = ToastNotificationManager::History().and_then(|all| {
            let tag = HSTRING::from(key.to_string());
            all.RemoveGroupedTagWithId(&tag, &HSTRING::from(GROUP), &HSTRING::from(APP_ID))
        });
        if hidden.is_err() && removed.is_err() {
            tracing::debug!("a notification could not be withdrawn");
        }
    }
}

/// What a toast says, as XML. Built as a document, so that no text in it is ever read as markup.
fn document(notification: &Notification<'_>) -> Result<XmlDocument> {
    let document = XmlDocument::new()?;
    let element = |name: &HSTRING, attributes: &[(&HSTRING, &str)]| -> Result<XmlElement> {
        let element = document.CreateElement(name)?;
        for (name, value) in attributes {
            element.SetAttribute(name, &HSTRING::from(*value))?;
        }
        Ok(element)
    };
    let toast = element(h!("toast"), &[(h!("launch"), "")])?;
    let visual = element(h!("visual"), &[])?;
    let binding = element(h!("binding"), &[(h!("template"), "ToastGeneric")])?;
    let lines = [notification.title, notification.body];
    // An empty line would leave a gap.
    for line in lines.into_iter().filter(|line| !line.is_empty()) {
        let text = element(h!("text"), &[])?;
        text.AppendChild(&document.CreateTextNode(&HSTRING::from(plain(line)))?)?;
        binding.AppendChild(&text)?;
    }
    visual.AppendChild(&binding)?;
    toast.AppendChild(&visual)?;
    if !notification.buttons.is_empty() {
        let actions = element(h!("actions"), &[])?;
        for button in notification.buttons {
            let action = element(
                h!("action"),
                &[
                    (h!("content"), button.label),
                    (h!("arguments"), button.name),
                ],
            )?;
            actions.AppendChild(&action)?;
        }
        toast.AppendChild(&actions)?;
    }
    document.AppendChild(&toast)?;
    Ok(document)
}

/// `text` without the characters XML has no way to write, for which Windows would refuse the whole toast.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .filter(|c| !matches!(c, '\u{fffe}' | '\u{ffff}'))
        .collect()
}

/// The number alone goes to the log: a text of Windows could hold what was to be shown.
fn failed(error: &windows::core::Error) -> NotShown {
    tracing::debug!(code = error.code().0, "a call for notifications failed");
    NotShown::Failed
}

#[cfg(test)]
mod tests {
    use super::super::Button;
    use super::*;

    #[test]
    fn what_a_message_says_is_never_markup() {
        let notification = Notification {
            key: 1,
            title: "<b>Ann</b> & \"Bob\"",
            body: "</text><action/>\u{0}\u{1b}\u{ffff}\nline",
            buttons: &[Button {
                name: "archive",
                label: "Archive",
            }],
            is_quiet: false,
        };
        let made = document(&notification).and_then(|made| {
            let text = made.GetElementsByTagName(h!("text"))?;
            let said = [text.Item(0)?.InnerText()?, text.Item(1)?.InnerText()?];
            let actions = made.GetElementsByTagName(h!("action"))?.Length()?;
            Ok((said, actions))
        });
        let (said, actions) = made.unwrap();
        assert_eq!(said[0], notification.title);
        assert_eq!(said[1], "</text><action/>\nline");
        assert_eq!(actions, 1);
    }

    #[test]
    fn a_title_alone_leaves_no_gap() {
        let notification = Notification {
            key: 1,
            title: "5 more reminders",
            body: "",
            buttons: &[],
            is_quiet: false,
        };
        let lines = document(&notification)
            .and_then(|made| made.GetElementsByTagName(h!("text"))?.Length());
        assert_eq!(lines.unwrap(), 1);
    }

    #[test]
    fn what_no_toast_can_hold_is_left_out() {
        assert_eq!(
            plain("a\u{0}\u{7}b\n\tc\u{fffe}d e\u{301}"),
            "ab\n\tcd e\u{301}"
        );
    }
}
