use my_mail_core::keys::{DamagedFile, Easy, FileTrouble, LeftOut};
use my_mail_core::writing::DraftId;
use my_mail_core::{AccountKind, AccountSummary, Timestamp};

use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, calendar};
use super::*;

const DAY: i64 = 24 * 60 * 60;
/// 3 December 2026.
const MADE: i64 = 1_796_256_000;
const GOOD: &str = "otter lamp quarry violin";

struct Desk {
    view: KeysView,
    club: AccountSummary,
    page: KeysPage,
    calendar: Calendar,
    /// The number of what was sent last: the answer has it too.
    asked: KeysTask,
}

fn number(number: u8) -> OwnKeyId {
    OwnKeyId::from_bytes([number; 16])
}

fn facts(address: &str) -> KeyFacts {
    KeyFacts {
        kind: KeyKind::OpenPgp,
        fingerprint: "7C4109AED2F855B3E6102B9D84CAF13760DEA952".into(),
        names: Vec::new(),
        addresses: vec![address.parse().expect("an address")],
        issuer: None,
        made: MADE,
        until: Some(MADE + 731 * DAY),
        said: Some(MADE),
        signs: true,
        encrypts: true,
        is_withdrawn: false,
        can_be_renewed: true,
        missing: Vec::new(),
    }
}

fn own(key: u8, account: &AccountSummary) -> KeyRow {
    KeyRow {
        key: number(key),
        accounts: vec![account.id],
        facts: Some(facts(&account.address)),
        state: KeyState::Good,
        is_made_here: true,
        goes_along: true,
        is_published: false,
        added_at: Timestamp::from_unix_millis(MADE * 1000),
        backed_up_at: None,
    }
}

impl Desk {
    fn new() -> Self {
        let club = account(AccountKind::Personal, "alex@example.net");
        let mut desk = Self {
            view: KeysView::default(),
            club: club.clone(),
            page: KeysPage {
                keys: Vec::new(),
                asks: AskPassphrase::Never,
                damaged_files: Vec::new(),
                people: 0,
                problem: None,
            },
            calendar: calendar(NOW),
            asked: KeysTask::next(),
        };
        desk.hear(&Event::Accounts(vec![club]));
        desk.show();
        desk
    }

    /// With a key of the account.
    fn with_key() -> Self {
        let mut desk = Self::new();
        desk.page.keys = vec![own(1, &desk.club)];
        desk.show();
        desk
    }

    fn hear(&mut self, event: &Event) {
        self.view.apply(event);
    }

    fn show(&mut self) {
        self.hear(&Event::Keys(KeysEvent::Page(self.page.clone())));
    }

    fn done(&mut self, done: KeysDone) {
        self.answer(self.asked, done);
    }

    fn answer(&mut self, task: KeysTask, done: KeysDone) {
        self.hear(&Event::Keys(KeysEvent::Done { task, done }));
    }

    fn fails(&mut self, what: KeysWork, why: KeyTrouble) {
        self.hear(&Event::Keys(KeysEvent::NotDone {
            task: self.asked,
            what,
            why,
        }));
    }

    fn face(&self) -> Face {
        self.view.face(&self.calendar)
    }

    fn step(&self) -> &'static str {
        self.face().step
    }

    /// The one command for keys that was sent.
    fn sent(&mut self) -> KeysCommand {
        let mut effects = self.view.take_effects();
        assert_eq!(effects.len(), 1, "{effects:?}");
        match effects.remove(0) {
            Effect::Send(Command::Keys(task, command)) => {
                self.asked = task;
                command
            }
            other => panic!("no command for keys: {other:?}"),
        }
    }

    fn nothing_sent(&mut self) {
        assert_eq!(self.view.take_effects(), []);
    }

    /// What was said in a toast.
    fn told(&mut self) -> (String, bool) {
        let mut effects = self.view.take_effects();
        assert_eq!(effects.len(), 1, "{effects:?}");
        match effects.remove(0) {
            Effect::Tell(notice) => (notice.text, notice.error),
            other @ Effect::Send(_) => panic!("no toast: {other:?}"),
        }
    }

    /// The file chooser was asked for this; it answers.
    fn choose(&mut self, chosen: Chosen) -> FileChoice {
        let mut effects = self.view.take_effects();
        assert_eq!(effects.len(), 1, "{effects:?}");
        let Effect::Send(Command::ChooseFile {
            request, choice, ..
        }) = effects.remove(0)
        else {
            panic!("no file chooser");
        };
        self.hear(&Event::FileChosen { request, chosen });
        choice
    }

    fn act(&mut self) {
        self.view.act(0, ParentWindow::default());
    }

    fn type_passphrase(&mut self, words: &str, again: &str) -> bool {
        self.view
            .take_passphrase(words, again, ParentWindow::default())
    }

    /// Up to the question for the password of a chosen file.
    fn choose_key_file(&mut self) {
        self.view.choose_file(ParentWindow::default());
        let choice = self.choose(Chosen::Path("/usb/alex.p12".into()));
        assert_eq!(choice, FileChoice::Key { own: true });
    }

    fn manage(&mut self) {
        self.act();
        assert_eq!(self.step(), "manage");
    }

    /// As if everything before this step had been done.
    /// "Remove…": the question opens, and how many messages need the key is asked beside it.
    fn asks_to_remove(&mut self) {
        self.view.ask_to_remove();
        self.counts();
    }

    fn counts(&mut self) {
        let key = number(1);
        assert_eq!(self.sent(), KeysCommand::CountMessages { key });
    }

    fn counted(&mut self, task: KeysTask, messages: u32) {
        self.hear(&Event::Keys(KeysEvent::Counted { task, messages }));
    }

    fn open_at(&mut self, step: Step) {
        self.view.piece.turn(Some(step));
    }

    fn line(&self, id: &str) -> Line {
        let lines = self.face().lines;
        let found = lines.iter().find(|line| line.id == id);
        found
            .cloned()
            .unwrap_or_else(|| panic!("{id} in {lines:?}"))
    }
}

#[test]
fn the_first_key_goes_from_its_limits_to_its_backup() {
    let mut desk = Desk::new();
    let row = &desk.face().rows[0];
    assert_eq!((row.icon, row.action), ("minus", "Set up…"));
    assert_eq!(
        row.text,
        "No key yet: encrypted mail can't be written or read"
    );
    desk.act();
    assert_eq!(desk.step(), "limits");
    desk.view.go_on_from_limits();
    assert_eq!(desk.step(), "start");
    desk.nothing_sent();
    desk.view.begin(true, ParentWindow::default());
    let KeysCommand::Make {
        account,
        passphrase: None,
    } = desk.sent()
    else {
        panic!("a key is made")
    };
    assert_eq!(account, desk.club.id);
    let face = desk.face();
    assert!(face.busy);
    assert_eq!(face.busy_text, "Making your key…");
    // Twice pressed, once made.
    desk.view.begin(true, ParentWindow::default());
    desk.nothing_sent();
    desk.done(KeysDone::Made {
        account: desk.club.id,
        key: number(1),
    });
    desk.page.keys = vec![own(1, &desk.club)];
    desk.show();
    let face = desk.face();
    assert_eq!(face.step, "backup");
    assert!(face.first_key && !face.busy);
    assert_eq!(
        face.message,
        "Your key is ready. Save it now, on something other than this computer."
    );
    // Easy, and then two that differ.
    assert!(!desk.type_passphrase("123456789012", "123456789012"));
    assert!(desk.face().passphrase_problem.starts_with("A plain run"));
    desk.view.passphrase_changes("1234567890123 and more words");
    assert_eq!(desk.face().passphrase_problem, "");
    assert!(!desk.type_passphrase(GOOD, "otter lamp"));
    desk.nothing_sent();
    assert!(desk.type_passphrase(GOOD, GOOD));
    let choice = desk.choose(Chosen::Path("/usb/alex-key.asc".into()));
    assert!(matches!(choice, FileChoice::SaveAs(name) if name.as_str().ends_with("key.asc")));
    let KeysCommand::BackUp { key, to, .. } = desk.sent() else {
        panic!("a backup")
    };
    assert_eq!((key, to), (number(1), PathBuf::from("/usb/alex-key.asc")));
    desk.done(KeysDone::BackedUp(number(1)));
    let face = desk.face();
    assert_eq!(face.step, "ready");
    assert!(face.title.ends_with("can use encryption"), "{}", face.title);
    assert_eq!(face.file_name, "Backup saved as alex-key.asc");
    assert!(face.can_publish && face.send_along);
    desk.view.set_send_along(false);
    let along = desk.sent();
    assert!(matches!(
        along,
        KeysCommand::SendAlong {
            goes_along: false,
            ..
        }
    ));
    desk.view.finish(true);
    assert!(matches!(desk.sent(), KeysCommand::Publish { .. }));
    assert_eq!(desk.step(), "");
    desk.done(KeysDone::Published {
        key: number(1),
        is_asked: true,
    });
    let asked = "Check your mail: keys.openpgp.org asks you to confirm alex@example.net.";
    assert_eq!(desk.told(), (asked.to_owned(), false));
    desk.done(KeysDone::Published {
        key: number(1),
        is_asked: false,
    });
    desk.nothing_sent();
}

