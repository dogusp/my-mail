//! The cards of adding an account (DESIGN §3.32 to §3.35): what stands on each, worked out from what the core says. Plain
//! Rust, tested without Qt. A card is made of the same few parts everywhere, so that the view only draws them.

use my_mail_core::{
    AccountSummary, AddingState, CheckFailure, CheckStep, CheckSteps, ClientProblem, Encryption,
    FieldProblems, GoogleProblem, HelpStep, Leaving, LeftOut, LocalProblem, Losses, PasswordCard,
    Provider, ServerFields, ServerName, ServerProblem, ServerTrouble, Timestamp,
};

use super::accounts_view::name_of;
use super::sign_in_view::kind_word;

/// The pages at Google that the steps name.
const GOOGLE_PERSONAL: &str = "https://console.cloud.google.com/auth/overview/personal";
const GOOGLE_API: &str = "https://console.cloud.google.com/apis/library/gmail.googleapis.com";
const GOOGLE_TWO_STEPS: &str = "https://myaccount.google.com/signinoptions/two-step-verification";

/// What a button does. The view gives the name back ([`super::adding_view::AddingView::press`]).
pub(crate) mod action {
    pub(crate) const CANCEL: &str = "cancel";
    pub(crate) const TRY_AGAIN: &str = "try-again";
    /// From the beginning, where the core has nothing left to go on with.
    pub(crate) const RESTART: &str = "restart";
    pub(crate) const SIGN_IN: &str = "sign-in";
    /// The same where the core first has to go back to the field.
    pub(crate) const SIGN_IN_AGAIN: &str = "sign-in-again";
    pub(crate) const HOW: &str = "how";
    pub(crate) const ENTER_SERVERS: &str = "enter-servers";
    pub(crate) const USE_SERVERS: &str = "use-servers";
    pub(crate) const ASK_THUNDERBIRD: &str = "ask-thunderbird";
    pub(crate) const USE_NAME: &str = "use-name";
    pub(crate) const TRUST: &str = "trust";
    pub(crate) const APP_PASSWORD: &str = "app-password";
    pub(crate) const OWN_CLIENT: &str = "own-client";
    pub(crate) const CHOOSE_FILE: &str = "choose-file";
    pub(crate) const PASTE: &str = "paste";
    pub(crate) const USE_PASTED: &str = "use-pasted";
    pub(crate) const GOOGLE: &str = "google";
    pub(crate) const GOOGLE_PAGE: &str = "google-page";
    pub(crate) const ASK_GOOGLE_AGAIN: &str = "ask-google-again";
    pub(crate) const COPY: &str = "copy";
    pub(crate) const CONTINUE: &str = "continue";
    pub(crate) const CHANGE_ANYWAY: &str = "change-anyway";
    pub(crate) const SET_UP_ANYWAY: &str = "set-up-anyway";
    pub(crate) const GO_TO_ACCOUNT: &str = "go-to-account";
    pub(crate) const ANOTHER: &str = "another";
    pub(crate) const ADD_AGAIN: &str = "add-again";
    /// Opens the page of the card.
    pub(crate) const OPEN_PAGE: &str = "open-page";
}

/// A button: what it does and its words.
pub(crate) type Button = (&'static str, String);

fn button(action: &'static str, text: &str) -> Button {
    (action, text.to_owned())
}

/// One numbered step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) text: String,
    /// The part of it that is typed or pressed there, which stands out.
    pub(crate) strong: &'static [&'static str],
    pub(crate) more: String,
    /// The page its "Open" button shows; empty for none.
    pub(crate) page: &'static str,
}

/// What has to be typed or pressed on a provider's page, in the words of the steps.
const STANDS_OUT: &[&str] = &["my-mail", "Desktop app", "Continue", "Download JSON"];

impl Step {
    /// The words one by one, and whether each stands out: they are drawn beside each other, never as markup.
    pub(crate) fn words(&self) -> Vec<(&str, bool)> {
        let mut places = Vec::new();
        for strong in self.strong {
            places.extend(
                self.text
                    .match_indices(strong)
                    .map(|(at, _)| at..at + strong.len()),
            );
        }
        let mut at = 0;
        let mut words = Vec::new();
        for word in self.text.split(' ') {
            let is_strong = places
                .iter()
                .any(|place| at < place.end && place.start < at + word.len());
            words.push((word, is_strong && !word.is_empty()));
            at += word.len() + 1;
        }
        words
    }
}

/// A word of a paragraph in which some stand out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Word {
    pub(crate) text: String,
    pub(crate) strong: bool,
    /// What follows it without a space.
    pub(crate) after: &'static str,
}

impl Word {
    pub(super) fn plain(text: &str) -> Vec<Self> {
        let words = text.split(' ').map(|word| Self {
            text: word.to_owned(),
            ..Self::default()
        });
        words.collect()
    }

    pub(super) fn strong(text: &str, after: &'static str) -> Self {
        Self {
            text: text.to_owned(),
            strong: true,
            after,
        }
    }
}

/// One line of a list: of the check, of the servers in a box, or of what an account does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) label: String,
    /// The part of a server's name before its domain.
    pub(crate) before: String,
    /// The part that stands out.
    pub(crate) strong: String,
    /// "waiting", "running", "done", "encrypted" or "network".
    pub(crate) state: &'static str,
    /// The words of that.
    pub(crate) word: String,
}

/// A choice card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Choice {
    pub(crate) title: &'static str,
    pub(crate) text: String,
}

/// The account in a box.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Boxed {
    pub(crate) name: String,
    pub(crate) line: String,
    pub(crate) initials: String,
}

/// The fields of one server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Fields {
    pub(crate) host: String,
    pub(crate) port: String,
    /// It begins with STARTTLS; otherwise it is encrypted from the start.
    pub(crate) start_tls: bool,
    pub(crate) user: String,
    pub(crate) host_problem: String,
    pub(crate) port_problem: String,
    pub(crate) user_problem: String,
    pub(crate) password_problem: String,
}

/// "Your mail servers".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Form {
    pub(crate) incoming: Fields,
    pub(crate) outgoing: Fields,
    /// "Same user name and password".
    pub(crate) same: bool,
    /// What stands in an empty password field: the account has one.
    pub(crate) password_hint: &'static str,
}

/// Everything on a card. What a card doesn't have is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Card {
    pub(crate) state: &'static str,
    /// The sign in the circle beside the title; empty for none.
    pub(crate) sign: &'static str,
    pub(crate) title: String,
    pub(crate) text: String,
    /// `text` word by word, where some of them stand out; else empty.
    pub(crate) words: Vec<Word>,
    pub(crate) note: String,
    /// Beside the spinner.
    pub(crate) busy: String,
    /// In a box with "Copy".
    pub(crate) copy_text: String,
    pub(crate) details: String,
    pub(crate) account: Option<Boxed>,
    pub(crate) steps: Vec<Step>,
    pub(crate) lines: Vec<Line>,
    pub(crate) choices: Vec<Choice>,
    /// The password's field; no label, no field.
    pub(crate) field_label: String,
    pub(crate) field_hint: String,
    pub(crate) field_problem: String,
    pub(crate) form: Form,
    /// The first field that is wrong, which takes the focus: "address", "password", "client-id", "client-secret", or one of the
    /// form's, like "incoming.host".
    pub(crate) wrong_field: &'static str,
    /// The first is the primary one, unless `no_primary`.
    pub(crate) buttons: Vec<Button>,
    /// Those that are text alone.
    pub(crate) links: Vec<Button>,
    pub(crate) no_primary: bool,
    /// The page of [`action::OPEN_PAGE`].
    pub(crate) page: String,
}

