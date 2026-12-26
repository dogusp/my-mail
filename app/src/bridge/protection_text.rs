//! What is said of a message in which something is signed or encrypted (DESIGN §3.39): the marks under its sender, what stands over
//! its text or in its place, and what a press on a mark tells. Plain Rust, tested without Qt.
//!
//! Every name here comes out of a message or a certificate and is untrusted. **A mark never names whoever a message says it is from:**
//! "Signed by" is followed by what the certificate says, or by the address the signature was held against.

use my_mail_core::keys::KeyKind;
use my_mail_core::protection::{
    CannotOpen, Doubt, EncryptionMark, FrameState, HowKnown, KeyChoice, LookedUp, NotKnown,
    ProtectedFrame, ProtectionNotice, ProtectionView, SignatureMark, Signer,
};
use my_mail_core::{Mailbox, Quote, ReadMessage, TextLink, Timestamp, address_key, is_from_file};

use super::keys_text::{day, near_day};
use super::message_text::first_name;
use super::reading_text::{clean, is_own};
use super::when::Calendar;

/// The most readers named before "and 3 more".
const MAX_READERS: usize = 5;

/// What a button does. [`Self::id`] is its name in the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    /// The notice goes for this showing.
    Later,
    UnlockKeyring,
    TryAgain,
    BringIn,
    /// Settings → Encryption. The view opens it.
    Settings,
    /// "Find a key for…" (§3.40). The view opens it.
    FindKey,
    Save,
    AskAgain,
    Junk,
    /// The panel of the marks. The view opens it.
    Explain,
    LookUp,
    OpenPart,
    /// "Compare the key…": the step of "People's keys" (§3.41), over whatever is open.
    Compare,
    /// The key's groups alone.
    ShowKey,
    /// "Show both keys": the sender's page in Settings.
    ShowPerson,
    /// "Add a key from a file…": somebody else's.
    AddKey,
    /// "Trust your company's certificate…": out of the same files, and asked about over the main window.
    TrustCompany,
}

impl Act {
    pub(crate) const ALL: [Self; 17] = [
        Self::Later,
        Self::UnlockKeyring,
        Self::TryAgain,
        Self::BringIn,
        Self::Settings,
        Self::FindKey,
        Self::Save,
        Self::AskAgain,
        Self::Junk,
        Self::Explain,
        Self::LookUp,
        Self::OpenPart,
        Self::Compare,
        Self::ShowKey,
        Self::ShowPerson,
        Self::AddKey,
        Self::TrustCompany,
    ];

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Later => "later",
            Self::UnlockKeyring => "unlock-keyring",
            Self::TryAgain => "try-again",
            Self::BringIn => "bring-in",
            Self::Settings => "settings",
            Self::FindKey => "find-key",
            Self::Save => "save",
            Self::AskAgain => "ask-again",
            Self::Junk => "junk",
            Self::Explain => "explain",
            Self::LookUp => "look-up",
            Self::OpenPart => "open-part",
            Self::Compare => "compare",
            Self::ShowKey => "show-key",
            Self::ShowPerson => "show-person",
            Self::AddKey => "add-key",
            Self::TrustCompany => "trust-company",
        }
    }
}

/// A button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Button {
    pub(crate) act: Act,
    pub(crate) text: String,
    /// What pressing it does besides, for the tooltip.
    pub(crate) tip: String,
}

/// How something is coloured: as anything else, "look at this", or a signature of somebody else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Tone {
    #[default]
    Plain,
    Warning,
    Negative,
}

impl Tone {
    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Warning => "warning",
            Self::Negative => "negative",
        }
    }
}

/// A mark under the sender.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct MarkFace {
    pub(crate) icon: &'static str,
    pub(crate) tone: Tone,
    pub(crate) text: String,
    /// What a screen reader says of it.
    pub(crate) spoken: String,
}

/// One of the keys to choose from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChoiceFace {
    pub(crate) name: String,
    pub(crate) note: String,
    /// The last two groups of the fingerprint, where two would read alike.
    pub(crate) groups: String,
}

/// What stands over the text, or in its place.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct NoticeFace {
    pub(crate) icon: &'static str,
    pub(crate) tone: Tone,
    pub(crate) title: String,
    pub(crate) text: String,
    /// It asks for the passphrase of one's key.
    pub(crate) asks: bool,
    /// The passphrase is being tried.
    pub(crate) is_busy: bool,
    /// Another one each time what was typed has done its duty: with another message, part or key, and once it was used. The field empties
    /// itself then (`SecretField`).
    pub(crate) piece: String,
    /// Why it didn't open, at the field.
    pub(crate) problem: String,
    pub(crate) choices: Vec<ChoiceFace>,
    /// The key that is tried next.
    pub(crate) chosen: usize,
    pub(crate) buttons: Vec<Button>,
}