#[test]
fn nothing_is_put_on_the_public_list_unless_it_is_ticked() {
    let mut desk = Desk::with_key();
    desk.open_at(Step::Ready {
        keys: vec![number(1)],
        saved_as: String::new(),
        left_out: Vec::new(),
    });
    desk.view.finish(false);
    desk.nothing_sent();
}

#[test]
fn a_key_that_could_not_be_made_says_so_where_it_was_asked() {
    let mut desk = Desk::new();
    desk.act();
    desk.view.go_on_from_limits();
    desk.view.begin(true, ParentWindow::default());
    let _ = desk.sent();
    desk.fails(KeysWork::Make(desk.club.id), KeyTrouble::DiskFull);
    let face = desk.face();
    assert_eq!(
        (face.step, face.problem.as_str()),
        ("start", "The disk is full.")
    );
    assert!(!face.busy);
    // Closed meanwhile: a toast.
    desk.view.begin(true, ParentWindow::default());
    let _ = desk.sent();
    desk.view.close();
    desk.fails(KeysWork::Make(desk.club.id), KeyTrouble::DiskFull);
    assert_eq!(desk.told(), ("The disk is full.".to_owned(), true));
    assert_eq!(desk.step(), "");
}

#[test]
fn who_is_asked_chooses_a_passphrase_first() {
    let mut desk = Desk::new();
    desk.page.asks = AskPassphrase::EveryTime;
    desk.show();
    desk.act();
    desk.view.go_on_from_limits();
    desk.view.begin(true, ParentWindow::default());
    assert_eq!(desk.step(), "passphrase");
    desk.nothing_sent();
    assert!(desk.type_passphrase(GOOD, GOOD));
    let made = desk.sent();
    assert!(matches!(
        made,
        KeysCommand::Make {
            passphrase: Some(_),
            ..
        }
    ));
    // The same before a file is chosen, and once only.
    desk.view.close();
    desk.view.choose_file(ParentWindow::default());
    assert_eq!(desk.step(), "passphrase");
    assert!(desk.type_passphrase(GOOD, GOOD));
    let _ = desk.choose(Chosen::Path("/usb/alex.asc".into()));
    let brought = desk.sent();
    assert!(matches!(
        brought,
        KeysCommand::BringIn {
            passphrase: Some(_),
            ..
        }
    ));
}

#[test]
fn a_file_is_asked_for_its_password_only_when_it_has_one() {
    let mut desk = Desk::new();
    desk.choose_key_file();
    let brought = desk.sent();
    assert!(matches!(
        brought,
        KeysCommand::BringIn {
            passphrase: None,
            ..
        }
    ));
    let face = desk.face();
    assert_eq!(face.title, "Bring in a certificate");
    assert_eq!(face.file_name, "alex.p12");
    assert_eq!(face.file_note, "Certificate with its key");
    assert!(face.busy && !face.needs_password);
    // The first "no" is only a question.
    desk.fails(KeysWork::BringIn, KeyTrouble::WrongPassphrase);
    let face = desk.face();
    assert!(face.needs_password);
    assert_eq!(face.passphrase_problem, "");
    desk.view.open_file("wrong");
    let _ = desk.sent();
    desk.fails(KeysWork::BringIn, KeyTrouble::WrongPassphrase);
    let face = desk.face();
    assert!(face.needs_password);
    assert_eq!(
        face.passphrase_problem,
        "That isn't the password of this file."
    );
    desk.view.open_file("right");
    let _ = desk.sent();
    desk.page.keys = vec![own(1, &desk.club)];
    desk.done(KeysDone::BroughtIn {
        keys: vec![number(1)],
        before: Vec::new(),
        not_taken: vec![KeyTrouble::KeptElsewhere],
        left_out: vec![LeftOut::Part(16)],
    });
    desk.show();
    let face = desk.face();
    assert_eq!(face.step, "ready");
    assert!(face.title.ends_with("can use encryption"));
    assert_eq!(face.file_name, "", "no backup was made");
    let names: Vec<_> = face.lines.iter().map(|line| line.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Your key is here, without one of its parts",
            "1 key was left out"
        ]
    );
}

#[test]
fn a_file_that_cannot_be_used_says_why_and_another_can_be_chosen() {
    let mut desk = Desk::new();
    desk.choose_key_file();
    let _ = desk.sent();
    desk.fails(KeysWork::BringIn, KeyTrouble::OnlyPublic);
    let face = desk.face();
    assert!(!face.needs_password);
    assert_eq!(face.problem, "This file has no key in it.");
    // The other one is chosen, or not: then this one stays.
    desk.view.choose_file(ParentWindow::default());
    let _ = desk.choose(Chosen::Cancelled);
    assert_eq!(desk.face().problem, "This file has no key in it.");
    desk.choose_key_file();
    let _ = desk.sent();
    assert_eq!(desk.face().problem, "");
    // While this one is opened no other is chosen, or its answer would come for the wrong file.
    desk.view.choose_file(ParentWindow::default());
    desk.nothing_sent();
    desk.fails(KeysWork::BringIn, KeyTrouble::BadFile);
    desk.view.choose_file(ParentWindow::default());
    let _ = desk.choose(Chosen::Failed);
    assert_eq!(desk.told().0, "Couldn't open the file chooser.");
}

#[test]
fn an_answer_of_the_file_chooser_that_is_not_ours_is_left_alone() {
    let mut desk = Desk::new();
    desk.view.choose_file(ParentWindow::default());
    let _ = desk.view.take_effects();
    desk.hear(&Event::FileChosen {
        request: 7,
        chosen: Chosen::Path("/usb/other".into()),
    });
    desk.nothing_sent();
}

#[test]
fn a_key_is_managed_line_by_line() {
    let mut desk = Desk::with_key();
    let row = &desk.face().rows[0];
    assert_eq!((row.icon, row.action), ("key", "Manage"));
    assert_eq!(row.text, "Your own key, made on 3 December 2026");
    desk.manage();
    assert_eq!(desk.line("made").text, "3 December 2026");
    assert_eq!(desk.line("backup").action, "Save the backup…");
    assert!(
        desk.line("backup")
            .text
            .starts_with("There is no backup of your key for ")
    );
    assert_eq!(
        desk.line("ends").text,
        "3 December 2028. my-mail renews it before."
    );
    desk.view.press("made", ParentWindow::default());
    let made = desk.line("made");
    assert_eq!((made.groups.len(), made.spoken.len()), (2, 2));
    desk.view.press("made", ParentWindow::default());
    assert_eq!(desk.line("made").groups.len(), 0);
    desk.view.press("ends", ParentWindow::default());
    assert_eq!(desk.sent(), KeysCommand::Renew { key: number(1) });
    assert!(desk.face().busy);
    // Nothing else is begun meanwhile.
    desk.view.press("backup", ParentWindow::default());
    assert_eq!(desk.step(), "manage");
    desk.done(KeysDone::Renewed(number(1)));
    assert_eq!(desk.step(), "manage");
    // Saved, it can be saved again.
    desk.page.keys[0].backed_up_at = Some(Timestamp::from_unix_millis(MADE * 1000));
    desk.show();
    assert_eq!(desk.line("backup").text, "Saved on 3 December 2026");
    assert_eq!(desk.line("backup").action, "Save again…");
    desk.view.press("backup", ParentWindow::default());
    assert_eq!(desk.step(), "backup");
    assert!(!desk.face().first_key);
    desk.view.later();
    assert_eq!(desk.step(), "manage");
}