impl Card {
    pub(super) fn new(state: &'static str, title: impl Into<String>) -> Self {
        Self {
            state,
            title: title.into(),
            ..Self::default()
        }
    }

    pub(super) fn sign(mut self, sign: &'static str) -> Self {
        self.sign = sign;
        self
    }

    pub(super) fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    pub(super) fn words(mut self, words: Vec<Word>) -> Self {
        let whole = words
            .iter()
            .map(|word| format!("{}{}", word.text, word.after));
        self.text = whole.collect::<Vec<_>>().join(" ");
        self.words = words;
        self
    }

    pub(super) fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    pub(super) fn details(mut self, details: &str) -> Self {
        details.clone_into(&mut self.details);
        self
    }

    pub(super) fn buttons<const N: usize>(mut self, buttons: [(&'static str, &str); N]) -> Self {
        self.buttons = buttons.map(|(action, text)| button(action, text)).into();
        self
    }

    pub(super) fn links<const N: usize>(mut self, links: [(&'static str, &str); N]) -> Self {
        self.links = links.map(|(action, text)| button(action, text)).into();
        self
    }

    fn of_account(mut self, account: &AccountSummary) -> Self {
        self.account = Some(Boxed {
            name: name_of(account).to_owned(),
            line: format!("{} · {}", account.address, kind_word(account.kind)),
            initials: account.initials.clone(),
        });
        self
    }
}

/// The name of a server in one piece.
pub(crate) fn whole(server: &ServerName) -> String {
    format!("{}{}", server.before, server.domain)
}

/// The end of an address.
pub(crate) fn domain_of(address: &str) -> &str {
    address
        .rsplit_once('@')
        .map_or(address, |(_, domain)| domain)
}

/// What the cards need to know that is not in the core's state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one flag per thing that changes a card
pub(crate) struct Around {
    /// The address that is added, as typed.
    pub(crate) address: String,
    /// Whose servers were checked last.
    pub(crate) place: String,
    /// The password was refused before the card came back.
    pub(crate) refused: bool,
    /// The same for outgoing mail.
    pub(crate) outgoing_refused: bool,
    /// The servers in the last form were typed.
    pub(crate) from_form: bool,
    /// The account is in my-mail already.
    pub(crate) is_here: bool,
}

impl Around {
    pub(crate) fn forget_refusal(&mut self) {
        self.refused = false;
        self.outgoing_refused = false;
    }
}

/// The card for a state of the core. `None` for those that end the adding, begin it or change only a part of the card;
/// `super::adding_view` does these.
pub(crate) fn card(
    state: &AddingState,
    around: &Around,
    clock: &dyn Fn(Timestamp) -> String,
) -> Option<Card> {
    Some(match state {
        AddingState::Looking { domain } => Card {
            busy: format!("Looking for the mail settings of {domain}…"),
            ..Card::new("looking", "Add an account")
                .note(format!(
                    "my-mail asks only {domain} itself, and never sends your address or a password for this."
                ))
                .links([(action::ENTER_SERVERS, "Enter the servers myself")])
                .buttons([(action::CANCEL, "Cancel")])
                .plain()
        },
        AddingState::Microsoft { domain } => Card {
            busy: "Opening your browser…".to_owned(),
            ..Card::new("microsoft", "Add an account").text(format!(
                "{domain} is a Microsoft address. Its sign-in opens in your browser."
            ))
        },
        AddingState::HowGmail => how_gmail(),
        AddingState::OwnClient { problem, account, .. } => own_client(*problem, account.is_some()),
        AddingState::ClientReady { client_id, account } => client_ready(client_id, account.as_ref()),
        AddingState::AtGoogle { url, browser_failed } => at_google(url, *browser_failed),
        AddingState::LookingAtGmail => looking_at_gmail(around.is_here),
        AddingState::Google(problem) => google_problem(problem, around.is_here),
        AddingState::Password(card) => password(card, around.refused || around.outgoing_refused),
        AddingState::NotFound {
            domain,
            asked_thunderbird,
        } => not_found(domain, *asked_thunderbird),
        AddingState::InsideNetwork {
            domain,
            incoming,
            outgoing,
        } => inside_network(domain, incoming.as_ref(), outgoing.as_ref()),
        AddingState::ByHand {
            incoming,
            outgoing,
            changes,
            outgoing_is_own,
            is_inside_network,
        } => by_hand(
            incoming,
            outgoing,
            changes.as_ref(),
            !outgoing_is_own,
            *is_inside_network,
            around,
        ),
        AddingState::Checking { place, steps } => checking(place, *steps),
        AddingState::Failed(failure) => failed(failure, around, clock),
        AddingState::Offline {
            retries_when_online,
        } => Card::new("offline", "You're offline")
            .sign("offline")
            .text(if *retries_when_online {
                "Connect to the internet to add an account. my-mail tries again by itself when the connection is back."
            } else {
                "Connect to the internet, then try again."
            })
            .buttons([(action::TRY_AGAIN, "Try again")]),
        AddingState::NetworkSignIn => Card::new("network-sign-in", "This network wants you to sign in first")
            .sign("info")
            .text("This network asks for a sign-in of its own first. Open a web page, then try again.")
            .buttons([(action::TRY_AGAIN, "Try again"), (action::CANCEL, "Cancel")]),
        AddingState::Saving => Card {
            busy: "Saving your sign-in…".to_owned(),
            ..Card::new("saving", "Add an account")
        },
        AddingState::KeyringLocked => keyring_locked(),
        AddingState::NoKeyring => no_keyring(),
        AddingState::AlreadyAdded { existing } => {
            Card::new("already-here", "This account is already in my-mail")
                .sign("info")
                .of_account(existing)
                .buttons([
                    (action::GO_TO_ACCOUNT, "Go to it"),
                    (action::ANOTHER, "Add another account"),
                ])
        }
        AddingState::WouldLose { account, losses } => would_lose(account, losses),
        AddingState::OthersLeave(leaving) => others_leave(leaving),
        AddingState::NoCertificates { details } => no_certificates(details),
        AddingState::Local { problem, details } => local(*problem, details),
        AddingState::Idle
        | AddingState::BadAddress(_)
        | AddingState::BadServers { .. }
        | AddingState::Added { .. }
        | AddingState::Renewed { .. }
        | AddingState::ServersChanged { .. }
        | AddingState::AccountGone => return None,
    })
}

impl Card {
    /// None of its buttons is the primary one.
    fn plain(mut self) -> Self {
        self.no_primary = true;
        self
    }
}

fn keyring_locked() -> Card {
    Card::new("keyring-locked", "Unlock your keyring to finish")
            .sign("lock")
            .text(
                "my-mail keeps your sign-in only in your system's keyring, and it is locked. Unlock it in the window your \
                 system shows, then continue.",
            )
            .note("Nothing is lost while you wait.")
            .buttons([(action::CONTINUE, "Continue"), (action::CANCEL, "Cancel")])
}

fn no_keyring() -> Card {
    Card::new("no-keyring", "my-mail needs a keyring")
            .sign("lock")
            .text(
                "my-mail keeps sign-ins only in a keyring that follows the freedesktop Secret Service standard, never in a \
                 file. None is running on this computer.",
            )
            .note(
                "GNOME Keyring, KWallet and KeePassXC (with Secret Service on) all work. Start or install one, then try \
                 again.",
            )
            .buttons([(action::RESTART, "Try again")])
}

fn no_certificates(details: &str) -> Card {
    Card::new("failed", "my-mail can't check any server")
            .sign("negative")
            .text(
                "This computer's list of trusted certificates couldn't be read, so no server can prove who it is. Nothing \
                 was sent.",
            )
            .details(details)
            .buttons([(action::RESTART, "Try again")])
}

fn how_gmail() -> Card {
    let row = |label: &str, password: bool| Line {
        label: label.to_owned(),
        state: if password { "both" } else { "own-client" },
        word: if password {
            "App password: yes. Own client: yes."
        } else {
            "App password: no. Own client: yes."
        }
        .to_owned(),
        ..Line::default()
    };
    Card {
        choices: vec![
            Choice {
                title: "With an app password",
                text: "The simple way: one page at Google, one password to copy.".to_owned(),
            },
            Choice {
                title: "With your own Google client",
                text: "A few more steps, done once. Needed for the calendar and contacts.".to_owned(),
            },
        ],
        lines: vec![
            row("Mail, labels and search", true),
            row("Calendar and contacts", false),
            row("Automatic replies", false),
        ],
        ..Card::new("how-gmail", "How do you want to connect Gmail?")
            .note(
                "Google lets an app sign in with one click only after it has checked it. That check takes weeks and is \
                 renewed every year.\nmy-mail hasn't been checked yet. Both ways here are Google's own and safe; they only \
                 take a few more steps.",
            )
            .buttons([(action::CONTINUE, "Continue"), (action::CANCEL, "Cancel")])
    }
}

fn looking_at_gmail(is_here: bool) -> Card {
    let title = if is_here { "" } else { "Add an account" };
    Card {
        busy: "Asking Gmail for your mailbox…".to_owned(),
        ..Card::new("busy", title)
            .buttons([(action::CANCEL, "Cancel")])
            .plain()
    }
}

fn own_client(problem: Option<ClientProblem>, renews: bool) -> Card {
    if let Some(problem) = problem {
        if matches!(problem, ClientProblem::Id | ClientProblem::Secret) {
            let mut card = paste();
            let words = match problem {
                ClientProblem::Id => {
                    "This isn't a client ID. One ends in “.apps.googleusercontent.com”."
                }
                _ => "This can't be a client secret: it has no spaces. Copy it once more.",
            };
            words.clone_into(&mut card.field_problem);
            card.wrong_field = if problem == ClientProblem::Id {
                "client-id"
            } else {
                "client-secret"
            };
            return card;
        }
        let (title, text) = match problem {
            ClientProblem::ServiceAccount => (
                "That file is a service account's key",
                "It is made for programs that run without a person, and it can't open your mailbox. my-mail needs the file \
                 Google gives for “Desktop app”.",
            ),
            ClientProblem::NotAClient => (
                "That file isn't a desktop client",
                "my-mail needs the file Google gives for “Desktop app”. This is another file.",
            ),
            ClientProblem::Unreadable => (
                "That file couldn't be read",
                "Download it from Google once more, or paste the id and the secret instead.",
            ),
            _ => (
                "That file isn't a desktop client",
                "my-mail needs the file Google gives for “Desktop app”. This one is for a web application. Go back to \
                 Google's page and choose Desktop app.",
            ),
        };
        let is_a_key = problem == ClientProblem::ServiceAccount;
        return Card {
            page: GOOGLE_PERSONAL.to_owned(),
            ..Card::new("wrong-file", title)
                .sign(if is_a_key { "info" } else { "warning" })
                .text(text)
                .note(if is_a_key {
                    "my-mail kept nothing from it. Whoever has this file can use that service account: if you don't need \
                     it, delete the key at Google."
                } else {
                    ""
                })
                .links([(action::PASTE, "Paste the id and the secret instead")])
                .buttons([
                    (action::CHOOSE_FILE, "Choose another file…"),
                    (action::OPEN_PAGE, "Open Google's page"),
                ])
        };
    }
    let step = |text: &str, more: &str, page| Step {
        text: text.to_owned(),
        strong: STANDS_OUT,
        more: more.to_owned(),
        page,
    };
    let mut card = Card {
        steps: vec![
            step(
                "Open Google's page for personal use",
                "Sign in with the same address: only it can use the client.",
                GOOGLE_PERSONAL,
            ),
            step("Choose Desktop app, accept the terms, press Continue", "", ""),
            step("Press Download JSON", "Google shows it only this once.", ""),
            step(
                "Turn on the Gmail API",
                "On its page, press Enable. The same for Calendar and People, if you want them.",
                GOOGLE_API,
            ),
            step("Give my-mail the file", "", ""),
        ],
        ..Card::new("own-client", "Make your own Google client")
            .text(
                "Google wants every app registered. You register my-mail for yourself: free, for this one account, with no \
                 waiting.",
            )
            .links([(action::PASTE, "Paste the id and the secret instead")])
            .buttons([(action::CHOOSE_FILE, "Choose the file…"), (action::CANCEL, "Cancel")])
    };
    if !renews {
        card.links
            .push(button(action::APP_PASSWORD, "Use an app password instead"));
    }
    card
}

/// The five steps again, after "Back".
pub(crate) fn own_client_steps(renews: bool) -> Card {
    own_client(None, renews)
}

/// The sign-in at Microsoft is on its way; its own cards take over.
pub(crate) fn microsoft() -> Card {
    Card {
        busy: "Opening your browser…".to_owned(),
        ..Card::new("microsoft", "Add an account")
    }
}

/// While the core opens the card of an account that is here.
pub(crate) fn opening() -> Card {
    Card {
        busy: "Opening…".to_owned(),
        ..Card::new("opening", "")
            .buttons([(action::CANCEL, "Cancel")])
            .plain()
    }
}

/// "Paste the id and the secret instead".
pub(crate) fn paste() -> Card {
    Card::new("paste-client", "Paste your Google client")
        .text("Both stand in the window Google shows after Continue, each with a copy button.")
        .buttons([(action::USE_PASTED, "Continue"), (action::CANCEL, "Cancel")])
}

fn client_ready(client_id: &str, account: Option<&AccountSummary>) -> Card {
    if let Some(account) = account {
        return Card::new("google-again", "Google needs you to sign in again")
            .text(
                "The permission for my-mail was taken back, or it ran out. Your own client is still there: signing in once \
                 is enough.",
            )
            .of_account(account)
            .buttons([(action::GOOGLE, "Sign in with Google"), (action::CANCEL, "Cancel")]);
    }
    let line = |label: &str| Line {
        label: label.to_owned(),
        ..Line::default()
    };
    Card {
        copy_text: client_id.to_owned(),
        lines: vec![
            line("read, sort and send your mail, so that you can do it here"),
            line("change your automatic reply"),
            line("read and change your calendar and contacts"),
        ],
        ..Card::new("client-ready", "Your Google client is ready")
            .sign("ok")
            .text("In your browser, Google now asks whether my-mail may:")
            .note(
                "Leave every box ticked; what is unticked won't work here. Everything stays between Google and this \
                 computer: there is no server of ours, and nobody else reads it.",
            )
            .links([(action::OWN_CLIENT, "Change")])
            .buttons([(action::GOOGLE, "Sign in with Google"), (action::CANCEL, "Cancel")])
    }
}

fn at_google(url: &str, browser_failed: bool) -> Card {
    let busy = "Waiting for Google…".to_owned();
    if browser_failed {
        return Card {
            busy,
            copy_text: url.to_owned(),
            ..Card::new("browser-failed", "Couldn't open your browser")
                .sign("warning")
                .text("Open this link in any browser on this computer and sign in there:")
                .buttons([
                    (action::GOOGLE_PAGE, "Try the browser again"),
                    (action::CANCEL, "Cancel"),
                ])
        };
    }
    Card {
        busy,
        copy_text: url.to_owned(),
        ..Card::new("browser", "Finish signing in in your browser")
            .text(
                "Google's sign-in page is open in your browser. When it says you can close it, come back here; my-mail waits \
                 as long as you need.",
            )
            .links([
                (action::GOOGLE_PAGE, "Didn't see a page? Open it again"),
                (action::COPY, "Copy the link to use another browser"),
            ])
            .buttons([(action::CANCEL, "Cancel")])
            .plain()
    }
}

/// The message for the IT team of an organisation at Google.
fn google_message(client_id: &str) -> String {
    format!(
        "Hello, I would like to use my-mail, a free and open-source mail client, with my work account. Please mark this \
         client as trusted under Security, API controls, App access control:\n{client_id}\nThank you."
    )
}

fn google_problem(problem: &GoogleProblem, is_here: bool) -> Card {
    let kept = if is_here {
        "Nothing was changed."
    } else {
        "The account wasn't added. Your Google client is still here."
    };
    match problem {
        GoogleProblem::Declined => {
            let mut card = Card::new("declined", "The sign-in was declined")
                .sign("info")
                .text(
                    "Google says that somebody pressed Cancel or No on its page. If that was a mistake, sign in once more.",
                )
                .note(kept)
                .buttons([(action::GOOGLE, "Sign in with Google"), (action::CANCEL, "Cancel")]);
            if !is_here {
                card.links = vec![button(action::APP_PASSWORD, "Use an app password instead")];
            }
            card
        }
        GoogleProblem::MailNotAllowed => Card::new("mail-not-allowed", "Google didn't allow your mail")
            .sign("warning")
            .text(
                "The box for mail was left unticked, and without it my-mail can't show this account. Sign in once more and \
                 leave that box ticked.",
            )
            .note(kept)
            .buttons([(action::GOOGLE, "Ask Google again"), (action::CANCEL, "Cancel")]),
        GoogleProblem::GmailOff { page } => Card {
            page: page.clone(),
            ..Card::new("gmail-off", "The Gmail API is still off")
                .sign("warning")
                .text(
                    "You are signed in, but Google doesn't let your client read mail yet. Open the page, press Enable, wait \
                     a minute and try again.",
                )
                .note("Nothing is lost: the client and the sign-in are kept.")
                .buttons([(action::OPEN_PAGE, "Open the page"), (action::TRY_AGAIN, "Try again")])
        },
        GoogleProblem::ClientRefused { details } => {
            Card::new("client-refused", "That client belongs to another Google account")
                .sign("warning")
                .text(
                    "Your client was made by a different Google account, and Google lets only that one in. Sign in with it, \
                     or make a client for this one.",
                )
                .details(details)
                .buttons([(action::OWN_CLIENT, "Make a client"), (action::GOOGLE, "Sign in again")])
        }
        GoogleProblem::NeedsAdmin { client_id } => Card {
            copy_text: google_message(client_id),
            ..Card::new("needs-admin", "Your organisation needs to allow my-mail first")
                .sign("warning")
                .text(
                    "Only an administrator can do this. Nothing is wrong with your account. Send this to your IT team:",
                )
                .buttons([(action::COPY, "Copy message"), (action::GOOGLE, "Try again")])
        },
        GoogleProblem::WrongAccount { expected } => {
            Card::new("wrong-account", "That was a different account")
                .sign("warning")
                .text(
                    "This sign-in is for this account. On Google's page, choose it, or “Use another account” and enter its \
                     address.",
                )
                .of_account(expected)
                .note("Nothing was changed.")
                .buttons([(action::GOOGLE, "Try again"), (action::CANCEL, "Cancel")])
        }
        GoogleProblem::NotYet => not_yet(
            "A mail is still on its way, or a change hasn't reached Gmail yet. my-mail changes nothing until that is done.",
        ),
        GoogleProblem::NotYetAt(server) => not_yet(format!(
            "A change to your calendar or contacts hasn't reached {} yet. my-mail changes nothing until that is done.",
            whole(server)
        )),
        GoogleProblem::Other { details } => Card::new("failed", "Couldn't sign in")
            .sign("negative")
            .text("Google's sign-in service didn't answer as expected. Trying again usually helps.")
            .details(details)
            .buttons([(action::TRY_AGAIN, "Try again"), (action::CANCEL, "Cancel")]),
    }
}

/// The account keeps its app password for now, and `text` says what it waits for.
fn not_yet(text: impl Into<String>) -> Card {
    Card::new("not-yet", "Not just yet")
        .sign("info")
        .text(text)
        .note("Nothing was changed. Your app password is still used.")
        .buttons([(action::TRY_AGAIN, "Try again"), (action::CANCEL, "Cancel")])
}

/// "Google didn't allow everything", after the account was added.
pub(crate) fn left_out(left: LeftOut) -> Card {
    let mut words = Vec::new();
    let what = match (left.calendar, left.contacts) {
        (true, true) => "The calendar and contacts were left unticked, so they stay empty here.",
        (true, false) => "The calendar was left unticked, so it stays empty here.",
        (false, true) => "Contacts were left unticked, so they stay empty here.",
        (false, false) => "",
    };
    if !what.is_empty() {
        words.push(what);
    }
    if left.automatic_replies {
        words.push("Automatic replies were left unticked, so they can't be changed here.");
    }
    Card::new("left-out", "Google didn't allow everything")
        .sign("info")
        .text(format!("Your mail works. {}", words.join(" ")))
        .buttons([
            (action::GO_TO_ACCOUNT, "Go to my mail"),
            (action::ASK_GOOGLE_AGAIN, "Ask Google again"),
        ])
}

/// The account was removed while its card was open.
pub(crate) fn account_gone(name: &str, can_add: bool) -> Card {
    let who = if name.is_empty() {
        "This account"
    } else {
        name
    };
    let card = Card::new("account-gone", "This account was removed")
        .sign("info")
        .text(format!(
            "{who} was removed from my-mail while you were signing in, so the sign-in wasn't kept."
        ));
    if can_add {
        card.buttons([(action::ADD_AGAIN, "Add it again")])
    } else {
        card.buttons([(action::CANCEL, "Close")]).plain()
    }
}

/// The first card, for the title and for screen readers.
pub(crate) fn address() -> Card {
    Card::new("address", "Add an account")
}

/// After it was added: the main window opens.
pub(crate) fn added(account: &AccountSummary) -> Card {
    let name = account.display_name.trim();
    let who = if name.is_empty() {
        account.address.clone()
    } else {
        format!("{name} <{}>", account.address)
    };
    Card {
        busy: "Getting your folders…".to_owned(),
        ..Card::new("added", "Getting your mail…")
            .sign("ok")
            .text(format!(
                "Signed in as {who}. The main window opens in a moment and fills as mail arrives."
            ))
    }
}

fn steps_of(steps: &[HelpStep]) -> Vec<Step> {
    steps
        .iter()
        .map(|step| Step {
            text: step.text.to_owned(),
            strong: STANDS_OUT,
            more: step.more.unwrap_or_default().to_owned(),
            page: step.open.unwrap_or_default(),
        })
        .collect()
}

const NOT_ACCEPTED: &str = "Not accepted for this user name";

/// Every name the password goes to is in the sentence, and stands out: a forged one may be only that of outgoing mail.
fn confirm_words(domain: &str, incoming: &str, outgoing: &str) -> Vec<Word> {
    let mut words = Word::plain(&format!("{domain} says that its mail is at"));
    if incoming.eq_ignore_ascii_case(outgoing) {
        words.push(Word::strong(incoming, "."));
        words.extend(Word::plain(
            "Go on only if you know that name: your password goes there.",
        ));
    } else {
        words.push(Word::strong(incoming, ""));
        words.extend(Word::plain("and"));
        words.push(Word::strong(outgoing, "."));
        words.extend(Word::plain(
            "Go on only if you know both names: your password goes to both.",
        ));
    }
    words
}

fn password(card: &PasswordCard, refused: bool) -> Card {
    let domain = domain_of(&card.address);
    let mut shown = if let Some(account) = &card.renews {
        let mut shown = Card::new(
            "new-password",
            format!("Your {} account needs a new password", card.place),
        )
        .note("Your mail is still here. What you changed meanwhile waits and goes to the server afterwards.");
        // It can be renewed when nothing is wrong, too.
        if account.needs_sign_in {
            shown.text = if account.provider() == Some(Provider::ICloud) {
                "Apple no longer accepts the one my-mail has. This happens when you change your Apple password: it ends all \
                 app-specific passwords."
                    .to_owned()
            } else {
                format!("{} no longer accepts the one my-mail has.", card.place)
            };
        } else {
            shown.title = format!("A new password for your {} account", card.place);
        }
        shown.buttons([(action::SIGN_IN, "Continue"), (action::CANCEL, "Cancel")])
    } else {
        let shown = if let Some(help) = card.help {
            Card::new("password", help.title)
                .text(help.why)
                .note(help.note)
        } else if let Some(confirm) = &card.confirm {
            Card {
                lines: vec![
                    server_line("Incoming", &confirm.incoming, "encrypted", "Encrypted"),
                    server_line("Outgoing", &confirm.outgoing, "encrypted", "Encrypted"),
                ],
                ..Card::new("confirm", "Is this your mail server?").words(confirm_words(
                    domain,
                    &confirm.incoming.domain,
                    &confirm.outgoing.domain,
                ))
            }
        } else {
            Card::new("password", format!("Your password for {domain}"))
                .text("my-mail knows this provider's servers. Nothing else is needed.")
                .note(format!(
                    "The password stays in your system's keyring and goes only to {}, always encrypted.",
                    card.place
                ))
                .links([(action::ENTER_SERVERS, "Change the servers")])
        };
        shown.buttons([(action::SIGN_IN, "Add account"), (action::CANCEL, "Cancel")])
    };
    if let Some(help) = card.help {
        shown.steps = steps_of(help.steps);
        help.label.clone_into(&mut shown.field_label);
        help.hint.clone_into(&mut shown.field_hint);
    } else {
        shown.field_label = format!("Password for {}", card.address);
        if card.renews.is_none() && card.confirm.is_none() {
            "With two-factor sign-in, most providers want an app password here: look for that word in your account's security \
             settings."
                .clone_into(&mut shown.field_hint);
        }
    }
    if card.place == Provider::Google.name() && card.renews.is_none() {
        GOOGLE_TWO_STEPS.clone_into(&mut shown.page);
        shown.links = vec![
            button(action::OPEN_PAGE, "Turn on 2-Step Verification"),
            button(action::OWN_CLIENT, "Use your own Google client"),
        ];
    } else if let Some(page) = card.turn_on {
        page.clone_into(&mut shown.page);
        shown
            .links
            .insert(0, button(action::OPEN_PAGE, "Turn on access for mail apps"));
    }
    if refused {
        NOT_ACCEPTED.clone_into(&mut shown.field_problem);
        shown.wrong_field = "password";
    }
    shown
}

pub(super) fn server_line(
    label: &str,
    server: &ServerName,
    state: &'static str,
    word: &str,
) -> Line {
    Line {
        label: label.to_owned(),
        before: server.before.clone(),
        strong: server.domain.clone(),
        state,
        word: word.to_owned(),
    }
}

fn not_found(domain: &str, asked_thunderbird: bool) -> Card {
    let mut card = Card::new("not-found", format!("No settings found for {domain}"))
        .sign("info")
        .buttons([
            (action::ENTER_SERVERS, "Enter…"),
            (action::TRY_AGAIN, "Try again"),
        ]);
    let by_hand = Choice {
        title: "Enter the servers yourself",
        text: "They stand in your provider's help, under IMAP and SMTP.".to_owned(),
    };
    if asked_thunderbird {
        card.text = format!(
            "{domain} doesn't publish them, and Thunderbird's public list doesn't know it either."
        );
        card.choices = vec![by_hand];
    } else {
        card.text = format!("{domain} doesn't publish them. Two ways go on:");
        card.choices = vec![
            Choice {
                title: "Ask Thunderbird's public list",
                text: format!(
                    "Its server learns the name {domain} and your internet address. Your mail address isn't sent."
                ),
            },
            by_hand,
        ];
        card.buttons
            .insert(0, button(action::ASK_THUNDERBIRD, "Ask"));
    }
    card
}

const YOUR_NETWORK: &str = "your network";

fn inside_network(
    domain: &str,
    incoming: Option<&ServerName>,
    outgoing: Option<&ServerName>,
) -> Card {
    let line = |label, server: Option<&ServerName>| {
        server.map(|server| server_line(label, server, "network", YOUR_NETWORK))
    };
    Card {
        lines: [line("Incoming", incoming), line("Outgoing", outgoing)]
            .into_iter()
            .flatten()
            .collect(),
        ..Card::new("inside-network", "This mail server is inside your network")
            .sign("info")
            .text(format!(
                "{domain} says that its mail is at these names. Here they lead to a computer in the network you are in now, \
                 not on the internet.\nIn an office, over a VPN or with a server of your own, that can be right. In a café \
                 or a hotel it can be a trap, and my-mail can't tell the two apart. So it asks you to enter the server \
                 yourself."
            ))
            .note("Nothing was sent to it, neither your password nor your address.")
            .buttons([
                (action::ENTER_SERVERS, "Enter the servers"),
                (action::TRY_AGAIN, "Try again"),
                (action::CANCEL, "Cancel"),
            ])
    }
}

fn fields(server: &ServerFields) -> Fields {
    Fields {
        host: server.host.clone(),
        port: server.port.clone(),
        start_tls: server.encryption == Encryption::StartTls,
        user: server.user.clone(),
        ..Fields::default()
    }
}

fn by_hand(
    incoming: &ServerFields,
    outgoing: &ServerFields,
    changes: Option<&AccountSummary>,
    same: bool,
    is_inside_network: bool,
    around: &Around,
) -> Card {
    let mut card = Card {
        form: Form {
            incoming: fields(incoming),
            outgoing: fields(outgoing),
            same,
            password_hint: if changes.is_some() {
                "The password my-mail has"
            } else {
                ""
            },
        },
        ..Card::new("by-hand", "Your mail servers")
            .note("There is no choice without encryption: a password never travels in the open.")
            .buttons([
                (
                    action::USE_SERVERS,
                    if changes.is_some() {
                        "Save"
                    } else {
                        "Add account"
                    },
                ),
                (action::CANCEL, "Cancel"),
            ])
    };
    if is_inside_network {
        "Compare these names with what your company gave you. my-mail goes into your own network only for servers that you \
         entered."
            .clone_into(&mut card.text);
    }
    if around.refused {
        NOT_ACCEPTED.clone_into(&mut card.form.incoming.password_problem);
        card.wrong_field = "incoming.password";
    } else if around.outgoing_refused {
        // Incoming mail took it, so outgoing mail wants another.
        card.form.same = false;
        NOT_ACCEPTED.clone_into(&mut card.form.outgoing.password_problem);
        card.wrong_field = "outgoing.password";
    }
    card
}

impl Fields {
    /// Marks what can't be right.
    pub(crate) fn mark(&mut self, problems: FieldProblems) {
        let word = |is_wrong: bool, text: &str| {
            if is_wrong {
                text.to_owned()
            } else {
                String::new()
            }
        };
        self.host_problem = word(
            problems.host,
            "Enter the server's name, like imap.example.com.",
        );
        self.port_problem = word(problems.port, "A port is a number up to 65535.");
        self.user_problem = word(problems.user, "Enter the user name.");
        self.password_problem = word(problems.password, "Enter the password.");
    }
}

fn checking(place: &str, steps: CheckSteps) -> Card {
    let line = |label: &str, step: CheckStep, running: &str, done: &str| {
        let (state, word) = match step {
            CheckStep::Waiting => ("waiting", ""),
            CheckStep::Running => ("running", running),
            CheckStep::Done => ("done", done),
        };
        Line {
            label: label.to_owned(),
            state,
            word: word.to_owned(),
            ..Line::default()
        }
    };
    Card {
        lines: vec![
            line(
                "Encrypted connection",
                steps.encrypted,
                "connecting…",
                "encrypted",
            ),
            line("Incoming mail", steps.incoming, "signing in…", "signed in"),
            line("Outgoing mail", steps.outgoing, "signing in…", "signed in"),
            line("Your folders", steps.folders, "reading…", "found"),
        ],
        ..Card::new("checking", format!("Checking {place}…"))
            .text("The account is added only when both servers have let you in.")
            .buttons([(action::CANCEL, "Cancel")])
            .plain()
    }
}

/// The trouble a card is about: with incoming mail first, since nothing works without it.
pub(crate) fn first(failure: &CheckFailure) -> Option<(&ServerTrouble, bool)> {
    let incoming = failure.incoming.as_ref().map(|trouble| (trouble, false));
    incoming.or_else(|| failure.outgoing.as_ref().map(|trouble| (trouble, true)))
}

/// What is wrong with a password.
pub(crate) fn is_about_the_password(problem: &ServerProblem) -> bool {
    matches!(
        problem,
        ServerProblem::WrongPassword
            | ServerProblem::AppPasswordNeeded
            | ServerProblem::MailAppsOff { .. }
            | ServerProblem::UnusableSignIn
    )
}

const RETRY_OR_CHANGE: [(&str, &str); 2] = [
    (action::TRY_AGAIN, "Try again"),
    (action::ENTER_SERVERS, "Change the servers"),
];

fn failed(failure: &CheckFailure, around: &Around, clock: &dyn Fn(Timestamp) -> String) -> Card {
    let Some((trouble, is_outgoing)) = first(failure) else {
        return Card::new("failed", "Couldn't add the account")
            .sign("negative")
            .buttons(RETRY_OR_CHANGE);
    };
    let server = whole(&trouble.server);
    let place = if around.place.is_empty() {
        &trouble.server.domain
    } else {
        &around.place
    };
    let mut card = trouble_card(trouble, &server, place, clock);
    if trouble.problem == ServerProblem::PrivateServer {
        return private_server(failure, around, is_outgoing);
    }
    if is_outgoing && failure.can_read && is_about_the_password(&trouble.problem) {
        "Outgoing mail didn't work".clone_into(&mut card.title);
        card.text =
            format!("{place} lets you read but not send: {server} didn't accept the password.");
        card.buttons = vec![
            button(action::ENTER_SERVERS, "Change the outgoing password"),
            button(action::CANCEL, "Cancel"),
        ];
        return card.details(&trouble.details);
    }
    // Back in the fields the password is asked for there; otherwise it can be typed right here.
    let is_typed_again = matches!(
        trouble.problem,
        ServerProblem::WrongPassword | ServerProblem::UnusableSignIn
    );
    let is_field = is_typed_again && !around.from_form;
    if is_field {
        card.field_label = format!("Password for {}", around.address);
        NOT_ACCEPTED.clone_into(&mut card.field_problem);
        card.wrong_field = "password";
        for button in &mut card.buttons {
            if button.0 == action::TRY_AGAIN {
                button.0 = action::SIGN_IN_AGAIN;
            }
        }
    }
    card.details(&trouble.details)
}

fn private_server(failure: &CheckFailure, around: &Around, is_outgoing: bool) -> Card {
    let domain = domain_of(&around.address);
    if !is_outgoing || !failure.can_read {
        return inside_network(
            domain,
            failure.incoming.as_ref().map(|one| &one.server),
            failure.outgoing.as_ref().map(|one| &one.server),
        );
    }
    let Some(trouble) = &failure.outgoing else {
        return Card::default();
    };
    Card {
        lines: vec![
            Line {
                label: "Incoming".to_owned(),
                state: "done",
                word: "checked".to_owned(),
                ..Line::default()
            },
            server_line("Outgoing", &trouble.server, "network", YOUR_NETWORK),
        ],
        ..Card::new("outgoing-inside-network", "The outgoing server is inside your network")
            .sign("info")
            .text(format!(
                "Incoming mail works. For outgoing mail {domain} names {}, and here that leads to a computer in the network \
                 you are in now.\nIf this is your company's server, enter it yourself. If not, leave it: a stranger's \
                 network can answer with any name.",
                whole(&trouble.server)
            ))
            .note("Your password went to neither server.")
            .buttons([
                (action::ENTER_SERVERS, "Enter the server"),
                (action::TRY_AGAIN, "Try again"),
                (action::CANCEL, "Cancel"),
            ])
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one entry for each problem, as in the table of the design"
)]
fn trouble_card(
    trouble: &ServerTrouble,
    server: &str,
    place: &str,
    clock: &dyn Fn(Timestamp) -> String,
) -> Card {
    match &trouble.problem {
        ServerProblem::WrongPassword | ServerProblem::UnusableSignIn => {
            Card::new("wrong-password", format!("{place} didn't accept the password"))
                .text(
                    "Check it and try once more. If you use two-factor sign-in, it may want an app password instead of your \
                     usual one.",
                )
                .buttons([(action::TRY_AGAIN, "Try again"), (action::CANCEL, "Cancel")])
        }
        ServerProblem::AppPasswordNeeded => {
            Card::new("app-password-needed", format!("{place} wants an app password"))
                .text(format!(
                    "The password was your own {place} password. {place} keeps that for its own pages and gives apps one of \
                     their own."
                ))
                .note("What you typed wasn't kept.")
                .buttons([(action::HOW, "Show me how"), (action::CANCEL, "Cancel")])
        }
        ServerProblem::MailAppsOff { is_certain } => {
            Card::new("mail-apps-off", format!("{place} didn't let my-mail in"))
                .sign("warning")
                .text(if *is_certain {
                    format!("{place} doesn't allow mail apps yet.")
                } else {
                    format!("{place} doesn't allow mail apps yet, or the password is wrong.")
                })
                .buttons([(action::HOW, "Show me how"), (action::TRY_AGAIN, "Try again")])
        }
        ServerProblem::PlanWithoutMailApps => {
            Card::new("no-mail-apps", format!("{place} didn't let my-mail in"))
                .sign("warning")
                .text(if place == Provider::Fastmail.name() {
                    "Fastmail's Basic plan doesn't allow mail apps.".to_owned()
                } else {
                    format!("This plan at {place} doesn't allow mail apps.")
                })
                .buttons([(action::TRY_AGAIN, "Try again"), (action::CANCEL, "Cancel")])
        }
        ServerProblem::TooManyTries { wait } => {
            let at = Timestamp::now().unix_millis()
                + i64::try_from(wait.as_millis()).unwrap_or(i64::from(i32::MAX));
            Card::new("too-many-tries", "Too many tries")
                .sign("warning")
                .text(format!(
                    "{place} asks to wait. Try again at {}.",
                    clock(Timestamp::from_unix_millis(at))
                ))
                .buttons([(action::TRY_AGAIN, "Try again"), (action::CANCEL, "Cancel")])
        }
        ServerProblem::NoEncryption { .. } => Card::new(
            "no-encryption",
            "This server doesn't offer an encrypted connection",
        )
        .sign("negative")
        .text(
            "my-mail doesn't send passwords in the open, so it stopped before sending yours. Ask your provider for the \
             encrypted address of the server.",
        )
        .buttons([
            (action::ENTER_SERVERS, "Change the servers"),
            (action::CANCEL, "Cancel"),
        ]),
        ServerProblem::NoSuchServer => Card::new("no-such-server", format!("There is no server {server}"))
            .sign("warning")
            .text("Check the name for a typing mistake.")
            .buttons([
                (action::ENTER_SERVERS, "Change the servers"),
                (action::TRY_AGAIN, "Try again"),
            ]),
        ServerProblem::NoAnswer { .. } => Card::new("no-answer", format!("{server} didn't answer"))
            .sign("warning")
            .text(format!(
                "The name exists, but nothing answers on port {}. The server may be down, or this network may block it.",
                trouble.port
            ))
            .buttons(RETRY_OR_CHANGE),
        ServerProblem::NotAMailServer { .. } => {
            Card::new("not-a-mail-server", format!("{server} didn't answer as a mail server"))
                .sign("warning")
                .text(format!(
                    "Something answers on port {}, but it isn't a mail server. Check the port and the encryption.",
                    trouble.port
                ))
                .buttons(RETRY_OR_CHANGE)
        }
        ServerProblem::OtherName { offer: Some(offer), .. } => other_name(server, offer.as_str()),
        ServerProblem::OtherName { offer: None, .. } => no_name(server),
        ServerProblem::CertificateDate => Card::new("certificate", "my-mail can't be sure this is your server")
            .sign("negative")
            .text("Its certificate has expired or isn't valid yet. If this computer's clock is wrong, set it first.")
            .note("Nothing was sent.")
            .buttons(RETRY_OR_CHANGE),
        ServerProblem::UnknownAuthority { signer, .. } => {
            Card::new("certificate", "my-mail can't be sure this is your server")
                .sign("negative")
                .text(match signer {
                    Some(signer) => format!(
                        "Its certificate was signed by “{signer}”, which this computer doesn't know. If that is your \
                         company, ask your IT team to install it on this computer."
                    ),
                    None => "Nobody this computer knows vouches for its certificate. If the server is your company's, ask \
                             your IT team."
                        .to_owned(),
                })
                .note("Nothing was sent.")
                .buttons(RETRY_OR_CHANGE)
        }
        ServerProblem::LocalProgram { fingerprint } | ServerProblem::CertificateChanged { fingerprint } => Card {
            copy_text: fingerprint.to_string(),
            ..Card::new("trust-program", "Trust the mail program on this computer?")
                .sign("lock")
                .text(format!(
                    "{server} is this computer: Proton Mail Bridge or something like it. It made its own certificate, so \
                     compare this with the one in its window:"
                ))
                .note(
                    "my-mail then accepts only this one. If it changes, you are asked again. For servers elsewhere this \
                     isn't offered.",
                )
                .buttons([(action::TRUST, "Trust it"), (action::CANCEL, "Cancel")])
        },
        ServerProblem::Tampered => Card::new("tampered", "my-mail stopped to protect your password")
            .sign("negative")
            .text(format!(
                "{server} didn't keep to the rules of an encrypted connection. Somebody in this network may be interfering. \
                 Try again in another network."
            ))
            .note("Your password wasn't sent.")
            .buttons(RETRY_OR_CHANGE),
        ServerProblem::NoSignInMethod => Card::new("no-way-to-sign-in", format!("my-mail can't sign in at {place}"))
            .sign("warning")
            .text("The server offers no way to sign in that my-mail knows.")
            .buttons([
                (action::ENTER_SERVERS, "Change the servers"),
                (action::CANCEL, "Cancel"),
            ]),
        ServerProblem::Busy => Card::new("busy-server", format!("{place} is busy"))
            .sign("warning")
            .text("The server asks to come back later. Trying again in a few minutes usually helps.")
            .buttons(RETRY_OR_CHANGE),
        ServerProblem::ConnectionLost => Card::new("connection-lost", format!("The connection to {server} broke"))
            .sign("warning")
            .text("Trying again usually helps.")
            .buttons(RETRY_OR_CHANGE),
        _ => Card::new("refused", format!("{place} didn't let my-mail in"))
            .sign("negative")
            .text("The server refused. Its own words are in the details.")
            .buttons(RETRY_OR_CHANGE),
    }
}

/// No name it proves can be offered.
fn no_name(server: &str) -> Card {
    Card::new("certificate", "my-mail can't be sure this is your server")
        .sign("negative")
        .text(format!(
            "You entered {server}, but the server proves to be another one."
        ))
        .note("Nothing was sent.")
        .buttons(RETRY_OR_CHANGE)
}

fn other_name(server: &str, offer: &str) -> Card {
    let mut card = Card::new("other-name", "The server has another name")
        .sign("warning")
        .text(format!(
            "You entered {server}, but the server proves to be {offer}. That is usual where many share one server."
        ))
        .note("The new name is used from now on, and only that one.");
    card.buttons = vec![
        (action::USE_NAME, format!("Use {offer}")),
        button(action::ENTER_SERVERS, "Change the servers"),
    ];
    card
}

fn local(problem: LocalProblem, details: &str) -> Card {
    match problem {
        LocalProblem::Keyring => Card::new("keyring-refused", "Couldn't save your sign-in")
            .text("Your keyring didn't accept it, so nothing was changed. The sign-in itself worked."),
        LocalProblem::KeyringUnread => {
            Card::new("keyring-unread", "Couldn't sign in").text("Nothing was changed.")
        }
        LocalProblem::Storage => Card::new("storage-failed", "Couldn't save the account").text(
            "my-mail couldn't use its data on this computer; the disk may be full. Nothing was changed.",
        ),
    }
    .sign("negative")
    .details(details)
    .buttons([(action::RESTART, "Try again")])
}

/// "3 changes that haven't reached the server".
fn counted(count: u32, one: &str, many: &str) -> Option<String> {
    match count {
        0 => None,
        1 => Some(format!("1 {one}")),
        count => Some(format!("{count} {many}")),
    }
}

/// What "Set it up…" asks before an account gives up its own servers for the calendar and contacts (DESIGN §3.35).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Question {
    pub(crate) title: &'static str,
    pub(crate) text: String,
    /// The words of the button that does it; empty when nothing is asked.
    pub(crate) act: &'static str,
}

/// The question about these servers. There is none where nothing leaves.
pub(crate) fn about_leaving(leaving: &Leaving) -> Question {
    let (calendars, contacts) = (
        leaving.calendars.as_ref().map(whole),
        leaving.contacts.as_ref().map(whole),
    );
    // Whose they are, and where nothing is deleted.
    let (whose, at) = match (&calendars, &contacts) {
        (Some(at), Some(other)) if at == other => (
            format!("This account's calendars and contacts come from {at}."),
            at.clone(),
        ),
        (Some(at), Some(other)) => (
            format!("This account's calendars come from {at}, and its contacts from {other}."),
            format!("{at} and {other}"),
        ),
        (Some(at), None) => (
            format!("This account's calendars come from {at}."),
            at.clone(),
        ),
        (None, Some(at)) => (
            format!("This account's contacts come from {at}."),
            at.clone(),
        ),
        (None, None) => return Question::default(),
    };
    let stars = counted(
        leaving.stars,
        "star that is only on this computer goes with them.",
        "stars that are only on this computer go with them.",
    );
    let stars = stars.map_or_else(String::new, |stars| format!(" {stars}"));
    Question {
        title: if calendars.is_some() {
            "Your other calendars leave my-mail"
        } else {
            "Your other contacts leave my-mail"
        },
        text: format!(
            "{whose} With your own Google client they come from Google. Nothing is deleted at {at}, but my-mail doesn't show it in this \
             account any more.{stars}"
        ),
        act: "Set it up anyway…",
    }
}

/// The same question where the servers came after the first one was answered. The safe answer has the keyboard.
fn others_leave(leaving: &Leaving) -> Card {
    let question = about_leaving(leaving);
    Card::new("others-leave", question.title)
        .sign("warning")
        .text(question.text)
        .buttons([
            (action::CANCEL, "Cancel"),
            (action::SET_UP_ANYWAY, question.act),
        ])
        .plain()
}

fn would_lose(account: &AccountSummary, losses: &Losses) -> Card {
    let lines = [
        counted(
            losses.changes,
            "change that hasn't reached the server is lost",
            "changes that haven't reached the server are lost",
        ),
        counted(
            losses.maybe_sent,
            "message in the Outbox may have been sent; the new server can't tell",
            "messages in the Outbox may have been sent; the new server can't tell",
        ),
        counted(
            losses.snoozed,
            "snoozed message stays in the old mailbox",
            "snoozed messages stay in the old mailbox",
        ),
        counted(
            losses.files,
            "file of a draft is only at the old server",
            "files of drafts are only at the old server",
        ),
        counted(
            losses.favourites,
            "folder goes from the favourites",
            "folders go from the favourites",
        ),
    ];
    Card {
        lines: lines
            .into_iter()
            .flatten()
            .map(|label| Line {
                label,
                ..Line::default()
            })
            .collect(),
        ..Card::new("would-lose", "This is another mailbox")
            .sign("warning")
            .text(format!(
                "With these servers {} is another mailbox, and its mail is fetched anew.",
                account.address
            ))
            .note("Nothing was changed yet.")
            .buttons([
                (action::CHANGE_ANYWAY, "Change anyway"),
                (action::CANCEL, "Cancel"),
            ])
    }
}

/// "Nothing answers there. Port 587 does.", under the port, when the check found another way at the same server.
pub(crate) fn other_port(problem: &ServerProblem) -> Option<String> {
    let (words, way) = match problem {
        ServerProblem::NoAnswer { other } => ("Nothing answers there.", other),
        ServerProblem::NoEncryption { other } => ("There is no encryption there.", other),
        ServerProblem::NotAMailServer { other } => ("That isn't a mail server.", other),
        _ => return None,
    };
    way.map(|way| format!("{words} Port {} does.", way.port))
        .map(|text| match problem {
            ServerProblem::NoEncryption { .. } => text.replace("does.", "has it."),
            ServerProblem::NotAMailServer { .. } => text.replace("does.", "is one."),
            _ => text,
        })
}