/// A line of what a mark means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) icon: &'static str,
    pub(crate) tone: Tone,
    pub(crate) text: String,
    pub(crate) button: Option<Button>,
}

/// A protected part of a message that isn't protected as a whole.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct FrameFace {
    pub(crate) part: String,
    pub(crate) heading: &'static str,
    /// What came out of it, as plain text.
    pub(crate) text: String,
    pub(crate) quotes: Vec<Quote>,
    pub(crate) links: Vec<TextLink>,
    pub(crate) button: Option<Button>,
    pub(crate) notice: Option<NoticeFace>,
}

/// All that is shown of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Protected {
    pub(crate) marks: Vec<MarkFace>,
    /// The panel: its title, its lines and what stands at its foot.
    pub(crate) title: String,
    pub(crate) lines: Vec<Line>,
    pub(crate) foot: String,
    /// "Priya's certificate", beside it: the groups of the key.
    pub(crate) link: Option<Button>,
    /// "Inside, this message names another sender: …"
    pub(crate) other_sender: String,
    pub(crate) notice: Option<NoticeFace>,
    pub(crate) frames: Vec<FrameFace>,
}

/// What the view knows around a message.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(crate) struct Around<'a> {
    pub(crate) read: &'a ReadMessage,
    pub(crate) calendar: &'a Calendar,
    /// Pictures from the internet are shown in it.
    pub(crate) has_pictures: bool,
    /// The user put the notice off.
    pub(crate) is_later: bool,
    /// The keyring was to be unlocked, and is locked still.
    pub(crate) is_still_locked: bool,
    /// Nothing could be looked up, and whether that is because there is no connection.
    pub(crate) offline: bool,
    /// The names of the user's accounts, by their addresses.
    pub(crate) accounts: &'a [(String, String)],
}

fn button(act: Act, text: impl Into<String>) -> Button {
    Button {
        act,
        text: text.into(),
        tip: String::new(),
    }
}

/// The one a message is from, as the sentences name him.
struct Sender {
    /// "Mateo"; the address where there is no name, or where the name claims to be another address.
    first: String,
    /// "Mateo's".
    whose: String,
    full: String,
    /// With a certificate the words say so in place of "key".
    key: &'static str,
}

impl Sender {
    fn of(read: &ReadMessage, kind: Option<KeyKind>) -> Self {
        let from = read.message.from.as_ref();
        let address = |who: &Mailbox| clean(who.address.as_str());
        let (first, full) = match from {
            Some(who) if read.name_claims.is_some() => (address(who), address(who)),
            Some(who) => (clean(first_name(who)), clean(who.label())),
            None => Default::default(),
        };
        let first = if first.is_empty() {
            "The sender".to_owned()
        } else {
            first
        };
        Self {
            whose: format!("{first}'s"),
            full: if full.is_empty() { first.clone() } else { full },
            first,
            key: match kind {
                Some(KeyKind::Smime) => "certificate",
                _ => "key",
            },
        }
    }
}

const NOT_COUNTED: &str = " Treat it like a message without a signature.";

/// What is said of a message; nothing of one in which nothing is protected.
pub(crate) fn protected(view: &ProtectionView, around: &Around<'_>) -> Protected {
    if view.is_empty() {
        return Protected::default();
    }
    let sender = Sender::of(around.read, view.details.kind);
    let words = Words {
        view,
        around,
        sender,
    };
    let marks: Vec<MarkFace> = words
        .encryption()
        .into_iter()
        .chain(words.signature())
        .collect();
    Protected {
        title: words.title(&marks),
        lines: words.lines(),
        foot: words.foot(),
        link: words.link(),
        other_sender: view
            .other_sender
            .as_ref()
            .map_or_else(String::new, |other| {
                format!(
                    "Inside, this message names another sender: {}.",
                    clean(other)
                )
            }),
        notice: view
            .notice
            .as_ref()
            .filter(|_| !around.is_later)
            .map(|notice| words.notice(notice)),
        frames: view.frames.iter().map(|frame| words.frame(frame)).collect(),
        marks,
    }
}

/// The key a message is signed with, for the steps about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SignedKey {
    /// Whom the message says it is from: the key is compared for this address.
    pub(crate) address: String,
    /// "Priya's certificate": whose the key says it is, which need not be the sender.
    pub(crate) title: String,
    pub(crate) signer: Signer,
}