#[test]
fn older_keys_and_missing_parts_are_shown() {
    let mut desk = Desk::with_key();
    let mut old = own(2, &desk.club);
    old.accounts = Vec::new();
    desk.page.keys.insert(0, old);
    let facts = desk.page.keys[1].facts.as_mut().expect("facts");
    facts.can_be_renewed = false;
    facts.encrypts = false;
    facts.missing = vec![16];
    desk.show();
    let face = desk.face();
    assert_eq!(face.rows.len(), 1, "an older key has no row of its own");
    assert_eq!(
        face.rows[0].warning,
        "Key without the part for reading mail"
    );
    desk.manage();
    assert_eq!(desk.line("ends").action, "");
    assert!(
        desk.line("ends")
            .text
            .contains("This key can't be renewed or withdrawn here")
    );
    assert_eq!(
        desk.line("part").name,
        "Not all mail for this key can be read here"
    );
    assert_eq!(desk.line("older").text, "1, for reading old mail");
    desk.view.press("older", ParentWindow::default());
    let older = desk.line("old-0");
    assert_eq!(older.name, "Older key, until 3 December 2028");
    desk.view.press(&older.id, ParentWindow::default());
    assert_eq!(desk.face().title, "Older key");
    desk.view.press("no such line", ParentWindow::default());
    assert_eq!(desk.face().title, "Older key");
}

#[test]
fn a_certificate_says_who_it_is_from_and_when_it_ended() {
    let mut desk = Desk::with_key();
    let facts = desk.page.keys[0].facts.as_mut().expect("facts");
    facts.kind = KeyKind::Smime;
    facts.issuer = Some(DisplayName::new("Example Ltd"));
    facts.fingerprint = String::new();
    facts.can_be_renewed = false;
    desk.show();
    let row = &desk.face().rows[0];
    assert_eq!(row.icon, "lock");
    assert_eq!(
        row.text,
        "Certificate from Example Ltd, until 3 December 2028"
    );
    desk.manage();
    assert!(desk.face().title.starts_with("Certificate for "));
    assert_eq!(desk.line("made").action, "", "there are no groups to show");
    assert_eq!(desk.line("ends").text, "3 December 2028");
    let facts = desk.page.keys[0].facts.as_mut().expect("facts");
    facts.until = Some(MADE);
    desk.show();
    let row = &desk.face().rows[0];
    assert_eq!(
        (row.warning.as_str(), row.text.as_str()),
        ("Ended on 3 December", "")
    );
}

#[test]
fn removing_asks_and_offers_a_backup() {
    let mut desk = Desk::with_key();
    desk.manage();
    desk.asks_to_remove();
    let face = desk.face();
    assert_eq!(face.step, "remove");
    assert!(face.title.starts_with("Remove the key for ") && face.title.ends_with('?'));
    assert!(
        face.notice
            .starts_with("There is no backup of your key for ")
    );
    desk.nothing_sent();
    desk.view.save_first();
    assert_eq!(desk.step(), "backup");
    assert!(desk.type_passphrase(GOOD, GOOD));
    let _ = desk.choose(Chosen::Path("/usb/key.asc".into()));
    let _ = desk.sent();
    desk.done(KeysDone::BackedUp(number(1)));
    // The question is another one, so it is counted again.
    desk.counts();
    desk.page.keys[0].backed_up_at = Some(Timestamp::from_unix_millis(MADE * 1000));
    desk.show();
    let face = desk.face();
    assert_eq!(face.step, "remove");
    assert_eq!(
        face.notice,
        "A backup was saved on 3 December. my-mail can't see whether you still have it."
    );
    desk.view.remove();
    assert_eq!(desk.sent(), removal(&[]));
    desk.fails(KeysWork::Remove(number(1)), KeyTrouble::Damaged);
    assert_eq!(
        desk.face().problem,
        "my-mail couldn't read its data on this computer."
    );
    desk.view.remove();
    let _ = desk.sent();
    desk.page.keys.clear();
    desk.show();
    desk.done(KeysDone::Removed(number(1)));
    assert_eq!(desk.step(), "");
}

/// The question is there at once and doesn't wait for the number. Without one it says what is true anyway.
#[test]
fn the_question_says_how_many_messages_need_the_key_once_that_is_known() {
    const WITHOUT: &str = "Without its backup, encrypted mail stays closed, for my-mail too.";
    let mut desk = Desk::with_key();
    desk.manage();
    desk.asks_to_remove();
    let first = desk.asked;
    let before = desk.face();
    assert_eq!(before.message, WITHOUT);
    // An answer to somebody else's question.
    desk.counted(KeysTask::next(), 5);
    assert_eq!(desk.face(), before);
    desk.counted(first, 214);
    let face = desk.face();
    assert_eq!(
        face.message,
        "At least 214 encrypted messages can be read only with this key. There may be more that you haven't opened here. Without it they \
         stay closed, on this computer and everywhere else."
    );
    // Nothing else of the question moves: the keyboard stays where it is.
    assert_eq!(
        face,
        Face {
            message: face.message.clone(),
            ..before
        }
    );

    // Asked once more, the last answer isn't taken for the new one, and one that comes too late neither.
    desk.view.close();
    desk.manage();
    desk.asks_to_remove();
    assert_eq!(desk.face().message, WITHOUT);
    desk.counted(first, 214);
    assert_eq!(desk.face().message, WITHOUT);
    // It is no work the question waits for, and comes while the key is being removed too.
    let second = desk.asked;
    desk.view.remove();
    assert_eq!(desk.sent(), removal(&[]));
    desk.counted(second, 0);
    let face = desk.face();
    assert!(face.busy);
    assert_eq!(
        face.message,
        "my-mail found no message that needs this key, but there may be some that you haven't opened here."
    );
    desk.done(KeysDone::Removed(number(1)));
    desk.counted(second, 1);
    assert_eq!(desk.step(), "");
}

fn drafts(ids: &[i64]) -> BTreeSet<DraftId> {
    let ids = ids.iter().copied();
    ids.map(|id| DraftId::from_raw(id).unwrap()).collect()
}

fn needed_by(ids: &[i64]) -> KeyTrouble {
    KeyTrouble::NeededByDrafts(drafts(ids))
}

fn removal(with_drafts: &[i64]) -> KeysCommand {
    KeysCommand::Remove {
        key: number(1),
        with_drafts: drafts(with_drafts),
    }
}

/// Drafts would be lost with it: it is asked with their number, and asked again when another one needs it by then.
#[test]
fn a_key_that_drafts_need_is_removed_only_with_those_the_user_was_asked_about() {
    let mut desk = Desk::with_key();
    desk.manage();
    desk.asks_to_remove();
    desk.view.remove();
    assert_eq!(desk.sent(), removal(&[]));
    desk.fails(KeysWork::Remove(number(1)), needed_by(&[4]));
    let face = desk.face();
    assert_eq!(
        (face.step, &face.title[..], &face.message[..]),
        (
            "remove-anyway",
            "Remove this key?",
            "A draft or message waiting to be sent is encrypted for this key alone. Without it nobody can open it again, not even you."
        )
    );
    assert!(!face.busy && face.problem.is_empty());
    desk.nothing_sent();
    let asked = face.piece;

    desk.view.remove();
    assert_eq!(desk.sent(), removal(&[4]));
    assert!(desk.face().busy);
    // Not twice.
    desk.view.remove();
    desk.nothing_sent();
    desk.fails(KeysWork::Remove(number(1)), needed_by(&[5, 6]));
    let face = desk.face();
    assert_eq!(face.step, "remove-anyway");
    assert_eq!(
        face.message,
        "2 drafts and messages waiting to be sent are encrypted for this key alone. Without it nobody can open them again, not even you."
    );
    assert!(face.piece != asked, "it is another question");
    desk.nothing_sent();

    // As many, and another one among them: the words are the same, and it is asked all the same.
    desk.view.remove();
    assert_eq!(desk.sent(), removal(&[5, 6]));
    desk.fails(KeysWork::Remove(number(1)), needed_by(&[6, 7]));
    assert_eq!(
        (desk.step(), desk.face().message),
        ("remove-anyway", face.message)
    );
    assert_ne!(desk.face().piece, face.piece);
    desk.nothing_sent();

    // Something else went wrong: it is said here, and can be tried again.
    desk.view.remove();
    assert_eq!(desk.sent(), removal(&[6, 7]));
    desk.fails(KeysWork::Remove(number(1)), KeyTrouble::DiskFull);
    let face = desk.face();
    assert_eq!(
        (face.step, &face.problem[..]),
        ("remove-anyway", "The disk is full.")
    );
    desk.view.remove();
    assert_eq!(desk.sent(), removal(&[6, 7]));
    desk.page.keys.clear();
    desk.show();
    desk.done(KeysDone::Removed(number(1)));
    assert_eq!(desk.step(), "");
}

