//! The mailbox at Microsoft as a [`World`].

use std::time::Duration;

use my_mail_model::{AccountId, MessageId, ServerId};
use my_mail_store::{DraftFile, DraftRow};

use super::support::{Act, Bench, Fault, Graph, Mail, Record, Tokens};
use super::world::{Moment, World, Wrong};

/// What the requests of such a moment have in them.
const fn requests(what: Moment) -> &'static str {
    match what {
        Moment::Write => "PATCH",
        Moment::Make => "POST /messages",
        Moment::Send => "/send",
        Moment::Bin => "/move|/permanentDelete",
        Moment::Files => "/attachments",
        Moment::Upload => "POST /messages/*/attachments",
        Moment::Look => "GET /messages",
        Moment::TakeOut => "DELETE",
        Moment::Copy => "nothing of ours",
    }
}

const fn answer(how: Wrong) -> Fault {
    match how {
        Wrong::Lost => Fault::Lost,
        Wrong::NotDone => Fault::NotDone,
        Wrong::Late => Fault::Late,
        Wrong::Busy => Fault::Refused(429, "TooManyRequests"),
        Wrong::Conflict => Fault::Refused(409, "ErrorIrresolvableConflict"),
        Wrong::Refused => Fault::Refused(403, "ErrorAccessDenied"),
    }
}

impl World for Graph {
    const SAVES_PAST_STORE: bool = true;

    async fn open() -> (Self, Bench) {
        let bench = Bench::new().await;
        (bench.graph.clone(), bench)
    }

    fn mailbox(&self, owner: u8) -> Tokens {
        Tokens::of(owner)
    }

    async fn second_account(&self, bench: &Bench) -> AccountId {
        bench.second_account().await
    }

    async fn folders(&self, bench: &Bench) {
        bench.folders().await;
    }

    async fn known(
        &self,
        bench: &Bench,
        account: AccountId,
        id: &str,
        is_draft: bool,
    ) -> MessageId {
        let known = bench.known_of(account, id, true, |known| known.draft = is_draft);
        known.await
    }

    fn has(file: &DraftFile) -> bool {
        file.server_id.is_some()
    }

    fn was_made_for(&self, mail: &Mail, row: &DraftRow) -> bool {
        mail.key.as_deref() == Some(row.key.as_str())
    }

    /// It is the draft itself, sent.
    fn copy_of(&self, went: &Mail) -> Option<Mail> {
        self.mails().into_iter().find(|mail| mail.id == went.id)
    }

    /// What there is to say of these drafts is in the record.
    fn check(&self, _is_doubled: bool) {}

    fn put(&self, html: &str, files: &[(&str, &[u8])]) -> String {
        let id = "received";
        self.put(id, html, false, files);
        id.to_owned()
    }

    fn mails(&self) -> Vec<Mail> {
        self.mails()
    }

    fn drafts(&self) -> Vec<Mail> {
        self.drafts()
    }

    fn record(&self) -> Record {
        self.record()
    }

    fn log(&self) -> Vec<String> {
        self.asked()
    }

    fn act(&self, id: &str, act: Act, word: &str) {
        self.act(id, act, word);
    }

    fn act_around(&self, what: Moment, is_after: bool, act: Act, word: String) {
        self.act_around(requests(what), is_after, act, word);
    }

    fn fail(&self, what: Moment, how: Wrong) {
        self.fail(requests(what), answer(how));
    }

    fn fail_after(&self, first: Moment, what: Moment, how: Wrong) {
        self.fail_after(requests(first), requests(what), answer(how));
    }

    fn slow(&self, what: Moment, wait: Duration) {
        self.slow(requests(what), wait);
    }

    fn slow_draft(&self, id: &ServerId, wait: Duration) {
        self.slow(&format!("/messages/{}", id.as_str()), wait);
    }

    fn slow_no_more(&self) {
        self.slow("nothing", Duration::ZERO);
    }

    fn heal(&self) {
        self.heal();
    }
}
