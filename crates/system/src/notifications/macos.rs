//! macOS's notification centre. **Not tried yet**: it compiles, and never ran.
//!
//! It is there for programs in a bundle only (from a terminal the first call would end the process), and asks the user
//! once whether my-mail may show any. The first notification waits for that answer in the system, not here.
#![allow(unsafe_code)] // A delegate is a class of our own, which Rust can't check against Apple's headers.

use std::collections::BTreeMap;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass as _, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSError, NSObjectProtocol, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
    UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions,
    UNNotificationDefaultActionIdentifier, UNNotificationDismissActionIdentifier,
    UNNotificationInterruptionLevel, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use tokio::sync::mpsc;

use super::{NotShown, Notification, Reaction};

struct Told(mpsc::UnboundedSender<Reaction>);

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and the class has no `Drop` of its own.
    #[unsafe(super(NSObject))]
    #[name = "MyMailNotificationDelegate"]
    #[ivars = Told]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the methods are as Apple declares them.
    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// While my-mail is in front macOS would show nothing. Whether to show one then was decided already.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            notification: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let level = notification.request().content().interruptionLevel();
            let list = UNNotificationPresentationOptions::List;
            done.call((if level == UNNotificationInterruptionLevel::Passive {
                list
            } else {
                list | UNNotificationPresentationOptions::Banner
            },));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let request = response.notification().request();
            if let Ok(key) = request.identifier().to_string().parse() {
                let action = response.actionIdentifier();
                // SAFETY: Apple's constants, there as long as the framework is.
                let (itself, away) = unsafe {
                    (
                        UNNotificationDefaultActionIdentifier,
                        UNNotificationDismissActionIdentifier,
                    )
                };
                let reaction = if *action == *away {
                    Reaction::Dismissed { key }
                } else {
                    Reaction::Pressed {
                        key,
                        button: (*action != *itself).then(|| action.to_string()),
                    }
                };
                // Nobody listens once my-mail ends.
                let _ = self.ivars().0.send(reaction);
            }
            done.call(());
        }
    }
);

// SAFETY: all it has is the sender, which any thread may use, and nothing changes it after `init`. The
// centre itself calls it on threads of its own.
unsafe impl Send for Delegate {}
// SAFETY: as above.
unsafe impl Sync for Delegate {}

impl Delegate {
    fn new(told: mpsc::UnboundedSender<Reaction>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Told(told));
        // SAFETY: NSObject's `init` takes nothing and gives the object back.
        unsafe { msg_send![super(this), init] }
    }
}

pub(super) struct Center {
    /// Held here: the centre does not.
    _delegate: Retained<Delegate>,
    /// The sets of buttons the centre knows, each by the names in it: a button's name and its words.
    categories: BTreeMap<String, Vec<(String, String)>>,
}

fn center() -> Retained<UNUserNotificationCenter> {
    UNUserNotificationCenter::currentNotificationCenter()
}

fn failed(what: &'static str, error: *mut NSError) {
    // SAFETY: null, or an error that lives until the block that got it ends.
    if let Some(error) = unsafe { error.as_ref() } {
        tracing::debug!(code = error.code(), "{what}");
    }
}

fn category(name: &str, buttons: &[(String, String)]) -> Retained<UNNotificationCategory> {
    let actions: Vec<_> = buttons
        .iter()
        .map(|(name, label)| {
            UNNotificationAction::actionWithIdentifier_title_options(
                &NSString::from_str(name),
                &NSString::from_str(label),
                UNNotificationActionOptions::empty(),
            )
        })
        .collect();
    UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
        &NSString::from_str(name),
        &NSArray::from_retained_slice(&actions),
        &NSArray::new(),
        // Otherwise nothing is said when the user puts one away.
        UNNotificationCategoryOptions::CustomDismissAction,
    )
}

impl Center {
    pub(super) fn open(told: mpsc::UnboundedSender<Reaction>) -> Result<Self, NotShown> {
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return Err(NotShown::NotInstalled);
        }
        let center = center();
        let delegate = Delegate::new(told);
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let answered = RcBlock::new(|allowed: Bool, error: *mut NSError| {
            if !allowed.as_bool() {
                tracing::info!("the user wants no notifications of my-mail");
            }
            failed("the user could not be asked about notifications", error);
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Badge,
            &answered,
        );
        center.removeAllDeliveredNotifications();
        Ok(Self {
            _delegate: delegate,
            categories: BTreeMap::new(),
        })
    }

    #[allow(clippy::unnecessary_wraps)] // The same on every system: here it is told later, to the block.
    pub(super) fn show(&mut self, notification: &Notification<'_>) -> Result<(), NotShown> {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(notification.title));
        content.setBody(&NSString::from_str(notification.body));
        content.setCategoryIdentifier(&NSString::from_str(&self.category(notification)));
        if notification.is_quiet {
            // One with the same identifier takes the place of the earlier one.
            content.setInterruptionLevel(UNNotificationInterruptionLevel::Passive);
        }
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&notification.key.to_string()),
            &content,
            None,
        );
        let done =
            RcBlock::new(|error: *mut NSError| failed("a notification was not shown", error));
        center().addNotificationRequest_withCompletionHandler(&request, Some(&done));
        Ok(())
    }

    /// The set of the notification's buttons, which macOS has to know beforehand.
    fn category(&mut self, notification: &Notification<'_>) -> String {
        let names: Vec<_> = notification
            .buttons
            .iter()
            .map(|button| button.name)
            .collect();
        let name = format!("my-mail:{}", names.join("+"));
        if !self.categories.contains_key(&name) {
            let buttons = notification.buttons.iter();
            let buttons = buttons.map(|button| (button.name.to_owned(), button.label.to_owned()));
            self.categories.insert(name.clone(), buttons.collect());
            // The centre takes all of them at once, in place of those it had.
            let all: Vec<_> = self
                .categories
                .iter()
                .map(|(name, buttons)| category(name, buttons))
                .collect();
            center().setNotificationCategories(&NSSet::from_retained_slice(&all));
        }
        name
    }

    #[allow(clippy::unused_self)] // The same on every system.
    pub(super) fn withdraw(&mut self, key: u64) {
        let key = NSArray::from_retained_slice(&[NSString::from_str(&key.to_string())]);
        center().removePendingNotificationRequestsWithIdentifiers(&key);
        center().removeDeliveredNotificationsWithIdentifiers(&key);
    }
}