/// "Cancel" keeps the key, and nobody is asked who closed the dialog before the answer.
#[test]
fn a_key_that_drafts_need_stays_when_the_dialog_is_closed() {
    let mut desk = Desk::with_key();
    desk.manage();
    desk.asks_to_remove();
    desk.view.remove();
    let _ = desk.sent();
    desk.fails(KeysWork::Remove(number(1)), needed_by(&[5, 6]));
    desk.view.close();
    assert_eq!(desk.step(), "");
    desk.nothing_sent();
    // From the beginning, no number is agreed to.
    desk.manage();
    desk.asks_to_remove();
    desk.view.remove();
    assert_eq!(desk.sent(), removal(&[]));
    desk.view.close();
    desk.fails(KeysWork::Remove(number(1)), needed_by(&[5, 6]));
    assert_eq!(desk.step(), "");
    assert_eq!(
        desk.told(),
        ("The key can't be removed yet.".to_owned(), true)
    );
    // Another my-mail removed it: there is nothing to ask any more.
    desk.open_at(Step::RemoveAnyway {
        key: number(1),
        lost: drafts(&[5, 6]),
    });
    desk.page.keys.clear();
    desk.show();
    assert_eq!(desk.step(), "");
}

#[test]
fn a_locked_key_is_unlocked_and_what_waited_goes_on() {
    let mut desk = Desk::with_key();
    desk.page.asks = AskPassphrase::EveryTime;
    desk.show();
    desk.manage();
    desk.view.press("ends", ParentWindow::default());
    let _ = desk.sent();
    desk.fails(KeysWork::Renew(number(1)), KeyTrouble::Ask);
    assert_eq!(desk.step(), "unlock");
    desk.view.unlock("wrong", false);
    let asked = desk.sent();
    assert!(matches!(
        asked,
        KeysCommand::Unlock {
            until_closed: false,
            ..
        }
    ));
    assert_eq!(desk.face().busy_text, "Unlocking…");
    desk.fails(KeysWork::Unlock(number(1)), KeyTrouble::WrongPassphrase);
    assert_eq!(
        desk.face().problem,
        "That isn't the passphrase of this key."
    );
    desk.view.unlock(GOOD, true);
    let _ = desk.sent();
    desk.done(KeysDone::Unlocked(number(1)));
    assert_eq!(desk.sent(), KeysCommand::Renew { key: number(1) });
    assert_eq!(desk.step(), "manage");
    desk.done(KeysDone::Renewed(number(1)));
    // A backup, too: to the same file.
    desk.view.press("backup", ParentWindow::default());
    assert!(desk.type_passphrase(GOOD, GOOD));
    let _ = desk.choose(Chosen::Path("/usb/key.asc".into()));
    let first = desk.sent();
    desk.fails(KeysWork::BackUp(number(1)), KeyTrouble::Ask);
    assert_eq!(desk.step(), "unlock");
    desk.view.unlock(GOOD, false);
    let _ = desk.sent();
    desk.done(KeysDone::Unlocked(number(1)));
    assert_eq!(desk.sent(), first);
}

#[test]
fn a_backup_that_could_not_be_saved_says_why() {
    let mut desk = Desk::with_key();
    for (why, problem, at_field) in [
        (
            KeyTrouble::DiskFull,
            "The backup couldn't be saved: the disk is full.",
            false,
        ),
        (
            KeyTrouble::File(FileTrouble::NotAllowed),
            "The backup couldn't be saved.",
            false,
        ),
        (
            KeyTrouble::Easy(Easy::Own),
            "Your own address or name",
            true,
        ),
    ] {
        desk.manage();
        desk.view.press("backup", ParentWindow::default());
        assert!(desk.type_passphrase(GOOD, GOOD));
        let _ = desk.choose(Chosen::Path("/usb/key.asc".into()));
        let _ = desk.sent();
        desk.fails(KeysWork::BackUp(number(1)), why);
        let face = desk.face();
        let said = if at_field {
            face.passphrase_problem
        } else {
            face.problem
        };
        assert!(said.starts_with(problem), "{said}");
    }
}

#[test]
fn when_it_is_asked_needs_a_passphrase_only_from_never_on() {
    let mut desk = Desk::with_key();
    desk.view.set_ask_when(0);
    desk.view.set_ask_when(9);
    desk.nothing_sent();
    desk.view.set_ask_when(3);
    assert_eq!(desk.step(), "passphrase");
    assert!(desk.type_passphrase(GOOD, GOOD));
    let asked = desk.sent();
    assert!(matches!(
        asked,
        KeysCommand::AskWhen {
            passphrase: Some(_),
            ..
        }
    ));
    // One of the keys is locked: it is asked for, and the setting is tried again with the same words.
    let left = vec![(number(1), KeyTrouble::Ask)];
    desk.done(KeysDone::Asks {
        asks: AskPassphrase::EveryTime,
        left,
    });
    assert_eq!(desk.step(), "unlock");
    desk.view.unlock(GOOD, false);
    let _ = desk.sent();
    desk.done(KeysDone::Unlocked(number(1)));
    assert_eq!(desk.sent(), asked);
    desk.done(KeysDone::Asks {
        asks: AskPassphrase::EveryTime,
        left: Vec::new(),
    });
    assert_eq!(desk.step(), "");
    // From one time to another nothing is asked.
    desk.page.asks = AskPassphrase::EveryTime;
    desk.show();
    assert_eq!(desk.face().ask_when, 3);
    desk.view.set_ask_when(1);
    let asked = desk.sent();
    assert!(matches!(
        asked,
        KeysCommand::AskWhen {
            passphrase: None,
            ..
        }
    ));
    desk.fails(KeysWork::AskWhen, KeyTrouble::KeyringMissing);
    assert!(desk.told().0.contains("none is running"));
}

#[test]
fn a_page_without_encryption_says_so() {
    let mut desk = Desk::with_key();
    desk.page.problem = Some(KeyTrouble::NotHere("seccomp: ENOSYS".into()));
    desk.show();
    let face = desk.face();
    assert!(!face.can_work);
    assert!(face.failure.contains("Your keys are still here."));
    assert_eq!(face.failure_details, "seccomp: ENOSYS");
    desk.page.problem = Some(KeyTrouble::Damaged);
    desk.show();
    let face = desk.face();
    assert_eq!(
        face.failure,
        "my-mail couldn't read its data on this computer."
    );
    assert_eq!(face.failure_details, "");
}

#[test]
fn a_key_whose_passphrase_is_gone_is_brought_in_again() {
    let mut desk = Desk::with_key();
    desk.page.keys[0].state = KeyState::PassphraseGone;
    desk.show();
    let row = desk.face().rows.remove(0);
    assert_eq!(row.action, "Bring in a key…");
    assert!(row.warning.ends_with("no longer in your system's keyring."));
    desk.act();
    assert_eq!(
        desk.choose(Chosen::Cancelled),
        FileChoice::Key { own: true }
    );
}

#[test]
fn a_key_another_my_mail_removed_closes_its_step() {
    let mut desk = Desk::with_key();
    desk.manage();
    desk.page.keys.clear();
    desk.show();
    assert_eq!(desk.step(), "");
    // Rows that don't exist do nothing.
    desk.view.act(7, ParentWindow::default());
    assert_eq!(desk.step(), "");
}

#[test]
fn a_key_of_no_account_has_a_row_by_its_address() {
    let mut desk = Desk::with_key();
    let mut other = own(2, &desk.club);
    other.accounts = Vec::new();
    other.facts = Some(facts("old@example.org"));
    desk.page.keys.push(other);
    desk.show();
    let rows = desk.face().rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (rows[1].name.as_str(), rows[1].address.as_str()),
        ("old@example.org", "")
    );
}

#[test]
fn a_key_is_the_accounts_however_the_address_is_written() {
    for (address, rows) in [
        ("alex@xn--mnchen-3ya.example", 1),
        ("alex@munchen.example", 2),
    ] {
        let mut desk = Desk::with_key();
        let mut key = own(2, &desk.club);
        desk.club.address = "Alex@m\u{fc}nchen.example".to_owned();
        let club = desk.club.clone();
        desk.hear(&Event::Accounts(vec![club]));
        key.accounts = Vec::new();
        key.facts = Some(facts(address));
        desk.page.keys = vec![key];
        desk.show();
        assert_eq!(desk.face().rows.len(), rows, "{address}");
    }
}