/// `None` where no key is at hand.
pub(crate) fn signed_key(view: &ProtectionView, read: &ReadMessage) -> Option<SignedKey> {
    let signer = view.details.signer.clone()?;
    let kind = signer.key.kind();
    let address = read.message.from.as_ref()?.address.as_str().to_owned();
    let key = address_key(&address);
    let is_senders = |one: &String| address_key(one) == key;
    let whose = if signer.addresses.iter().any(is_senders) {
        Some(Sender::of(read, Some(kind)).whose)
    } else {
        // Whoever that is: a name out of a certificate, or an address.
        let all = std::iter::once(&signer.name).chain(&signer.addresses);
        let mut named = all.map(|name| clean(name)).filter(|name| !name.is_empty());
        named.next().map(|name| whose(&name))
    };
    let key = match kind {
        KeyKind::Smime => "certificate",
        KeyKind::OpenPgp => "key",
    };
    let title = whose.map_or_else(|| capital(key), |whose| format!("{whose} {key}"));
    Some(SignedKey {
        address,
        title,
        signer,
    })
}

/// "Certificate from Example Ltd, until 4 March 2028 · S/MIME".
pub(crate) fn about_key(kind: KeyKind, signer: Option<&Signer>, calendar: &Calendar) -> String {
    let kind = match kind {
        KeyKind::Smime => "S/MIME",
        KeyKind::OpenPgp => "OpenPGP",
    };
    let Some(signer) = signer else {
        return kind.to_owned();
    };
    let issuer = clean(&signer.issuer);
    let until = signer.until.map(|until| day(calendar, until));
    match (issuer.as_str(), until) {
        ("", _) => kind.to_owned(),
        (issuer, None) => format!("Certificate from {issuer} · {kind}"),
        (issuer, Some(until)) => format!("Certificate from {issuer}, until {until} · {kind}"),
    }
}

struct Words<'a> {
    view: &'a ProtectionView,
    around: &'a Around<'a>,
    sender: Sender,
}