#[test]
fn the_bar_over_the_list_leads_to_its_step() {
    let mut desk = Desk::with_key();
    let account = Some(desk.club.id);
    let no_backup = KeyReminder::NoBackup {
        key: number(1),
        account,
    };
    let (text, action, waits) = reminder_words(no_backup, &desk.view.data, &desk.calendar);
    assert!(text.starts_with("There is no backup of your key for "));
    assert_eq!((action, waits), ("Save the backup…", true));
    desk.view
        .act_on_reminder(no_backup, ParentWindow::default());
    assert_eq!(desk.sent(), KeysCommand::Open);
    assert_eq!(desk.step(), "backup");
    desk.view.later();
    assert_eq!(desk.step(), "");
    let ends = |kind, can_be_renewed, days: i64| KeyReminder::Ends {
        key: number(1),
        account,
        until: calendar_seconds(&calendar(NOW)) + days * DAY,
        kind,
        can_be_renewed,
    };
    let words = |desk: &Desk, reminder| reminder_words(reminder, &desk.view.data, &desk.calendar);
    let (text, action, waits) = words(&desk, ends(KeyKind::Smime, false, 30));
    assert!(text.contains(" ends in 30 days. Ask your company for a new one."));
    assert_eq!((action, waits), ("Bring in a certificate…", false));
    assert!(
        words(&desk, ends(KeyKind::Smime, false, 1))
            .0
            .contains("ends in 1 day.")
    );
    assert!(
        words(&desk, ends(KeyKind::Smime, false, -3))
            .0
            .contains("ended on 14 December.")
    );
    let (text, action, _) = words(&desk, ends(KeyKind::OpenPgp, true, 5));
    assert!(text.ends_with(" ends in 5 days."), "{text}");
    assert_eq!(action, "Change");
    let renewed = ends(KeyKind::OpenPgp, true, 5);
    desk.view.act_on_reminder(renewed, ParentWindow::default());
    assert_eq!(desk.view.take_effects().len(), 2, "opened and renewed");
    let (text, action, _) = words(&desk, ends(KeyKind::OpenPgp, false, 5));
    assert!(text.starts_with("This key can't be renewed or withdrawn here"));
    assert_eq!(action, "Bring in a key…");
}

/// Up to a key that is being made.
fn make(desk: &mut Desk) -> KeysTask {
    desk.act();
    desk.view.go_on_from_limits();
    desk.view.begin(true, ParentWindow::default());
    assert!(matches!(desk.sent(), KeysCommand::Make { .. }));
    desk.asked
}

/// Up to a backup that is being written.
fn back_up(desk: &mut Desk, key: u8, from: From, file: &str) -> KeysTask {
    desk.open_at(Step::Backup {
        key: number(key),
        from,
    });
    assert!(desk.type_passphrase(GOOD, GOOD));
    let _ = desk.choose(Chosen::Path(file.into()));
    assert!(matches!(desk.sent(), KeysCommand::BackUp { .. }));
    desk.asked
}

/// Whether a passphrase is anywhere in it. What was sent is gone from it.
fn holds_a_secret(view: &KeysView) -> bool {
    view.piece.holds_a_secret()
}

#[test]
fn a_key_that_is_being_made_is_not_made_twice() {
    let mut desk = Desk::new();
    let made = make(&mut desk);
    desk.view.close();
    assert_eq!(desk.step(), "");
    // "Set up…" again: the same key, still on its way.
    desk.act();
    let face = desk.face();
    assert_eq!((face.step, face.busy_text), ("start", "Making your key…"));
    desk.view.begin(true, ParentWindow::default());
    desk.nothing_sent();
    let account = desk.club.id;
    let key = number(1);
    desk.answer(made, KeysDone::Made { account, key });
    assert_eq!(desk.step(), "backup");
    assert!(desk.face().first_key);
    desk.nothing_sent();
}

#[test]
fn a_key_made_after_its_dialog_was_closed_is_told_with_its_backup() {
    let mut desk = Desk::new();
    let made = make(&mut desk);
    desk.view.close();
    let account = desk.club.id;
    let key = number(1);
    desk.answer(made, KeysDone::Made { account, key });
    let ready = "Your key is ready. Save it now, on something other than this computer.";
    assert_eq!(desk.told(), (ready.to_owned(), false));
    assert_eq!(desk.step(), "", "no dialog comes over the mail");
    // Its account can have another key made from now on, if this one is removed.
    let again = make(&mut desk);
    assert_ne!(again, made);
}

#[test]
fn a_key_made_after_its_dialog_was_closed_offers_its_backup_on_the_page() {
    let mut desk = Desk::new();
    let _ = desk.view.take_effects();
    desk.view.open();
    let sent = desk.view.take_effects();
    assert!(
        matches!(
            &sent[..],
            [
                Effect::Send(Command::Keys(_, KeysCommand::Open)),
                Effect::Send(Command::Search(SearchCommand::QueryInsideEncrypted)),
            ]
        ),
        "{sent:?}"
    );
    let made = make(&mut desk);
    desk.view.close();
    let account = desk.club.id;
    let key = number(1);
    desk.answer(made, KeysDone::Made { account, key });
    let face = desk.face();
    assert_eq!(face.step, "backup");
    assert!(face.first_key && face.message.starts_with("Your key is ready."));
    desk.nothing_sent();
}

#[test]
fn a_key_that_could_not_be_made_can_be_made_again() {
    let mut desk = Desk::new();
    let made = make(&mut desk);
    desk.view.close();
    desk.fails(KeysWork::Make(desk.club.id), KeyTrouble::DiskFull);
    assert_eq!(desk.told(), ("The disk is full.".to_owned(), true));
    assert_ne!(make(&mut desk), made);
}

#[test]
fn an_answer_for_a_closed_dialog_changes_no_other() {
    let mut desk = Desk::with_key();
    let mut second = own(2, &desk.club);
    second.accounts.clear();
    desk.page.keys.push(second);
    desk.show();
    let first = back_up(&mut desk, 1, From::Manage, "/usb/one.asc");
    desk.view.close();
    let other = back_up(&mut desk, 2, From::FirstKey, "/usb/two.asc");
    let before = desk.face();
    assert!(before.busy);
    desk.answer(first, KeysDone::BackedUp(number(1)));
    assert_eq!(desk.face(), before);
    // Nor does the same key's: only the number counts.
    desk.answer(first, KeysDone::BackedUp(number(2)));
    assert_eq!(desk.face(), before);
    // One that failed is told, and not in this dialog.
    desk.asked = first;
    desk.fails(KeysWork::BackUp(number(1)), KeyTrouble::DiskFull);
    let why = "The backup couldn't be saved: the disk is full.";
    assert_eq!(desk.told(), (why.to_owned(), true));
    assert_eq!(desk.face(), before);
    desk.answer(other, KeysDone::BackedUp(number(2)));
    assert_eq!(desk.face().file_name, "Backup saved as two.asc");
}

#[test]
fn every_kind_of_late_answer_leaves_the_open_dialog_alone() {
    let key = number(1);
    let account = Desk::new().club.id;
    let asks = AskPassphrase::EveryTime;
    let late = [
        KeysDone::Made { account, key },
        KeysDone::BroughtIn {
            keys: vec![key],
            before: Vec::new(),
            not_taken: Vec::new(),
            left_out: Vec::new(),
        },
        KeysDone::BroughtIn {
            keys: Vec::new(),
            before: Vec::new(),
            not_taken: vec![KeyTrouble::KeptElsewhere],
            left_out: Vec::new(),
        },
        KeysDone::BackedUp(key),
        KeysDone::Unlocked(key),
        KeysDone::Asks {
            asks,
            left: vec![(key, KeyTrouble::Ask)],
        },
        KeysDone::Renewed(key),
        KeysDone::Removed(key),
    ];
    for done in late {
        let mut desk = Desk::with_key();
        desk.manage();
        desk.asks_to_remove();
        desk.view.remove();
        let _ = desk.sent();
        let before = desk.face();
        desk.answer(KeysTask::next(), done.clone());
        assert_eq!(desk.face(), before, "{done:?}");
        assert!(desk.view.piece.work().is_some(), "{done:?}");
    }
    for what in [
        KeysWork::Make(account),
        KeysWork::BringIn,
        KeysWork::BackUp(key),
        KeysWork::Unlock(key),
        KeysWork::AskWhen,
        KeysWork::Renew(key),
        KeysWork::Remove(key),
    ] {
        for why in [
            KeyTrouble::Ask,
            KeyTrouble::DiskFull,
            KeyTrouble::WrongPassphrase,
        ] {
            let mut desk = Desk::with_key();
            desk.manage();
            desk.asks_to_remove();
            desk.view.remove();
            let _ = desk.sent();
            let before = desk.face();
            desk.asked = KeysTask::next();
            desk.fails(what, why);
            assert_eq!(desk.face(), before, "{what:?}");
            // It is said all the same.
            assert!(desk.told().1, "{what:?}");
        }
    }
}

#[test]
fn a_backups_passphrase_goes_on_every_way_out() {
    let started = || {
        let mut desk = Desk::with_key();
        back_up(&mut desk, 1, From::Manage, "/usb/one.asc");
        assert!(holds_a_secret(&desk.view));
        desk
    };
    let mut closed = started();
    closed.view.close();
    assert!(!holds_a_secret(&closed.view));
    let mut saved = started();
    saved.done(KeysDone::BackedUp(number(1)));
    assert!(!holds_a_secret(&saved.view));
    let mut failed = started();
    failed.fails(KeysWork::BackUp(number(1)), KeyTrouble::DiskFull);
    assert!(!holds_a_secret(&failed.view));
    // The key is locked: it waits, and goes with the question.
    let mut locked = started();
    locked.fails(KeysWork::BackUp(number(1)), KeyTrouble::Ask);
    assert_eq!(locked.step(), "unlock");
    assert!(holds_a_secret(&locked.view));
    locked.view.close();
    assert!(!holds_a_secret(&locked.view));
    let mut removed = started();
    removed.hear(&Event::Accounts(Vec::new()));
    assert_eq!(removed.step(), "");
    assert!(!holds_a_secret(&removed.view));
    // The core's page about it can come first.
    let mut removed = started();
    removed.page.keys[0].accounts.clear();
    removed.show();
    assert_eq!(removed.step(), "");
    assert!(!holds_a_secret(&removed.view));
    // Closed while the file chooser is open.
    let mut choosing = Desk::with_key();
    choosing.manage();
    choosing.view.press("backup", ParentWindow::default());
    assert!(choosing.type_passphrase(GOOD, GOOD));
    assert!(holds_a_secret(&choosing.view));
    choosing.view.close();
    assert!(!holds_a_secret(&choosing.view));
    let mut thought_better = Desk::with_key();
    thought_better.manage();
    thought_better.view.press("backup", ParentWindow::default());
    assert!(thought_better.type_passphrase(GOOD, GOOD));
    let _ = thought_better.choose(Chosen::Cancelled);
    assert!(!holds_a_secret(&thought_better.view));
}

#[test]
fn the_passphrase_for_a_key_from_a_file_goes_on_every_way_out() {
    let started = || {
        let mut desk = Desk::new();
        desk.page.asks = AskPassphrase::EveryTime;
        desk.show();
        desk.view.choose_file(ParentWindow::default());
        assert!(desk.type_passphrase(GOOD, GOOD));
        assert!(holds_a_secret(&desk.view));
        desk
    };
    for chosen in [Chosen::Cancelled, Chosen::Failed, Chosen::Files(Vec::new())] {
        let mut desk = started();
        let _ = desk.choose(chosen);
        assert!(!holds_a_secret(&desk.view));
    }
    let opened = || {
        let mut desk = started();
        let _ = desk.choose(Chosen::Path("/usb/alex.asc".into()));
        let _ = desk.sent();
        desk
    };
    let mut taken = opened();
    taken.done(KeysDone::BroughtIn {
        keys: vec![number(1)],
        before: Vec::new(),
        not_taken: Vec::new(),
        left_out: Vec::new(),
    });
    assert!(!holds_a_secret(&taken.view));
    let mut refused = opened();
    refused.fails(KeysWork::BringIn, KeyTrouble::BadFile);
    assert!(!holds_a_secret(&refused.view));
    // A password of the file that is wrong is asked for again, and what the key gets here is still known.
    let mut asked = opened();
    asked.fails(KeysWork::BringIn, KeyTrouble::WrongPassphrase);
    assert!(holds_a_secret(&asked.view));
    asked.view.close();
    assert!(!holds_a_secret(&asked.view));
    let mut removed = opened();
    removed.hear(&Event::Accounts(Vec::new()));
    assert!(!holds_a_secret(&removed.view));
}

#[test]
fn the_passphrase_of_the_setting_goes_on_every_way_out() {
    let started = || {
        let mut desk = Desk::with_key();
        desk.view.set_ask_when(3);
        assert!(desk.type_passphrase(GOOD, GOOD));
        let _ = desk.sent();
        assert!(holds_a_secret(&desk.view));
        desk
    };
    let answer = |left| KeysDone::Asks {
        asks: AskPassphrase::EveryTime,
        left,
    };
    let mut done = started();
    done.done(answer(Vec::new()));
    assert!(!holds_a_secret(&done.view));
    let mut failed = started();
    failed.fails(KeysWork::AskWhen, KeyTrouble::DiskFull);
    assert!(!holds_a_secret(&failed.view));
    let mut closed = started();
    closed.view.close();
    assert!(!holds_a_secret(&closed.view));
    // Closed, a key that couldn't follow opens no question over whatever is open now.
    closed.done(answer(vec![(number(1), KeyTrouble::Ask)]));
    assert_eq!(closed.step(), "");
    assert_eq!(closed.told().0, "To encrypt, unlock your key.");
}