impl Words<'_> {
    fn encryption(&self) -> Option<MarkFace> {
        let text = match self.view.encryption? {
            EncryptionMark::Whole => "Encrypted",
            EncryptionMark::Partly => "Partly encrypted",
        };
        Some(MarkFace {
            icon: "lock",
            tone: Tone::Plain,
            text: text.to_owned(),
            spoken: text.to_owned(),
        })
    }

    /// Whom a good signature belongs to.
    fn signer(&self, who: &str, how: HowKnown) -> String {
        let signer = self.view.details.signer.as_ref();
        let name = signer.map(|signer| clean(&signer.name)).unwrap_or_default();
        if how == HowKnown::Certified && !name.is_empty() {
            name
        } else {
            clean(who)
        }
    }

    fn signature(&self) -> Option<MarkFace> {
        let key = self.sender.key;
        let mark = self.view.signature.as_ref()?;
        if mark.is_good() && self.around.has_pictures {
            let text = "Signed, without the pictures";
            return Some(MarkFace {
                icon: "info",
                tone: Tone::Plain,
                text: text.to_owned(),
                spoken: text.to_owned(),
            });
        }
        let mut is_in_order = false;
        let (icon, tone, text) = match mark {
            SignatureMark::SignedBy {
                who,
                how,
                looked_up,
            } => {
                is_in_order = *looked_up == LookedUp::NotWithdrawn;
                let by = format!("Signed by {}", self.signer(who, *how));
                ("check", Tone::Plain, by)
            }
            SignatureMark::NotCompared { .. } | SignatureMark::Doubtful(Doubt::Untrusted) => {
                ("key", Tone::Plain, format!("Signed, {key} not checked"))
            }
            SignatureMark::KeyNotKnown => ("key", Tone::Plain, format!("Signed, {key} not known")),
            SignatureMark::NewKey => ("warning", Tone::Warning, format!("Signed with a new {key}")),
            SignatureMark::DoesNotMatch => {
                let text = "Signature doesn't match".to_owned();
                ("warning", Tone::Warning, text)
            }
            SignatureMark::SomebodyElse => (
                "warning",
                Tone::Negative,
                "Signed by somebody else".to_owned(),
            ),
            SignatureMark::NotTheirKey => {
                let text = format!("Not {} {key}", self.sender.whose);
                ("warning", Tone::Negative, text)
            }
            SignatureMark::ForSomebodyElse => (
                "warning",
                Tone::Warning,
                "Signed for somebody else".to_owned(),
            ),
            SignatureMark::PerhapsWithdrawn => {
                let text = format!("{} may be withdrawn", capital(key));
                ("warning", Tone::Warning, text)
            }
            SignatureMark::Doubtful(Doubt::Ended) => {
                let text = format!("Signed with a {key} that had ended");
                ("warning", Tone::Warning, text)
            }
            SignatureMark::Doubtful(Doubt::WithdrawnUnsafe(_) | Doubt::WithdrawnRetired(_)) => (
                "warning",
                Tone::Warning,
                format!("Signed with a withdrawn {key}"),
            ),
            SignatureMark::NotChecked(_) => {
                let text = "Signature can't be checked".to_owned();
                ("warning", Tone::Warning, text)
            }
        };
        let spoken = if is_in_order {
            format!("{text}, in order")
        } else {
            text.clone()
        };
        Some(MarkFace {
            icon,
            tone,
            text,
            spoken,
        })
    }

    fn title(&self, marks: &[MarkFace]) -> String {
        match (marks, self.view.signature.as_ref()) {
            ([encryption, signature], Some(mark)) if mark.is_good() => {
                format!("{}, and {}", encryption.text, small(&signature.text))
            }
            ([first, ..], _) => first.text.clone(),
            ([], _) => String::new(),
        }
    }

    // ----- What a mark means -----

    fn lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        if self.view.encryption == Some(EncryptionMark::Whole) {
            lines.push(line("lock", self.readers()));
            let seen = "Who wrote to whom, and when, can still be seen by the mail servers.";
            lines.push(line("mail", seen));
        }
        if let Some(mark) = &self.view.signature {
            self.about(mark, &mut lines);
        }
        lines
    }

    /// "Only you, Lena Fischer and Priya can read the text and the files."
    fn readers(&self) -> String {
        let read = self.around.read;
        let from = read.message.from.as_ref();
        let mut names = vec!["you".to_owned()];
        let mut name = |name: String| {
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        };
        // A message that is a file belongs to none of the accounts, and may be to any of them.
        let is_me = |who: Option<&Mailbox>| {
            let address = who.map(|who| who.address.key()).unwrap_or_default();
            let mut accounts = self.around.accounts.iter();
            is_own(read, who) || accounts.any(|(_, its)| address_key(its) == address)
        };
        for who in read.to.iter().chain(&read.cc) {
            if !is_me(Some(who)) {
                name(clean(who.label()));
            }
        }
        if from.is_some() && !is_me(from) {
            name(self.sender.first.clone());
        }
        let more = names.len().saturating_sub(MAX_READERS);
        names.truncate(MAX_READERS);
        if more > 0 {
            names.push(format!("{more} more"));
        }
        let last = names.pop().unwrap_or_default();
        let all = if names.is_empty() {
            last
        } else {
            format!("{} and {last}", names.join(", "))
        };
        format!("Only {all} can read the text and the files.")
    }

    fn about(&self, mark: &SignatureMark, lines: &mut Vec<Line>) {
        let Sender {
            first, whose, key, ..
        } = &self.sender;
        let details = &self.view.details;
        match mark {
            SignatureMark::SignedBy { who, looked_up, .. } => {
                let from = format!(
                    "It comes from {} and wasn't changed on the way.",
                    clean(who)
                );
                lines.push(line("check", from));
                if self.around.has_pictures {
                    lines.push(line(
                        "info",
                        format!(
                            "{first} signed the text. The pictures came from the internet just now and aren't part of it, so anybody \
                             could have changed them."
                        ),
                    ));
                }
                self.withdrawal(*looked_up, lines);
            }
            SignatureMark::NotCompared { is_first: false } => lines.push(Line {
                button: Some(button(Act::Compare, format!("Compare the {key}…"))),
                ..line(
                    "key",
                    format!(
                        "The same {key} as in earlier messages from {first}. That it is {whose} only comparing shows."
                    ),
                )
            }),
            SignatureMark::NotCompared { is_first: true } => {
                lines.push(line("key", NOT_COMPARED.replace("key", key)));
            }
            SignatureMark::NewKey
            | SignatureMark::DoesNotMatch
            | SignatureMark::SomebodyElse => {
                if let Some(notice) = &self.view.notice {
                    let notice = self.notice(notice);
                    lines.push(Line {
                        tone: notice.tone,
                        ..line("warning", notice.text)
                    });
                }
            }
            SignatureMark::NotTheirKey => lines.push(warning(format!(
                "You found that this {key} isn't {whose}."
            ))),
            SignatureMark::ForSomebodyElse => lines.push(warning(format!(
                "The signature fits, but it names the {key}s it was made for, and none of them is yours."
            ))),
            SignatureMark::PerhapsWithdrawn => lines.push(warning(
                "Withdrawn in somebody else's name, not checked.".to_owned(),
            )),
            SignatureMark::Doubtful(Doubt::Untrusted) => lines.push(Line {
                button: Some(button(
                    Act::TrustCompany,
                    "Trust your company's certificate…",
                )),
                ..line("info", "Nobody known vouches for this certificate.")
            }),
            SignatureMark::Doubtful(Doubt::Ended) => {
                let until = details.signer.as_ref().and_then(|signer| signer.until);
                let ended = until.map_or_else(
                    || format!("{whose} {key} had ended before this was signed."),
                    |until| {
                        let day = near_day(self.around.calendar, until);
                        format!("{whose} {key} ended on {day}, and this was signed after that.")
                    },
                );
                lines.push(warning(format!(
                    "{ended} If it matters, ask {first}, by phone and not by answering."
                )));
            }
            SignatureMark::Doubtful(Doubt::WithdrawnUnsafe(since)) => {
                lines.push(warning(self.withdrawn(*since, false)));
            }
            SignatureMark::Doubtful(Doubt::WithdrawnRetired(since)) => {
                lines.push(warning(self.withdrawn(*since, true)));
            }
            SignatureMark::KeyNotKnown => lines.push(Line {
                button: Some(button(Act::FindKey, "Find a key…")),
                ..line(
                    "key",
                    format!(
                        "my-mail doesn't have the {key} this was signed with, so it can't tell who signed it.{NOT_COUNTED}"
                    ),
                )
            }),
            SignatureMark::NotChecked(why) => lines.push(not_checked(*why)),
        }
        let says_so = matches!(
            mark,
            SignatureMark::ForSomebodyElse | SignatureMark::PerhapsWithdrawn
        );
        if says_so && !details.is_compared {
            lines.push(line("key", NOT_COMPARED.replace("key", key)));
        }
    }

    /// Whether anybody was asked if the certificate was withdrawn.
    fn withdrawal(&self, looked_up: LookedUp, lines: &mut Vec<Line>) {
        let details = &self.view.details;
        match (looked_up, details.looked_up_at) {
            (LookedUp::NotWithdrawn, Some(at)) => {
                let (day, time) = self.around.calendar.behind(at);
                lines.push(line(
                    "check",
                    format!("Not withdrawn, looked up {day} at {time}."),
                ));
            }
            (LookedUp::NotYet, _) if details.can_look_up => {
                let issuer = details.signer.as_ref();
                let issuer = issuer
                    .map(|signer| clean(&signer.issuer))
                    .unwrap_or_default();
                let tip = if issuer.is_empty() {
                    String::new()
                } else {
                    format!("Asks {} authority over the internet.", whose(&issuer))
                };
                let text = match (details.is_look_up_failed, self.around.offline) {
                    (true, true) => {
                        "Couldn't check whether the certificate was withdrawn: offline."
                    }
                    (true, false) => "Couldn't check whether the certificate was withdrawn.",
                    (false, _) => {
                        "Whether the certificate was withdrawn wasn't looked up, because opening a message asks nobody."
                    }
                };
                lines.push(Line {
                    button: Some(Button {
                        tip,
                        ..button(Act::LookUp, "Look it up")
                    }),
                    ..line("info", text)
                });
            }
            _ => {}
        }
    }

    fn foot(&self) -> String {
        let details = &self.view.details;
        let kind = |kind| about_key(kind, details.signer.as_ref(), self.around.calendar);
        details.kind.map_or_else(String::new, kind)
    }

    /// To the certificate or key itself, named as whose it says it is.
    fn link(&self) -> Option<Button> {
        let title = signed_key(self.view, self.around.read)?.title;
        Some(button(Act::ShowKey, title))
    }

    // ----- The notices -----

    fn withdrawn(&self, since: Option<i64>, is_retired: bool) -> String {
        let Sender { first, key, .. } = &self.sender;
        let on = since.map(|since| near_day(self.around.calendar, since));
        if is_retired {
            let on = on.map_or_else(String::new, |on| format!(" on {on}"));
            return format!(
                "It was withdrawn{on}, because {first} no longer uses it, and this was signed after that. Ask {first}, by phone and not \
                 by answering."
            );
        }
        let issuer = self.view.details.signer.as_ref();
        let issuer = issuer
            .map(|signer| clean(&signer.issuer))
            .unwrap_or_default();
        let taken_back = match on {
            Some(on) if *key == "certificate" && !issuer.is_empty() => {
                format!("The certificate was withdrawn by {issuer} on {on}.")
            }
            Some(on) => format!("It was withdrawn on {on}."),
            None => format!("{first} has withdrawn it."),
        };
        format!(
            "{taken_back} Somebody else may have it, so this signature doesn't count. Ask {first}, by phone and not by answering."
        )
    }

    fn ask_again(&self) -> Button {
        button(
            Act::AskAgain,
            format!("Ask {} to send it again", self.sender.first),
        )
    }

    #[allow(clippy::too_many_lines)] // One text for each case of the table in DESIGN §3.39.
    fn notice(&self, notice: &ProtectionNotice) -> NoticeFace {
        let Sender {
            first,
            whose,
            full,
            key,
        } = &self.sender;
        // Only of a signature whose key is at hand.
        let has_key = self.view.details.signer.is_some();
        let compare = |words: String| has_key.then(|| button(Act::Compare, words));
        let show = || has_key.then(|| button(Act::ShowKey, format!("Show the {key}")));
        // One that is a file is in no folder.
        let junk =
            (!is_from_file(self.around.read.message.id)).then(|| button(Act::Junk, "Move to Junk"));
        let bring_in = || button(Act::BringIn, "Bring in a key…");
        let explain = || button(Act::Explain, "What does this mean?");
        match notice {
            ProtectionNotice::FirstKey => said(
                ("key", Tone::Plain),
                "",
                format!(
                    "This is the first signed message from {first}. Compare the {key} once, and my-mail tells you if it ever changes."
                ),
                compare(format!("Compare the {key}…"))
                    .into_iter()
                    .chain([button(Act::Later, "Later")])
                    .collect(),
            ),
            ProtectionNotice::KeyChanged { until } => {
                let before = until.map_or_else(
                    || format!("{first} used another {key} before, which you had compared."),
                    |until| {
                        let day = near_day(self.around.calendar, seconds(until));
                        format!("Until {day} {first} used another {key}, which you had compared.")
                    },
                );
                said(
                    WARNING,
                    format!("{whose} {key} has changed"),
                    format!(
                        "{before} Ask them, by phone and not by answering, before you trust this message."
                    ),
                    compare(format!("Compare the {key}…"))
                        .into_iter()
                        .chain(
                            has_key.then(|| button(Act::ShowPerson, format!("Show both {key}s"))),
                        )
                        .collect(),
                )
            }
            ProtectionNotice::Changed { is_by_sender } => {
                let after = if *is_by_sender {
                    format!("after {first} signed it")
                } else {
                    "after it was signed".to_owned()
                };
                said(
                    WARNING,
                    "This is not exactly what was signed",
                    format!(
                        "The message was changed {after}. A mailing list that adds a footer does that, and so does somebody who tampers \
                         with it."
                    ),
                    vec![explain()],
                )
            }
            ProtectionNotice::OtherSigner(addresses) => {
                let whose = addresses
                    .iter()
                    .map(|address| clean(address))
                    .collect::<Vec<_>>()
                    .join(", ");
                let belongs = if whose.is_empty() {
                    "somebody else".to_owned()
                } else {
                    whose
                };
                said(
                    NEGATIVE,
                    "The sender and the signature don't match",
                    format!(
                        "It says it is from {full}, but the signature belongs to {belongs}. Don't answer, pay or open files before you \
                         have asked {first}."
                    ),
                    junk.into_iter().chain(show()).collect(),
                )
            }
            ProtectionNotice::NotTheirKey => said(
                NEGATIVE,
                format!("This isn't {whose} {key}"),
                format!(
                    "You compared it, and it wasn't the one {first} has. Somebody else may be writing in {whose} name. Don't answer, pay \
                     or open files before you have asked {first}."
                ),
                junk.into_iter()
                    .chain(compare("Compare again…".to_owned()))
                    .collect(),
            ),
            ProtectionNotice::ForSomebodyElse => {
                let signer = self.view.details.signer.as_ref();
                let from = self.around.read.message.from.as_ref();
                let bears = signer.zip(from).is_some_and(|(signer, from)| {
                    let sender = from.address.key();
                    let is_it = |address: &String| address_key(address) == sender;
                    signer.addresses.iter().any(is_it)
                });
                let text = if bears {
                    format!(
                        "{first} signed this for somebody else, not for you. Somebody may have passed it on, so don't take it as written \
                         to you."
                    )
                } else {
                    "This was signed for somebody else, not for you.".to_owned()
                };
                said(
                    WARNING,
                    "",
                    text,
                    [explain()].into_iter().chain(show()).collect(),
                )
            }
            ProtectionNotice::PerhapsWithdrawn => said(
                WARNING,
                format!("{whose} {key} may have been withdrawn"),
                format!(
                    "Somebody {first} allowed to withdraw it seems to have done so. Their key isn't on this computer, so my-mail can't \
                     check it: it may be true, or made up. Until then this signature doesn't count. Ask {first}, by phone and not by \
                     answering."
                ),
                [button(Act::AddKey, "Add a key from a file…")]
                    .into_iter()
                    .chain(show())
                    .collect(),
            ),
            ProtectionNotice::Withdrawn { since, is_retired } => said(
                WARNING,
                format!("{whose} {key} was withdrawn"),
                self.withdrawn(*since, *is_retired),
                show().into_iter().collect(),
            ),
            ProtectionNotice::Unlock { is_wrong, .. } => NoticeFace {
                icon: "lock",
                title: "Unlock your key to read this".to_owned(),
                asks: true,
                problem: if *is_wrong {
                    WRONG_PASSPHRASE.to_owned()
                } else {
                    String::new()
                },
                ..NoticeFace::default()
            },
            ProtectionNotice::KeyringLocked => said(
                ("lock", Tone::Plain),
                "Unlock your keyring to read this",
                if self.around.is_still_locked {
                    "Still locked. The message stays closed until you unlock the keyring."
                } else {
                    "Your system's keyring keeps the passphrase of your key, and it is locked."
                },
                vec![button(Act::UnlockKeyring, "Unlock…")],
            ),
            ProtectionNotice::KeyringMissing => said(
                INFO,
                "This message can't be opened now",
                "The passphrase of your key is in your system's keyring, and none is running. Start GNOME Keyring, KWallet or KeePassXC.",
                vec![button(Act::UnlockKeyring, "Try again")],
            ),
            ProtectionNotice::PassphraseGone => said(
                WARNING,
                "Your key can't be unlocked",
                "Its passphrase is no longer in your system's keyring. Bring the key in again, from its backup or from another program \
                 that has it. Without one of them its messages stay closed.",
                vec![bring_in()],
            ),
            ProtectionNotice::NoKey | ProtectionNotice::KeyUnreadable => said(
                INFO,
                "This message can't be read here",
                "It was encrypted for a key that isn't on this computer. If you used encryption on another computer or in another \
                 program, bring the key here from its backup.",
                vec![bring_in(), self.ask_again()],
            ),
            ProtectionNotice::PartElsewhere => said(
                INFO,
                "This message can't be read here",
                "It was encrypted for a part of your key that is kept somewhere else, perhaps on a smart card. Read it in the program \
                 that has that part, or bring in the whole key.",
                vec![bring_in()],
            ),
            ProtectionNotice::WhichKey { choices, tried } => self.which_key(choices, tried),
            ProtectionNotice::Damaged => said(
                WARNING,
                "",
                "The message is damaged and can't be opened.",
                vec![button(Act::Save, "Save as file…"), self.ask_again()],
            ),
            ProtectionNotice::CannotOpen(why) => self.cannot_open(*why),
        }
    }

    fn cannot_open(&self, why: CannotOpen) -> NoticeFace {
        let first = &self.sender.first;
        let title = "This message can't be opened";
        let ask = self.ask_again();
        let save = || button(Act::Save, "Save as file…");
        match why {
            CannotOpen::NoIntegrity => said(
                WARNING,
                title,
                format!(
                    "It was encrypted in an old way that doesn't show whether somebody changed it. Opening it could give its text away. \
                     Ask {first} to send it in a newer way."
                ),
                vec![ask],
            ),
            CannotOpen::SharedPassphrase => said(
                INFO,
                title,
                format!(
                    "It was encrypted with a passphrase, and my-mail opens only what is encrypted for your key. Ask {first} to use your key."
                ),
                vec![ask],
            ),
            CannotOpen::OnlyGnuPg => said(
                INFO,
                title,
                format!(
                    "It was made in a way only GnuPG reads. Save it as a file and open it there, or ask {first} to send it in another way."
                ),
                vec![save(), ask],
            ),
            CannotOpen::Unsupported => said(
                INFO,
                title,
                format!(
                    "It was encrypted in a way my-mail doesn't know. Open it in the program that {first} suggests, or ask for it in \
                     another way."
                ),
                vec![save(), ask],
            ),
            CannotOpen::TooLarge => said(
                INFO,
                title,
                format!(
                    "It is too large for my-mail to open safely. Ask {first} to send it in parts."
                ),
                vec![save(), ask],
            ),
            CannotOpen::TooDeep => said(
                WARNING,
                title,
                "It is encrypted many times over, one inside the other. Ordinary mail isn't made like that, so be careful with it.",
                Vec::new(),
            ),
            CannotOpen::NotHere => said(
                WARNING,
                "This message can't be opened now",
                "Encryption doesn't work on this computer. The message itself is unchanged.",
                vec![
                    button(Act::TryAgain, "Try again"),
                    button(Act::Settings, "Encryption settings…"),
                ],
            ),
        }
    }

    fn which_key(
        &self,
        choices: &[KeyChoice],
        tried: &[my_mail_core::keys::OwnKeyId],
    ) -> NoticeFace {
        let is_tried = |choice: &KeyChoice| tried.contains(&choice.key);
        let next = choices.iter().position(|choice| !is_tried(choice));
        let text = match next {
            Some(_) if tried.is_empty() => {
                "This message doesn't say which of your keys it is for. Which one should my-mail try?"
            }
            Some(_) => "It didn't open with this key. It may be for another one, or damaged.",
            None => "None of these keys opened it. It may be damaged.",
        };
        let mut faces: Vec<ChoiceFace> = choices
            .iter()
            .map(|choice| self.choice(choice, is_tried(choice)))
            .collect();
        for at in 0..faces.len() {
            let is_like = |(other, face): (usize, &ChoiceFace)| {
                other != at && (&face.name, &face.note) == (&faces[at].name, &faces[at].note)
            };
            if faces.iter().enumerate().any(is_like) {
                faces[at].groups = last_groups(&choices[at].fingerprint);
            }
        }
        let buttons = match next {
            Some(_) => Vec::new(),
            None => vec![button(Act::BringIn, "Bring in a key…")],
        };
        NoticeFace {
            choices: faces,
            chosen: next.unwrap_or(0),
            ..said(("key", Tone::Plain), "", text, buttons)
        }
    }

    fn choice(&self, choice: &KeyChoice, is_tried: bool) -> ChoiceFace {
        let address = choice.address.as_deref().map(clean).unwrap_or_default();
        let mut accounts = self.around.accounts.iter();
        let key = address_key(&address);
        let account = accounts.find(|(_, its)| address_key(its) == key);
        let name = account.map_or_else(
            || address.clone(),
            |(name, _)| format!("{} · {address}", clean(name)),
        );
        let calendar = self.around.calendar;
        let mut note = match (choice.is_used, choice.made, choice.until) {
            (true, Some(made), _) => format!("Made on {}", day(calendar, made)),
            (false, _, Some(until)) => format!("Older key, until {}", day(calendar, until)),
            (false, ..) => "Older key".to_owned(),
            (true, None, _) => String::new(),
        };
        if is_tried {
            note = if note.is_empty() {
                "Tried".to_owned()
            } else {
                format!("{note} · Tried")
            };
        }
        ChoiceFace {
            name,
            note,
            groups: String::new(),
        }
    }

    fn frame(&self, frame: &ProtectedFrame) -> FrameFace {
        let heading = match &frame.state {
            FrameState::Text(_) if !frame.is_signed => "Encrypted part · not signed",
            _ => "Encrypted part",
        };
        let (quotes, links) = match &frame.state {
            FrameState::Text(body) => (body.quotes.clone(), body.links.clone()),
            _ => Default::default(),
        };
        let (text, button, notice) = match &frame.state {
            FrameState::Asks => (String::new(), Some(button(Act::OpenPart, "Open it")), None),
            FrameState::Text(body) => (body.text.clone(), None, None),
            FrameState::Closed(notice) => {
                let notice = NoticeFace {
                    title: match notice {
                        // It is all that says what the field is for.
                        ProtectionNotice::Unlock { .. } => {
                            "Unlock your key to read this".to_owned()
                        }
                        _ => String::new(),
                    },
                    ..self.notice(notice)
                };
                (String::new(), None, Some(notice))
            }
        };
        FrameFace {
            part: frame.part.clone(),
            heading,
            text,
            quotes,
            links,
            button,
            notice,
        }
    }
}