type WayOut = (&'static str, fn(&mut Desk));

/// Everything that takes the user out of the dialog that is open, or over to another.
fn ways_out() -> Vec<WayOut> {
    vec![
        ("Later", |desk| desk.view.later()),
        ("Esc", |desk| desk.view.close()),
        ("Settings is closed", |desk| desk.view.leave()),
        ("another dialog", |desk| {
            let again = KeyReminder::NoBackup {
                key: number(1),
                account: Some(desk.club.id),
            };
            desk.view.act_on_reminder(again, ParentWindow::default());
        }),
        ("a row", |desk| desk.act()),
        ("the setting", |desk| desk.view.set_ask_when(1)),
        ("its account is removed", |desk| {
            desk.hear(&Event::Accounts(Vec::new()));
        }),
        ("it writes for nobody any more", |desk| {
            desk.page.keys[0].accounts.clear();
            desk.show();
        }),
    ]
}

/// The number of the file chooser that is open.
fn chooser(desk: &mut Desk) -> u64 {
    let effects = desk.view.take_effects();
    let found = effects.iter().find_map(|effect| match effect {
        Effect::Send(Command::ChooseFile { request, .. }) => Some(*request),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("no file chooser: {effects:?}"))
}

/// Its answer comes now, and is nobody's any more.
fn comes_too_late(desk: &mut Desk, request: u64, way: &str) {
    let _ = desk.view.take_effects();
    let before = desk.face();
    desk.hear(&Event::FileChosen {
        request,
        chosen: Chosen::Path("/usb/late.asc".into()),
    });
    assert_eq!(desk.face(), before, "{way}");
    assert_eq!(desk.view.take_effects(), [], "{way}");
}

#[test]
fn whoever_leaves_a_backup_leaves_its_passphrase_and_its_chooser() {
    for (way, goes) in ways_out() {
        for from in [From::FirstKey, From::Manage, From::Remove, From::Reminder] {
            let mut desk = Desk::with_key();
            desk.open_at(Step::Backup {
                key: number(1),
                from,
            });
            assert!(desk.type_passphrase(GOOD, GOOD));
            let request = chooser(&mut desk);
            assert!(holds_a_secret(&desk.view));
            goes(&mut desk);
            assert!(!holds_a_secret(&desk.view), "{way}, {from:?}");
            if way == "Later" && matches!(from, From::Remove) {
                // The question before it is removed is there again.
                desk.counts();
            }
            comes_too_late(&mut desk, request, way);
        }
    }
}

#[test]
fn whoever_leaves_the_passphrase_for_a_file_leaves_its_chooser_too() {
    for (way, goes) in ways_out() {
        if way == "Later" || way == "it writes for nobody any more" {
            // There is no such button, and the key isn't known yet.
            continue;
        }
        let mut desk = Desk::with_key();
        desk.page.asks = AskPassphrase::EveryTime;
        desk.show();
        desk.view.choose_file(ParentWindow::default());
        assert!(desk.type_passphrase(GOOD, GOOD));
        let request = chooser(&mut desk);
        assert!(holds_a_secret(&desk.view));
        goes(&mut desk);
        assert!(!holds_a_secret(&desk.view), "{way}");
        comes_too_late(&mut desk, request, way);
    }
}

#[test]
fn a_chooser_without_a_dialog_is_over_with_the_next_piece_of_work() {
    for (way, goes) in ways_out() {
        if way == "Later" || way == "it writes for nobody any more" {
            continue;
        }
        let mut desk = Desk::with_key();
        desk.view.choose_file(ParentWindow::default());
        let request = chooser(&mut desk);
        goes(&mut desk);
        comes_too_late(&mut desk, request, way);
    }
}

#[test]
fn a_late_file_does_not_come_over_a_key_that_is_removed_or_renewed() {
    let started = || {
        let mut desk = Desk::with_key();
        let facts = desk.page.keys[0].facts.as_mut().expect("facts");
        facts.missing = vec![16];
        facts.encrypts = false;
        desk.show();
        desk.manage();
        desk.view.press("part", ParentWindow::default());
        let request = chooser(&mut desk);
        (desk, request)
    };
    let (mut asked, request) = started();
    asked.asks_to_remove();
    comes_too_late(&mut asked, request, "asked");
    let (mut removed, request) = started();
    removed.asks_to_remove();
    removed.view.remove();
    comes_too_late(&mut removed, request, "removing");
    assert!(removed.face().busy);
    let (mut renewed, request) = started();
    renewed.view.press("ends", ParentWindow::default());
    comes_too_late(&mut renewed, request, "renewing");
    assert!(renewed.face().busy);
    // Nothing else is begun while the core works on it.
    renewed.view.choose_file(ParentWindow::default());
    renewed.nothing_sent();
}

/// The number the fields for passphrases empty themselves by.
#[test]
fn whatever_was_typed_has_done_its_duty_when_the_work_changes() {
    let mut desk = Desk::new();
    let mut last = desk.face().piece;
    let mut is_new = |desk: &Desk, what: &str| {
        let now = desk.face().piece;
        assert_ne!(std::mem::replace(&mut last, now), now, "{what}");
    };
    desk.choose_key_file();
    is_new(&desk, "a file");
    let _ = desk.sent();
    desk.fails(KeysWork::BringIn, KeyTrouble::WrongPassphrase);
    let asks = desk.face().piece;
    let turns = desk.face().turns;
    desk.view.open_file("wrong");
    is_new(&desk, "its password was used");
    assert_ne!(asks, desk.face().piece);
    assert_eq!(turns, desk.face().turns, "the step is the same one");
    let _ = desk.sent();
    desk.fails(KeysWork::BringIn, KeyTrouble::WrongPassphrase);
    desk.choose_key_file();
    is_new(&desk, "another file");
    assert_ne!(turns, desk.face().turns, "a step of its own");
    let _ = desk.sent();
    desk.view.close();
    is_new(&desk, "closed");

    let mut desk = Desk::with_key();
    let mut second = own(2, &desk.club);
    second.accounts.clear();
    desk.page.keys.push(second);
    desk.show();
    let unlock = |key| Step::Unlock {
        key: number(key),
        then: Then::Renew,
    };
    desk.open_at(unlock(1));
    let one = desk.face().piece;
    desk.view.unlock(GOOD, false);
    let used = desk.face().piece;
    assert_ne!(one, used);
    let _ = desk.sent();
    desk.fails(KeysWork::Unlock(number(1)), KeyTrouble::WrongPassphrase);
    desk.open_at(unlock(2));
    assert_ne!(used, desk.face().piece, "another key");

    // A chooser that was cancelled used nothing: what was typed is still good for the next press.
    desk.open_at(Step::Backup {
        key: number(1),
        from: From::Manage,
    });
    let typed = desk.face().piece;
    assert!(desk.type_passphrase(GOOD, GOOD));
    let _ = desk.choose(Chosen::Cancelled);
    assert_eq!(desk.face().piece, typed);
    assert!(desk.type_passphrase(GOOD, GOOD));
    let _ = desk.choose(Chosen::Path("/usb/one.asc".into()));
    assert_ne!(desk.face().piece, typed);
}

/// From a message that no key here can open, and whatever was open in Settings is over.
#[test]
fn a_key_is_brought_in_from_a_message() {
    let mut desk = Desk::with_key();
    desk.open_at(Step::managed(number(1)));
    desk.view.bring_in_from_a_message(ParentWindow::default());
    assert_eq!(desk.step(), "", "the file comes first");
    let effects = desk.view.take_effects();
    let [
        Effect::Send(Command::Keys(_, KeysCommand::Open)),
        Effect::Send(Command::ChooseFile {
            request,
            choice: FileChoice::Key { own: true },
            ..
        }),
    ] = &effects[..]
    else {
        panic!("{effects:?}");
    };
    desk.hear(&Event::FileChosen {
        request: *request,
        chosen: Chosen::Path("/usb/key.asc".into()),
    });
    assert_eq!(desk.step(), "file");
    assert!(matches!(desk.sent(), KeysCommand::BringIn { .. }));
}

#[test]
fn a_dialog_of_an_account_that_is_here_stays() {
    let mut desk = Desk::with_key();
    let other = account(AccountKind::Personal, "else@example.net");
    desk.manage();
    desk.hear(&Event::Accounts(vec![desk.club.clone(), other]));
    assert_eq!(desk.step(), "manage");
    let club = desk.club.clone();
    desk.open_at(Step::Start(Some(club.id)));
    desk.hear(&Event::Accounts(vec![club]));
    assert_eq!(desk.step(), "start");
    desk.hear(&Event::Accounts(Vec::new()));
    assert_eq!(desk.step(), "");
}

#[test]
fn an_issuer_is_one_plain_line() {
    let mut desk = Desk::with_key();
    let facts = desk.page.keys[0].facts.as_mut().expect("facts");
    facts.kind = KeyKind::Smime;
    facts.issuer = Some(DisplayName::new("Good\u{202E}dtL\nYour keys were stolen"));
    desk.show();
    let row = desk.face().rows.remove(0).text;
    assert!(
        row.starts_with("Certificate from GooddtL Your keys were stolen, until"),
        "{row}"
    );
    desk.manage();
    assert_eq!(
        desk.face().message,
        "Certificate from GooddtL Your keys were stolen"
    );
}

#[test]
fn the_page_says_how_many_people_have_a_key_here() {
    let mut desk = Desk::with_key();
    assert_eq!(KeysView::default().face(&calendar(NOW)).people, "");
    for (count, words) in [(0, "Nobody yet"), (1, "1 person"), (6, "6 people")] {
        desk.page.people = count;
        desk.show();
        assert_eq!(desk.face().people, words);
    }
}

/// Damaged files with these numbers.
fn files(numbers: &[u8]) -> Vec<DamagedFile> {
    let file = |number: &u8| DamagedFile {
        name: format!("keys.damaged-{number}.db"),
        size: 8192,
        changed_at: None,
        print: Some([*number; 32]),
    };
    numbers.iter().map(file).collect()
}

/// What is agreed to is what the question was about, and a question about something else is another one.
#[test]
fn a_damaged_file_that_is_another_by_now_is_asked_about_anew() {
    let mut repaired = files(&[1]);
    repaired[0].print = Some([9; 32]);
    for (now, title) in [
        (repaired, "Delete the damaged file?"),
        (files(&[1, 2]), "Delete the 2 damaged files?"),
        (files(&[2]), "Delete the damaged file?"),
    ] {
        let mut desk = Desk::with_key();
        desk.page.damaged_files = files(&[1]);
        desk.show();
        desk.view.ask_to_delete_damaged();
        let asked = desk.face().piece;
        // The same ones: the same question.
        desk.show();
        assert_eq!(desk.face().piece, asked);
        desk.page.damaged_files = now.clone();
        desk.show();
        let face = desk.face();
        assert_eq!((face.step, &face.title[..]), ("damaged", title));
        assert_ne!(face.piece, asked, "it is asked anew");

        // The answer goes out before the page tells of another one, and comes back after it.
        desk.page.damaged_files = files(&[1]);
        desk.show();
        desk.view.delete_damaged();
        let first = KeysCommand::DeleteDamaged { files: files(&[1]) };
        assert_eq!(desk.sent(), first);
        desk.page.damaged_files = now.clone();
        desk.show();
        assert!(desk.face().busy);
        let asked = desk.face().piece;
        desk.fails(KeysWork::DeleteDamaged, KeyTrouble::Changed);
        let face = desk.face();
        assert_ne!(face.piece, asked);
        assert_eq!((&face.title[..], face.busy), (title, false));
        assert_eq!(face.problem, "Try again in a moment.");
        desk.view.delete_damaged();
        let anew = KeysCommand::DeleteDamaged { files: now };
        assert_eq!(desk.sent(), anew);
    }
}

#[test]
fn a_damaged_file_is_deleted_only_after_the_question() {
    let mut desk = Desk::with_key();
    assert_eq!(desk.face().damaged_files, 0);
    desk.view.ask_to_delete_damaged();
    assert_eq!(desk.step(), "", "there is none");
    desk.view.delete_damaged();
    desk.nothing_sent();

    desk.page.damaged_files = files(&[1]);
    desk.show();
    assert_eq!(desk.face().damaged_files, 1);
    desk.view.ask_to_delete_damaged();
    let face = desk.face();
    assert_eq!(
        (face.step, &face.title[..]),
        ("damaged", "Delete the damaged file?")
    );
    assert_eq!(
        face.message,
        "If a key was only in this file, nobody can bring it back, and mail for it stays closed. Look first whether all your keys \
         are here."
    );
    desk.nothing_sent();
    desk.view.close();
    desk.view.delete_damaged();
    desk.nothing_sent();

    desk.view.ask_to_delete_damaged();
    desk.view.delete_damaged();
    assert_eq!(
        desk.sent(),
        KeysCommand::DeleteDamaged { files: files(&[1]) }
    );
    assert!(desk.face().busy);
    desk.view.delete_damaged();
    desk.nothing_sent();
    desk.fails(KeysWork::DeleteDamaged, KeyTrouble::Failed);
    let face = desk.face();
    assert_eq!((face.step, face.busy), ("damaged", false));
    assert_eq!(
        face.problem,
        "The damaged file couldn't be deleted. Another program may have it open. Try again."
    );
    desk.view.delete_damaged();
    assert_eq!(desk.face().problem, "");
    let _ = desk.sent();
    desk.done(KeysDone::DamagedDeleted);
    assert_eq!(desk.step(), "");
    desk.nothing_sent();
}

#[test]
fn several_damaged_files_are_named_and_a_new_one_is_asked_about() {
    let mut desk = Desk::with_key();
    desk.page.damaged_files = files(&[1]);
    desk.show();
    desk.view.ask_to_delete_damaged();
    desk.view.delete_damaged();
    let _ = desk.sent();
    // Another one was found meanwhile.
    desk.fails(KeysWork::DeleteDamaged, KeyTrouble::Changed);
    desk.page.damaged_files = files(&[1, 2]);
    desk.show();
    let face = desk.face();
    assert_eq!(face.title, "Delete the 2 damaged files?");
    assert!(
        face.message
            .starts_with("If a key was only in one of these files, ")
    );
    assert_eq!(face.problem, "Try again in a moment.");
    desk.view.delete_damaged();
    assert_eq!(
        desk.sent(),
        KeysCommand::DeleteDamaged {
            files: files(&[1, 2])
        }
    );
    desk.fails(KeysWork::DeleteDamaged, KeyTrouble::Failed);
    assert_eq!(
        desk.face().problem,
        "The damaged files couldn't be deleted. Another program may have one open. Try again."
    );
    // Another my-mail deleted them.
    desk.page.damaged_files = Vec::new();
    desk.show();
    assert_eq!(desk.step(), "");
}

#[test]
fn a_deletion_whose_dialog_was_closed_tells_only_a_failure() {
    let mut desk = Desk::with_key();
    desk.page.damaged_files = files(&[1]);
    desk.show();
    for done in [true, false] {
        desk.view.ask_to_delete_damaged();
        desk.view.delete_damaged();
        let _ = desk.sent();
        desk.view.close();
        if done {
            desk.done(KeysDone::DamagedDeleted);
            desk.nothing_sent();
        } else {
            desk.fails(KeysWork::DeleteDamaged, KeyTrouble::Failed);
            let (told, is_error) = desk.told();
            assert!(
                told.starts_with("The damaged file couldn't be deleted."),
                "{told}"
            );
            assert!(is_error);
        }
    }
}

#[test]
fn a_key_waits_with_its_removal_for_the_damaged_file() {
    const WHY: &str = "It may also be in a damaged file that my-mail keeps. Delete that file first, then remove the key.";
    let mut desk = Desk::with_key();
    desk.page.damaged_files = files(&[1]);
    desk.show();
    desk.manage();
    desk.view.ask_to_remove();
    let face = desk.face();
    assert_eq!(
        (face.step, &face.title[..]),
        ("blocked", "The key can't be removed yet")
    );
    assert_eq!(face.message, WHY);
    desk.view.remove();
    desk.nothing_sent();
    desk.page.damaged_files = files(&[1, 2]);
    desk.show();
    assert!(
        desk.face()
            .message
            .starts_with("It may also be in one of the damaged files")
    );

    // It is found only when the key is to go.
    desk.page.damaged_files = Vec::new();
    desk.show();
    desk.manage();
    desk.asks_to_remove();
    assert_eq!(desk.step(), "remove");
    desk.view.remove();
    let _ = desk.sent();
    desk.fails(KeysWork::Remove(number(1)), KeyTrouble::InDamagedFile);
    assert_eq!(desk.face().message, WHY);
    desk.nothing_sent();
    // Its dialog was closed: the toast says what it is about.
    desk.manage();
    desk.page.damaged_files = Vec::new();
    desk.show();
    desk.asks_to_remove();
    desk.view.remove();
    let _ = desk.sent();
    desk.view.close();
    desk.fails(KeysWork::Remove(number(1)), KeyTrouble::InDamagedFile);
    assert_eq!(
        desk.told().0,
        format!("The key can't be removed yet. {WHY}")
    );
    desk.open_at(Step::Blocked(number(1)));
    // A key that is gone needs no more words.
    desk.page.keys.clear();
    desk.show();
    assert_eq!(desk.step(), "");
}

#[test]
fn the_folder_of_a_damaged_file_is_shown_without_a_dialog() {
    let mut desk = Desk::with_key();
    desk.page.damaged_files = files(&[1]);
    desk.show();
    desk.view.show_damaged(ParentWindow::default());
    assert_eq!(
        desk.sent(),
        KeysCommand::ShowDamaged {
            window: ParentWindow::default()
        }
    );
    desk.done(KeysDone::DamagedShown);
    desk.nothing_sent();
    desk.fails(KeysWork::ShowDamaged, KeyTrouble::File(FileTrouble::Other));
    let (told, is_error) = desk.told();
    assert_eq!(
        (&told[..], is_error),
        ("This file couldn't be opened.", true)
    );
    assert_eq!(desk.step(), "");
}

#[test]
fn encrypted_mail_is_found_by_its_text_only_when_the_user_wants_it() {
    let mut desk = Desk::new();
    let _ = desk.view.take_effects();
    let says = |desk: &mut Desk, state| {
        desk.hear(&Event::Search(SearchEvent::InsideEncrypted(state)));
        desk.face().inside
    };
    let asks = |desk: &mut Desk, wanted: bool| {
        desk.view.find_inside(wanted);
        assert_eq!(
            desk.view.take_effects(),
            [Effect::Send(Command::Search(
                SearchCommand::FindInsideEncrypted(wanted)
            ))]
        );
        let shown = desk.face().inside;
        assert_eq!((shown.is_on, shown.is_ready), (wanted, false));
    };
    // Nothing can be switched before it is known how it stands.
    let shown = desk.face().inside;
    assert!(!shown.is_on && !shown.is_ready);
    desk.view.find_inside(true);
    desk.nothing_sent();

    let off = says(&mut desk, InsideEncrypted::Off);
    assert!(!off.is_on && off.is_ready && off.problem.is_empty());
    assert_eq!(
        off.text,
        "Off: search finds encrypted messages by sender, date and subject."
    );
    asks(&mut desk, true);
    // Pressed twice, it is asked once.
    desk.view.find_inside(false);
    desk.nothing_sent();
    let failed = says(&mut desk, InsideEncrypted::NotOn);
    assert!(!failed.is_on && failed.is_ready);
    assert_eq!(
        failed.problem,
        "Couldn't switch this on. The disk may be full. Try again."
    );

    asks(&mut desk, true);
    let on = says(&mut desk, InsideEncrypted::On);
    assert!(on.is_on && on.is_ready && on.problem.is_empty());
    assert_eq!(
        on.text,
        "On: it finds them by their words too. Whoever can open your files on this computer could then read them. Only messages you \
         have opened since then are found by their words. Switching it off deletes the kept text at once."
    );

    asks(&mut desk, false);
    let leaving = says(&mut desk, InsideEncrypted::Leaving);
    assert!(!leaving.is_on && !leaving.is_ready);
    assert_eq!(leaving.text, "Deleting the kept text…");
    let kept = says(&mut desk, InsideEncrypted::NotLeft);
    assert!(kept.is_on && kept.is_ready);
    assert!(
        kept.problem
            .starts_with("Not all of the kept text could be deleted")
    );
    asks(&mut desk, false);
    assert_eq!(says(&mut desk, InsideEncrypted::Off), off);
}