const NOT_COMPARED: &str = "Nobody has compared this key yet.";
pub(crate) const WRONG_PASSPHRASE: &str = "That isn't the passphrase of this key.";
const INFO: (&str, Tone) = ("info", Tone::Plain);
const WARNING: (&str, Tone) = ("warning", Tone::Warning);
const NEGATIVE: (&str, Tone) = ("warning", Tone::Negative);

fn said(
    (icon, tone): (&'static str, Tone),
    title: impl Into<String>,
    text: impl Into<String>,
    buttons: Vec<Button>,
) -> NoticeFace {
    NoticeFace {
        icon,
        tone,
        title: title.into(),
        text: text.into(),
        buttons,
        ..NoticeFace::default()
    }
}

fn line(icon: &'static str, text: impl Into<String>) -> Line {
    Line {
        icon,
        tone: Tone::Plain,
        text: text.into(),
        button: None,
    }
}

fn warning(text: String) -> Line {
    Line {
        tone: Tone::Warning,
        ..line("warning", text)
    }
}

fn not_checked(why: NotKnown) -> Line {
    let text = match why {
        NotKnown::TooWeak => "It was signed in an old way that can be forged today.",
        NotKnown::NotSupported => "It was signed in a way my-mail doesn't know.",
        NotKnown::Damaged => "The signature is damaged.",
        NotKnown::TooLarge => "The message is too large for my-mail to check its signature.",
        NotKnown::NotHere => {
            "Encryption doesn't work on this computer, and without it no signature can be checked."
        }
    };
    let settings = button(Act::Settings, "Encryption settings…");
    Line {
        button: (why == NotKnown::NotHere).then_some(settings),
        ..warning(format!("{text}{NOT_COUNTED}"))
    }
}

/// "Example Ltd's".
fn whose(name: &str) -> String {
    format!("{name}'s")
}

fn seconds(time: Timestamp) -> i64 {
    time.unix_millis().div_euclid(1000)
}

/// The last two groups of a fingerprint.
fn last_groups(fingerprint: &str) -> String {
    let groups = super::keys_text::groups(fingerprint);
    let all: Vec<String> = groups.into_iter().flatten().collect();
    all[all.len().saturating_sub(2)..].join(" ")
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().map(char::to_uppercase);
    first.into_iter().flatten().chain(letters).collect()
}

fn small(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(char::to_lowercase);
    first.into_iter().flatten().chain(letters).collect()
}

#[cfg(test)]
#[path = "protection_text_tests.rs"]
mod tests;
