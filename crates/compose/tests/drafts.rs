//! A message from "Reply" to the server and back: quotes, signatures, what changed, what is
//! checked.

// Test helpers outside `#[test]` functions fail by panicking, like the tests themselves.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use my_mail_compose::{
    AnswerKind, Attachment, AttachmentId, AttachmentWords, Blocker, Body, Changes, Draft,
    DraftSignature, Field, Fragment, MANY_PEOPLE, Mention, Original, OriginalBody, OwnAddresses,
    PictureSource, Quote, Recipient, RecipientList, Save, SavedBody, SavedState, Sender, SentAt,
    SignatureId, Warning, check, large_audience, new_content_id,
};
use my_mail_model::{
    AccountId, ClaimedAddress, Importance, MAX_RECIPIENTS, Mailbox, MessageId, SafeFileName,
    Subject, Timestamp,
};
use my_mail_sanitize::{Policy, sanitize};
use proptest::prelude::*;

fn mailbox(name: &str, address: &str) -> Mailbox {
    Mailbox {
        name: name.into(),
        address: ClaimedAddress::new(address),
    }
}

fn original(body: OriginalBody<'_>) -> Original<'_> {
    Original {
        from: Some(mailbox("Weber, Mara", "mara@example.com")),
        sender: None,
        reply_to: Vec::new(),
        to: vec![
            mailbox("", "me@example.com"),
            mailbox("Jonas", "jonas@example.com"),
        ],
        cc: Vec::new(),
        list_post: None,
        subject: Subject::new("RE: Plans <now>"),
        sent: Some(SentAt::new(
            Timestamp::from_unix_millis(1_797_231_480_000),
            180,
        )),
        message_id: Some("<m1@example.com>".parse().unwrap()),
        references: Vec::new(),
        body,
    }
}

fn me(address: &str) -> Sender {
    Sender {
        account: AccountId::random(),
        address: Recipient::new("Me", address.parse().unwrap()),
    }
}

fn recipients(text: &str) -> RecipientList {
    let mut list = RecipientList::new();
    list.add_text(text);
    list
}

fn signature(id: i64, text: &str) -> DraftSignature {
    DraftSignature::Kept {
        id: SignatureId(id),
        content: Fragment::from_text(text),
    }
}

fn reply(kind: AnswerKind) -> Draft {
    let original = original(OriginalBody::Text("one\n\n> two"));
    let own = OwnAddresses::new(me("me@example.com").address, Vec::new());
    let mut draft = Draft::answer(
        &original,
        MessageId::from_raw(7).unwrap(),
        kind,
        AccountId::random(),
        &own,
        signature(1, "Me\nExample Ltd"),
    );
    draft.written = Fragment::from_text("Yes.");
    draft.quote = Some(Quote::new(&original, kind));
    draft
}

fn mail_corpus() -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sanitize/tests/corpus/mail");
    let files = fs::read_dir(folder).unwrap();
    files
        .map(|file| {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read_to_string(path).unwrap())
        })
        .collect()
}

#[test]
fn a_reply_as_plain_text() {
    let draft = reply(AnswerKind::Reply);
    assert_eq!(draft.subject.as_str(), "Re: Plans <now>");
    assert_eq!(draft.to.entries()[0].label(), "Weber, Mara");
    let headers = &draft.answering.as_ref().unwrap().headers;
    assert_eq!(headers.references.len(), 1);
    assert_eq!(
        draft.body().text,
        "Yes.\n\n-- \nMe\nExample Ltd\n\n\
         On Mon, 14 Dec 2026 at 09:58, Weber, Mara wrote:\n> one\n>\n> > two"
    );
}

#[test]
fn a_forwarded_message_has_its_header() {
    let mut draft = reply(AnswerKind::Forward);
    assert!(draft.to.is_empty());
    draft.signature = DraftSignature::Removed;
    assert_eq!(
        draft.body().text,
        "Yes.\n\n---------- Forwarded message ----------\n\
         From: \"Weber, Mara\" <mara@example.com>\n\
         Sent: Mon, 14 Dec 2026 09:58 +0300\n\
         To: me@example.com; Jonas <jonas@example.com>\n\
         Subject: RE: Plans <now>\n\none\n\n> two"
    );
    assert!(
        draft
            .body()
            .html
            .contains("<b>Subject:</b> RE: Plans &lt;now&gt;")
    );
}

#[test]
fn the_line_above_a_quote_says_what_is_known() {
    let mut message = original(OriginalBody::Text("x"));
    let line = |message: &Original<'_>| {
        let quote = Quote::new(message, AnswerKind::Reply);
        quote.text().lines().next().unwrap().to_owned()
    };
    message.sent = None;
    assert_eq!(line(&message), "Weber, Mara wrote:");
    message.from = None;
    assert_eq!(line(&message), "Original message:");
    message.sent = Some(SentAt::new(Timestamp::from_unix_millis(0), 0));
    assert_eq!(line(&message), "On Thu, 1 Jan 1970 at 00:00:");
    message.sender = Some(mailbox("ceo@example.com", "x@evil.example"));
    assert_eq!(
        line(&message),
        "On Thu, 1 Jan 1970 at 00:00, x@evil.example wrote:"
    );
    message.sender = Some(mailbox("", "s@example.com"));
    assert_eq!(
        line(&message),
        "On Thu, 1 Jan 1970 at 00:00, s@example.com wrote:"
    );
}

#[test]
fn a_quoted_message_is_confined_and_harmless() {
    let html = "<html><head><style>p{color:red} body{margin:9px}</style></head>\
                <body class=\"x\" style=\"background:url(cid:bg)\"><p onclick=\"x()\">Hi \
                <img src=\"cid:logo@example.com\"><img src=\"https://example.com/a.png\" width=\"40\">\
                <img src=\"https://example.com/t.gif\" width=\"1\" height=\"1\"></p>\
                <table background=\"cid:logo2\"><tr><td>my-mail-cid:text</td></tr></table>\
                <script>x()</script></body></html>";
    let quote = Quote::new(&original(OriginalBody::Html(html)), AnswerKind::Reply);
    assert_eq!(
        quote.css(),
        ".mail-original p{color:red}.mail-original{margin:9px}"
    );
    assert!(quote.html().contains("<div class=\"mail-original x\""));
    for absent in [
        "script",
        "onclick",
        "t.gif",
        "my-mail-body",
        "url(\"my-mail",
    ] {
        assert!(!quote.html().contains(absent), "{absent}");
    }
    assert!(quote.html().contains("https://example.com/a.png"));
    assert!(quote.html().contains("<td>my-mail-cid:text</td>"));
    let parts = quote.pictures().iter().filter_map(|picture| match picture {
        PictureSource::Inline(id) => Some(id.as_str()),
        PictureSource::Remote(_) => None,
    });
    assert_eq!(
        parts.collect::<Vec<_>>(),
        ["logo@example.com", "bg", "logo2"]
    );
    assert!(!quote.is_cut());
}

#[test]
fn the_style_sheet_of_a_quote_is_small() {
    let html = "<style>p{color:red;background:url(https://example.com/a.png)}\
                .gone, p.here{margin:0} #gone{margin:0} td{margin:0} .x{background:url(cid:q)}\
                @media (max-width:9px){.gone{margin:0} .here{margin:0}}\
                @media (max-width:8px){.gone{margin:0}}</style>\
                <p class='here x'>Hi<b style='background:url(cid:own)'>x</b>";
    let quote = Quote::new(&original(OriginalBody::Html(html)), AnswerKind::Reply);
    assert_eq!(
        quote.css(),
        ".mail-original p{color:red}.mail-original p.here{margin:0}\
         @media (max-width: 9px){.mail-original .here, .mail-original.here{margin:0}}"
    );
    assert_eq!(quote.pictures(), [PictureSource::Inline("own".to_owned())]);
    // Gmail drops a style element that is longer than 8192 characters, and all after it.
    let (mut rules, mut used) = (String::new(), String::new());
    for n in 0..900 {
        write!(rules, ".c{n}{{color:red}}").unwrap();
        write!(used, "<i class=c{n}>x</i>").unwrap();
    }
    let html = format!("<style>{rules}</style>{used}");
    let quote = Quote::new(&original(OriginalBody::Html(&html)), AnswerKind::Reply);
    let body = Body::new(&Fragment::from_text("a"), None, Some(&quote));
    let sheets = body.html.split("<style>").skip(1);
    let lengths = sheets.map(|sheet| sheet.find("</style>").unwrap());
    let lengths = lengths.collect::<Vec<_>>();
    assert!(lengths.len() > 3 && lengths.iter().all(|length| *length <= 8192));
    assert_eq!(SavedBody::read(&body.html).quote, Some(quote));
}

#[test]
fn hidden_text_of_the_original_does_not_appear() {
    let html = "<style>.pre{display:none}</style><div class=pre style='color:red'>HIDDEN</div>seen";
    let quote = Quote::new(&original(OriginalBody::Html(html)), AnswerKind::Reply);
    assert!(quote.text().contains("seen") && !quote.text().contains("HIDDEN"));
    // Where style sheets are not read either.
    assert!(quote.html().contains("style=\"color:red;display:none\""));
    assert!(!quote.to_fragment().fragment.text().contains("HIDDEN"));
    let body = Body::new(&Fragment::from_text("a"), None, Some(&quote));
    assert_eq!(SavedBody::read(&body.html).quote, Some(quote));
}

#[test]
fn pictures_inside_the_html_of_an_original_become_parts() {
    let data = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAMAAAAC";
    let html = format!(
        "<table background='{data}'><tr><td style='background:url({data})'><img src='{data}'></table>"
    );
    let mut quote = Quote::new(&original(OriginalBody::Html(&html)), AnswerKind::Forward);
    let embedded = quote.take_embedded();
    let [picture] = embedded.as_slice() else {
        panic!("{embedded:?}");
    };
    assert!(!quote.html().contains("data:"));
    let part = PictureSource::Inline(picture.content_id.clone());
    assert_eq!(quote.html().matches(&part.url()).count(), 3);
    assert_eq!(quote.pictures(), [part]);
    assert_eq!(quote.take_embedded(), []);
}

#[test]
fn a_cut_original_says_so() {
    let html = "x".repeat(9 * 1024 * 1024);
    let quote = Quote::new(&original(OriginalBody::Html(&html)), AnswerKind::Forward);
    assert!(quote.is_cut());
}

/// Found by the fuzz target: the picture behind a hidden table stayed in the answer as long as a
/// rule without use seemed to show something, and was gone when the draft was opened again.
#[test]
fn a_picture_that_is_never_seen_is_in_no_quote() {
    let hidden = "<div style='display:none'><table background='https://example.com/a.png'>\
                  <tr><td>x</td></tr></table></div>";
    for (rule, stays) in [
        ("", false),
        (".nobody{display:block}", false),
        // This one shows it on a narrow screen.
        (
            "@media (max-width:600px){div{display:block!important}}",
            true,
        ),
    ] {
        let html = format!("<style>{rule}</style>{hidden}");
        for kind in [AnswerKind::Reply, AnswerKind::Forward] {
            let quote = Quote::new(&original(OriginalBody::Html(&html)), kind);
            assert_eq!(quote.html().contains("a.png"), stays, "{rule}");
            let body = Body::new(&Fragment::from_text("Hello"), None, Some(&quote));
            let again = SavedBody::read(&body.html).quote.unwrap();
            assert_eq!(again.html(), quote.html(), "{rule}");
            assert_eq!(again.css(), quote.css(), "{rule}");
        }
    }
}

#[test]
fn real_messages_survive_being_quoted_saved_and_opened() {
    for (name, html) in mail_corpus() {
        for kind in [AnswerKind::Reply, AnswerKind::Forward] {
            let mut quote = Quote::new(&original(OriginalBody::Html(&html)), kind);
            // They are attachments of the draft, not of the quote, once it is saved.
            let _ = quote.take_embedded();
            let written = Fragment::from_text("Hello");
            let signature = Fragment::from_text("Me");
            let body = Body::new(&written, Some(&signature), Some(&quote));
            let saved = SavedBody::read(&body.html);
            assert_eq!(saved.written.fragment, written, "{name}");
            assert_eq!(saved.signature.as_ref(), Some(&signature), "{name}");
            assert_eq!(saved.quote.as_ref(), Some(&quote), "{name}");
            // What the reader's own sanitiser shows is all of it.
            let shown = sanitize(&body.html, &Policy::allowing_remote_pictures());
            let whole = sanitize(&html, &Policy::allowing_remote_pictures());
            assert_eq!(
                shown.report().links.len(),
                whole.report().links.len(),
                "{name}"
            );
            assert_eq!(
                shown.report().inline_parts,
                whole.report().inline_parts,
                "{name}"
            );
            // Quoting that answer again confines the rules once more.
            let again = Quote::new(&original(OriginalBody::Html(&body.html)), kind);
            assert_eq!(again.css().is_empty(), quote.css().is_empty(), "{name}");
        }
    }
}

#[test]
fn a_draft_from_another_program_is_all_the_users() {
    let saved = SavedBody::read("<div>a</div><div class='gmail_signature'>b</div>");
    assert_eq!(saved.written.fragment.text(), "a\nb");
    assert!(saved.signature.is_none() && saved.quote.is_none());
    let empty = SavedBody::read("");
    assert!(empty.written.fragment.is_empty());
}

#[test]
fn text_another_program_put_below_the_quote_is_not_lost() {
    let body = reply(AnswerKind::Reply).body().html;
    let changed = body.replace("</body>", "<div>Sent from my phone</div></body>");
    let saved = SavedBody::read(&changed);
    assert!(saved.quote.is_none() && saved.signature.is_none());
    let text = saved.written.fragment.text().to_owned();
    assert!(
        text.contains("Yes.") && text.ends_with("Sent from my phone"),
        "{text}"
    );
}

#[test]
fn a_wrapped_and_renamed_draft_is_still_taken_apart() {
    let draft = reply(AnswerKind::Reply);
    let changed = draft
        .body()
        .html
        .replace("class=\"mail-", "class=\"x_mail-")
        .replace("<body>", "<body>\n<div dir=\"ltr\"><div>\n")
        .replace("</body>", "</div></div></body>");
    let saved = SavedBody::read(&changed);
    assert_eq!(saved.written.fragment, draft.written);
    assert_eq!(saved.signature.as_ref(), draft.signature.content());
    assert_eq!(
        saved.quote.map(|quote| quote.text().to_owned()),
        draft.quote.map(|quote| quote.text().to_owned())
    );
}

#[test]
fn a_quote_can_be_changed() {
    let mut draft = reply(AnswerKind::Reply);
    let editable = draft.quote.as_ref().unwrap().to_fragment();
    assert!(!editable.is_cut && editable.fragment.text().contains("> one"));
    draft.quote = Some(Quote::edited(&Fragment::from_text("only this")));
    assert!(draft.body().text.ends_with("\n\nonly this"));
}

#[test]
fn a_signature_with_its_own_line_gets_no_second() {
    let written = Fragment::from_text("a");
    let own = Fragment::from_text("--\nMe");
    assert_eq!(Body::new(&written, Some(&own), None).text, "a\n\n--\nMe");
    let none = Fragment::default();
    assert_eq!(Body::new(&written, Some(&none), None).text, "a");
}

#[test]
fn a_signature_is_swapped_unless_the_user_changed_it() {
    let mut draft = Draft::new(me("me@example.com"), signature(1, "one"));
    draft.written = Fragment::from_text("one");
    draft.set_from(me("alias@example.com"), signature(2, "two"));
    assert_eq!(draft.signature, signature(2, "two"));
    assert_eq!(draft.written.text(), "one");
    draft.set_from(me("me@example.com"), DraftSignature::None);
    draft.set_from(me("me@example.com"), signature(1, "one"));
    assert_eq!(draft.signature, signature(1, "one"));
    for kept in [
        DraftSignature::Changed(Fragment::from_text("mine")),
        DraftSignature::Removed,
    ] {
        draft.signature = kept.clone();
        draft.set_from(me("alias@example.com"), signature(2, "two"));
        assert_eq!(draft.signature, kept);
    }
    let known = [(SignatureId(4), Fragment::from_text("four"))];
    let restored = |text| DraftSignature::restored(Fragment::from_text(text), &known);
    assert_eq!(restored("four"), signature(4, "four"));
    assert!(matches!(restored("five"), DraftSignature::Changed(_)));
}

#[test]
fn a_signature_taken_out_stays_out_when_the_draft_is_opened() {
    let mut draft = reply(AnswerKind::Reply);
    let opened = |draft: &Draft| {
        let signature = SavedBody::read(&draft.body().html).signature;
        signature.map_or(DraftSignature::None, |s| DraftSignature::restored(s, &[]))
    };
    for left in [DraftSignature::Removed, DraftSignature::None] {
        draft.signature = left.clone();
        assert_eq!(opened(&draft), left);
        assert!(!draft.body().text.contains("-- "));
    }
}

#[test]
fn a_long_text_does_not_push_the_quote_out() {
    let mut draft = reply(AnswerKind::Reply);
    draft.written = Fragment::from_text(&"line\n".repeat(120_000));
    let saved = SavedBody::read(&draft.body().html);
    assert!(!saved.written.is_cut && saved.written.fragment == draft.written);
    assert_eq!(saved.quote, draft.quote);
}

#[test]
fn a_very_long_plain_original_is_cut_and_the_rest_comes_back() {
    let tabs = "\t".repeat(2 * 1024 * 1024);
    let long = "word & ".repeat(1024 * 1024);
    let short = "a\n".repeat(512 * 1024);
    for text in [&tabs, &long, &short] {
        let quote = Quote::new(&original(OriginalBody::Text(text)), AnswerKind::Forward);
        assert!(quote.is_cut() && quote.html().len() < 7 * 1024 * 1024);
        if text.len() > short.len() {
            // Within the length; the many lines are what used to be lost.
            continue;
        }
        let written = Fragment::from_text("Hello");
        let saved = SavedBody::read(&Body::new(&written, None, Some(&quote)).html);
        assert_eq!(saved.written.fragment, written);
        assert_eq!(saved.quote.unwrap().text(), quote.text());
    }
    let whole = "a\n".repeat(20_000);
    let quote = Quote::new(&original(OriginalBody::Text(&whole)), AnswerKind::Forward);
    assert!(!quote.is_cut());
}

fn file(id: i64, content_id: Option<&str>) -> Attachment {
    Attachment {
        id: AttachmentId(id),
        name: SafeFileName::new("a.pdf"),
        size: 1,
        content_id: content_id.map(str::to_owned),
    }
}

#[test]
fn pictures_go_only_while_the_text_shows_them() {
    let id = new_content_id();
    let mut draft = Draft::new(me("me@example.com"), DraftSignature::None);
    let html = "<p>x<img src=\"p\" /><img src=\"q\" /></p>";
    let picture = |src: &str| {
        let id = if src == "p" {
            id.clone()
        } else {
            "elsewhere".to_owned()
        };
        Some(PictureSource::Inline(id))
    };
    draft.written = Fragment::from_editor(html, picture).unwrap().fragment;
    draft.attachments = vec![file(1, None), file(2, Some(&id)), file(3, Some("deleted"))];
    let body = draft.body();
    let parts = draft.parts(&body);
    let sent = parts.attachments.iter().map(|a| a.id.0).collect::<Vec<_>>();
    assert_eq!(sent, [1, 2]);
    assert_eq!(parts.missing, ["elsewhere"]);
    assert!(!format!("{parts:?}{body:?}").contains("elsewhere"));
}

#[test]
fn everybody_gets_one_copy() {
    let mut draft = Draft::new(me("me@example.com"), DraftSignature::None);
    assert!(draft.envelope().is_empty());
    draft.to = recipients("a@example.com, bad");
    draft.cc = recipients("A@example.com, b@example.com");
    draft.bcc = recipients("b@example.com, c@example.com");
    let envelope = draft.envelope();
    assert_eq!(envelope.len(), 3);
    assert_eq!(envelope.cc[0].label(), "b@example.com");
    assert_eq!(envelope.bcc[0].label(), "c@example.com");
}

#[test]
fn what_blocks_sending() {
    let words = AttachmentWords::english();
    let mut draft = Draft::new(me("me@example.com"), DraftSignature::None);
    let checked = check(&draft, &words);
    assert_eq!(checked.blockers, [Blocker::NoRecipient]);
    assert_eq!(checked.warnings, [Warning::NoSubject]);
    draft.cc = recipients("a@example.com, mara@");
    draft.bcc = recipients("bad");
    draft.subject = Subject::new("x");
    let checked = check(&draft, &words);
    let invalid = Blocker::InvalidRecipient {
        field: Field::Cc,
        index: 1,
    };
    assert_eq!(
        (checked.blockers, checked.warnings),
        (vec![invalid], vec![])
    );
    let many = (0..=MAX_RECIPIENTS).map(|n| format!("p{n}@example.com"));
    draft.to = recipients(&many.collect::<Vec<_>>().join(";"));
    let checked = check(&draft, &words);
    let count = MAX_RECIPIENTS + 2;
    assert_eq!(checked.blockers[1], Blocker::TooManyRecipients { count });
}

#[test]
fn a_forgotten_file_is_noticed_in_the_users_own_words() {
    let warns = |draft: &Draft, words: &AttachmentWords| {
        check(draft, words)
            .warnings
            .iter()
            .any(|warning| matches!(warning, Warning::NoAttachment(_)))
    };
    let words = AttachmentWords::english();
    let mut draft = Draft::new(me("me@example.com"), signature(1, "attachment policy"));
    for (text, expected) in [
        ("Please see the ATTACHED file.", true),
        ("two attachments, as promised", true),
        ("detached house", false),
        ("nothing", false),
    ] {
        draft.written = Fragment::from_text(text);
        assert_eq!(warns(&draft, &words), expected, "{text}");
    }
    draft.subject = Subject::new("Report attached");
    assert!(warns(&draft, &words));
    // A picture in the text is not the file.
    draft.attachments.push(file(2, Some("logo")));
    assert!(warns(&draft, &words));
    draft.attachments.push(file(1, None));
    assert!(!warns(&draft, &words));

    let mut answer = reply(AnswerKind::Reply);
    answer.subject = Subject::new("Re: Report attached");
    answer.written = Fragment::from_mail("<blockquote>attached</blockquote>ok").fragment;
    assert!(!warns(&answer, &words));

    let more = AttachmentWords::english().with(["ekte", "see the file", "ekte", " "]);
    draft.attachments.clear();
    draft.subject = Subject::default();
    for text in ["Dosya ekte.", "See\nthe file"] {
        draft.written = Fragment::from_text(text);
        assert!(warns(&draft, &more) && !warns(&draft, &words), "{text}");
    }
}

#[test]
fn the_word_about_a_file_can_be_found() {
    let words = AttachmentWords::english().with(["see the file"]);
    let mention = |draft: &Draft| {
        check(draft, &words)
            .warnings
            .into_iter()
            .find_map(|warning| match warning {
                Warning::NoAttachment(mention) => Some(mention),
                Warning::NoSubject => None,
            })
    };
    let mut draft = Draft::new(me("me@example.com"), DraftSignature::None);
    // Neither the address of a link nor the description of a picture is the user's text.
    draft.written = Fragment::from_mail(
        "<a href='https://example.com/attached'>x</a><img src='cid:a' alt='attached'>",
    )
    .fragment;
    assert_eq!(mention(&draft), None);
    draft.written = Fragment::from_mail(
        "<blockquote>is it attached?</blockquote><p>&gt; or Attached</p>\
         <ul><li>unattached</li><li>It is <b>Att</b>ached. The attachment</li></ul>",
    )
    .fragment;
    let expected = Mention {
        phrase: "attached".to_owned(),
        occurrence: 2,
        is_in_subject: false,
    };
    assert_eq!(mention(&draft), Some(expected));
    draft.written =
        Fragment::from_mail("<table><tr><td>See<br>the FILE</td></tr></table>").fragment;
    let expected = Mention {
        phrase: "see the file".to_owned(),
        occurrence: 0,
        is_in_subject: false,
    };
    assert_eq!(mention(&draft), Some(expected));
    draft.written = Fragment::default();
    draft.subject = Subject::new("Enclosed: plans");
    assert!(mention(&draft).unwrap().is_in_subject);
}

#[test]
fn an_answer_to_many_people_says_so() {
    let people = |count: usize| {
        let people = (0..count).map(|n| format!("p{n}@example.com"));
        recipients(&people.collect::<Vec<_>>().join(";"))
    };
    let mut draft = reply(AnswerKind::ReplyAll);
    draft.to = people(MANY_PEOPLE - 1);
    draft.cc = recipients("p0@example.com, bad");
    assert_eq!(large_audience(&draft), None);
    draft.cc = recipients("p0@example.com, x@example.com");
    // Those in Bcc are the user's own addition.
    draft.bcc = recipients("y@example.com");
    assert_eq!(large_audience(&draft), Some(MANY_PEOPLE));
    draft.answering.as_mut().unwrap().kind = AnswerKind::Forward;
    assert_eq!(large_audience(&draft), None);
    draft.answering = None;
    assert_eq!(large_audience(&draft), None);
}

#[test]
fn what_changed_is_known_field_by_field() {
    let saved = reply(AnswerKind::Reply);
    assert!(!saved.changes_since(&saved).any());
    let changed = |change: &dyn Fn(&mut Draft)| {
        let mut draft = saved.clone();
        change(&mut draft);
        draft.changes_since(&saved)
    };
    let none = Changes::default();
    let list = recipients("x@example.com");
    for (changes, expected) in [
        (
            changed(&|d| d.from = me("alias@example.com")),
            Changes {
                from: true,
                ..none.clone()
            },
        ),
        (
            changed(&|d| d.to = list.clone()),
            Changes {
                to: true,
                ..none.clone()
            },
        ),
        (
            changed(&|d| d.cc = list.clone()),
            Changes {
                cc: true,
                ..none.clone()
            },
        ),
        (
            changed(&|d| d.bcc = list.clone()),
            Changes {
                bcc: true,
                ..none.clone()
            },
        ),
        (
            changed(&|d| d.subject = Subject::new("y")),
            Changes {
                subject: true,
                ..none.clone()
            },
        ),
        (
            changed(&|d| d.written = Fragment::from_text("z")),
            Changes {
                body: true,
                ..none.clone()
            },
        ),
        (
            changed(&|d| d.signature = DraftSignature::Removed),
            Changes {
                body: true,
                ..none.clone()
            },
        ),
        (
            changed(&|d| d.signature = DraftSignature::None),
            Changes {
                body: true,
                ..none.clone()
            },
        ),
        (
            changed(&|d| d.quote = None),
            Changes {
                body: true,
                ..none.clone()
            },
        ),
        (
            changed(&|d| d.importance = Importance::High),
            Changes {
                importance: true,
                ..none.clone()
            },
        ),
        (
            changed(&|d| d.attachments.push(file(3, None))),
            Changes {
                attachments_added: vec![AttachmentId(3)],
                ..none.clone()
            },
        ),
    ] {
        assert_eq!(changes, expected);
        assert!(changes.any());
    }
    let mut with_file = saved.clone();
    with_file.attachments.push(file(3, None));
    let gone = saved.changes_since(&with_file);
    assert_eq!(gone.attachments_removed, [AttachmentId(3)]);
}

#[test]
fn what_is_typed_while_saving_is_saved_next() {
    let mut draft = Draft::new(me("me@example.com"), signature(1, "Me"));
    let mut state = SavedState::created(draft.clone());
    assert!(state.begin(&draft).is_none());
    draft.written = Fragment::from_text("a");
    assert_eq!(state.begin(&draft), Some(Save::Everything));
    assert!(state.is_saving() && !state.needs_saving(&draft));
    draft.written = Fragment::from_text("ab");
    assert!(state.needs_saving(&draft) && state.begin(&draft).is_none());
    state.succeeded();
    draft.subject = Subject::new("s");
    let Some(Save::Changes(changes)) = state.begin(&draft) else {
        panic!("{state:?}");
    };
    assert!(changes.subject && changes.body && !changes.to);
    state.succeeded();
    state.succeeded();
    assert!(!state.needs_saving(&draft));
    assert!(!SavedState::opened(draft.clone()).needs_saving(&draft));
}

#[test]
fn after_a_lost_answer_everything_is_written_again() {
    let mut draft = Draft::new(me("me@example.com"), DraftSignature::None);
    draft.written = Fragment::from_text("Hi");
    draft.attachments.push(file(1, None));
    let mut state = SavedState::opened(draft.clone());
    let mut more = draft.clone();
    more.written = Fragment::from_text("Hi, and what I should not say");
    assert!(matches!(state.begin(&more), Some(Save::Changes(_))));
    state.failed();
    // Deleted again: the server may have it all the same.
    assert!(state.needs_saving(&draft));
    assert_eq!(state.begin(&draft), Some(Save::Everything));
    state.failed();
    assert_eq!(state.begin(&draft), Some(Save::Everything));
    state.succeeded();
    assert!(!state.needs_saving(&draft));

    // The same for the first save of a draft that is empty again.
    let empty = Draft::new(me("me@example.com"), DraftSignature::None);
    let mut state = SavedState::created(empty.clone());
    state.begin(&draft);
    state.failed();
    assert_eq!(state.begin(&empty), Some(Save::Everything));
}

#[test]
fn a_save_that_never_began_leaves_the_server_as_it_was() {
    let saved = reply(AnswerKind::Reply);
    let mut state = SavedState::opened(saved.clone());
    let mut draft = saved.clone();
    draft.written = Fragment::from_text("more");
    state.begin(&draft);
    state.not_begun();
    assert!(state.needs_saving(&draft) && !state.needs_saving(&saved));
    assert!(matches!(state.begin(&draft), Some(Save::Changes(_))));
    // It says nothing about an earlier attempt that may have arrived.
    state.failed();
    state.begin(&draft);
    state.not_begun();
    assert_eq!(state.begin(&draft), Some(Save::Everything));
    // Without a save under way there is nothing to fail.
    state.succeeded();
    state.failed();
    assert!(!state.needs_saving(&draft));
}

#[test]
fn an_answer_is_saved_as_soon_as_the_user_changed_anything() {
    let created = {
        let mut draft = reply(AnswerKind::ReplyAll);
        draft.written = Fragment::default();
        draft.attachments.push(file(1, None));
        draft
    };
    let state = SavedState::created(created.clone());
    assert!(created.is_untouched(&created) && !state.needs_saving(&created));
    let edited = |change: &dyn Fn(&mut Draft)| {
        let mut draft = created.clone();
        change(&mut draft);
        draft
    };
    for draft in [
        edited(&|d| d.quote = Some(Quote::edited(&Fragment::from_text("> a\nno")))),
        edited(&|d| d.quote = None),
        edited(&|d| d.to = recipients("x@example.com")),
        edited(&|d| d.cc = recipients("x@example.com")),
        edited(&|d| d.bcc = recipients("x@example.com")),
        edited(&|d| d.subject = Subject::new("y")),
        edited(&|d| d.written = Fragment::from_text("z")),
        edited(&|d| d.importance = Importance::High),
        edited(&|d| d.signature = DraftSignature::Removed),
        edited(&|d| d.signature = DraftSignature::Changed(Fragment::from_text("x"))),
        edited(&|d| d.attachments.clear()),
        edited(&|d| d.attachments.push(file(2, None))),
    ] {
        assert!(!draft.is_untouched(&created) && state.needs_saving(&draft));
    }
    // Another address to send from, with its signature, is nothing to keep.
    let from = edited(&|d| d.set_from(me("alias@example.com"), signature(2, "two")));
    assert!(from.is_untouched(&created) && !state.needs_saving(&from));
}

#[test]
fn what_the_program_adds_later_is_not_the_users_change() {
    let mut draft = reply(AnswerKind::Forward);
    draft.written = Fragment::default();
    let quote = draft.quote.take();
    let mut state = SavedState::created(draft.clone());
    let add = |draft: &mut Draft| draft.quote.clone_from(&quote);
    add(&mut draft);
    state.added(add);
    assert!(!state.needs_saving(&draft));
    // On the server it is not until it is saved.
    let mut early = draft.clone();
    early.quote = None;
    let mut state = SavedState::opened(early);
    state.added(add);
    assert!(state.needs_saving(&draft));
}

#[test]
fn debug_output_holds_nothing_personal() {
    let mut draft = reply(AnswerKind::ReplyAll);
    draft
        .attachments
        .push(file(1, Some("one-photo-of-mara.pdf")));
    let shown = format!("{draft:?} {:?} {:?}", draft.body(), draft.envelope()).to_lowercase();
    for private in ["example", "mara", "jonas", "plans", "yes.", "pdf", "one"] {
        // "None" is not "one".
        let shown = shown.replace("none", "").replace("answering", "");
        assert!(!shown.contains(private), "{private}: {shown}");
    }
}

/// An original whose rules are too much work, made so that a hidden part might be shown.
fn slow_original() -> String {
    let (mut rules, mut names) = (String::new(), String::new());
    for n in 0..1_500 {
        write!(rules, ".b{n} .c{{color:red}}").unwrap();
        write!(names, "b{n} ").unwrap();
    }
    format!(
        "<style>{rules}.a .h,.a .h p{{display:none}}.b1{{display:block}}</style><i class='{names}'>names</i><div class=a>{}\
         <div class=h>hidden<p><img src='https://example.com/seen.png'><img src='cid:seen'>\
         <img src='data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAMAAAAC'></p></div><div class=v>end</div></div>",
        "<p class=c>x</p>".repeat(20_000)
    )
}

#[test]
fn an_original_with_too_much_work_loses_what_may_be_hidden_and_says_so() {
    let html = slow_original();
    let mut quote = Quote::new(&original(OriginalBody::Html(&html)), AnswerKind::Reply);
    assert!(quote.is_cut());
    // Paragraphs are among what may be hidden, for a rule ends with their name; this is not one.
    assert!(quote.html().contains("end") && quote.text().contains("end"));
    assert!(!quote.html().contains("hidden") && !quote.text().contains("hidden"));
    // Nobody would have seen these pictures, so they must not tell anybody who reads the answer.
    assert_eq!(quote.pictures(), []);
    assert_eq!(quote.take_embedded(), []);
}

/// Rules and an element that take more work than there may be, for elements that come after it.
fn too_much() -> (String, String) {
    let rule = format!("{}{{color:red}}", ".zz".repeat(2_000));
    (rule, format!("<u class='{}'></u>", "zz ".repeat(14_000)))
}

/// What a reader finds of an original: the text of a reply, that of a pasted or opened message and that of the quote in the
/// editor, and whether each says that something is missing.
fn readings(html: &str) -> [(String, bool); 4] {
    let quote = Quote::new(&original(OriginalBody::Html(html)), AnswerKind::Reply);
    let editable = quote.to_fragment();
    let mail = Fragment::from_mail(html);
    let draft = SavedBody::read(html).written;
    [
        (quote.text().to_owned(), quote.is_cut()),
        (
            editable.fragment.text().to_owned(),
            // What the quote has lost, the editor never had.
            quote.is_cut() || editable.is_cut,
        ),
        (mail.fragment.text().to_owned(), mail.is_cut),
        (draft.fragment.text().to_owned(), draft.is_cut),
    ]
}

#[test]
fn hidden_text_is_never_read_however_it_is_hidden() {
    let (rule, element) = too_much();
    for (css, body) in [
        (
            ".x{display:none}.x + .s{display:none}",
            "<div class=x>x</div><div class=s>SECRET</div><i>seen</i>",
        ),
        (
            "p.x{display:none}.s:last-child{display:none}",
            "<i>seen</i><div><div class=s>SECRET</div></div>",
        ),
        (
            ".x{display:none}div:nth-child(3){display:none}",
            "<i>seen</i><section><b class=x>x</b><i>i</i><div>SECRET</div></section>",
        ),
        (
            "@media all{.s{display:none}}",
            "<div class=s>SECRET</div><i>seen</i>",
        ),
        (
            "section>.s{display:none}",
            "<section><div class=s>SECRET</div></section><i>seen</i>",
        ),
        ("", "<ul><li hidden>SECRET</li></ul><i>seen</i>"),
        (
            "",
            "<table><tr hidden><td>SECRET</td></tr></table><i>seen</i>",
        ),
    ] {
        let calm = format!("<style>{css}</style>{body}");
        let slow = format!("<style>{css}{rule}</style>{element}{body}");
        for (html, is_cut) in [(calm, false), (slow, true)] {
            for (text, says_so) in readings(&html) {
                assert!(text.contains("seen"), "{css} {body}");
                assert!(!text.contains("SECRET"), "{css} {body}");
                assert!(!is_cut || says_so || css.is_empty(), "{css} {body}");
            }
            let quote = Quote::new(&original(OriginalBody::Html(&html)), AnswerKind::Reply);
            // For programs that do not read style sheets.
            let before = quote.html().split("SECRET").next().unwrap();
            assert!(
                before.len() == quote.html().len() || before.contains("display:none"),
                "{}",
                quote.html()
            );
        }
    }
}

#[test]
fn what_is_taken_out_leaves_its_place() {
    let (rule, element) = too_much();
    let html = format!(
        "<style>.x{{display:none}}{rule}</style>{element}<p class=x id=i title=t style='color:red'>\
         <img src='https://example.com/a.png'>gone</p><p class=x></p><p>seen</p>"
    );
    let quote = Quote::new(&original(OriginalBody::Html(&html)), AnswerKind::Reply);
    assert!(quote.is_cut());
    assert!(
        quote.html().contains(
            "<p class=\"x\" id=\"i\" style=\"display:none\"> </p>\
             <p class=\"x\" style=\"display:none\"></p><p>seen</p>"
        ),
        "{}",
        quote.html().replace("zz ", "")
    );
    assert_eq!(quote.pictures(), []);
}

/// The answer may be read on a telephone, where the other of two blocks is shown.
#[test]
fn what_only_some_screens_hide_stays_in_the_html_of_an_answer() {
    let html = "<style>.phone{display:none}@media (max-width:600px){.phone{display:block!important}\
                .computer{display:none!important}}</style>\
                <div class=phone>small</div><div class=computer>large</div>";
    let quote = Quote::new(&original(OriginalBody::Html(html)), AnswerKind::Reply);
    assert!(quote.text().contains("large") && !quote.text().contains("small"));
    assert!(
        quote
            .html()
            .contains("<div class=\"phone\" style=\"display:none\">small</div>")
    );
    assert!(quote.html().contains("<div class=\"computer\">large</div>"));
    assert!(quote.css().contains(".phone{display:block !important}"));
    assert!(!quote.is_cut());
    // Written for telephones first: nothing is said of the one that only a computer hides.
    let html = "<style>.computer{display:none}@media (min-width:600px){.computer{display:block!important}\
                .phone{display:none!important}}</style>\
                <div class=phone>small</div><div class=computer>large</div>";
    let quote = Quote::new(&original(OriginalBody::Html(html)), AnswerKind::Reply);
    assert!(quote.text().contains("large") && !quote.text().contains("small"));
    assert!(quote.html().contains("<div class=\"phone\">small</div>"));
    assert!(!quote.is_cut());
}

/// The ways the common builders of newsletters write for telephones and computers.
#[test]
fn ordinary_newsletters_lose_nothing() {
    for (css, body, expected) in [
        (
            "@media only screen and (min-width:480px){.mj-column-per-50{width:50%!important}}\
             @media only screen and (max-width:479px){table.mj-full-width-mobile{width:100%!important}\
             td.mj-full-width-mobile{width:auto!important}}noinput.x{display:block!important}",
            "<div class=mj-column-per-50><table class=mj-full-width-mobile><tr><td>seen</td></tr></table></div>",
            "seen",
        ),
        (
            "u + .body .full{width:100%!important}#MessageViewBody a{color:inherit}\
             @media only screen and (max-width:600px){.mobile-hide{display:none!important}.stack{display:block!important}}\
             .desktop-hide{display:none}@media (max-width:600px){.desktop-hide{display:table!important}}",
            "<table class=mobile-hide><tr><td class=stack>seen</td><td class=stack>too</td></tr></table>\
             <div class=desktop-hide>hidden</div>",
            "seen too",
        ),
        (
            ".show-for-small{display:none!important;font-size:0;max-height:0}\
             @media only screen and (max-width:596px){.show-for-small{display:block!important;font-size:inherit!important}\
             .hide-for-small{display:none!important}}@media (max-width:768px){td{padding:0}}",
            "<p class='hide-for-small'>seen</p><p class='show-for-small'>hidden</p>",
            "seen",
        ),
        (
            "@media (max-device-width:1024px){.tablet{display:none}}@media (min-width:601px) and (max-width:1024px)\
             {.tablet{display:none}}@media (-webkit-min-device-pixel-ratio:1.5){img{width:50%}}\
             div[style*='margin: 16px 0;']{margin:0!important}td:first-child{padding-left:0}",
            "<p class=tablet>seen</p>",
            "seen",
        ),
    ] {
        let html = format!("<style>{css}</style>{body}");
        for (text, is_cut) in readings(&html) {
            let words = text
                .rsplit("wrote:")
                .next()
                .unwrap()
                .replace(['>', '|'], " ");
            let words = words.split_whitespace().collect::<Vec<_>>();
            assert_eq!(words.join(" "), expected, "{html}");
            assert!(!is_cut, "{html}");
        }
    }
}

#[test]
fn a_quote_s_rules_take_nothing_from_what_the_user_wrote() {
    let html = slow_original();
    let quote = Quote::new(&original(OriginalBody::Html(&html)), AnswerKind::Reply);
    let written = Fragment::from_mail(&"<p>mine</p>".repeat(20_000)).fragment;
    let signature = Fragment::from_text("Me");
    let body = Body::new(&written, Some(&signature), Some(&quote));
    for saved in [SavedBody::read_own(&body.html), SavedBody::read(&body.html)] {
        assert!(!saved.written.is_cut);
        assert_eq!(saved.written.fragment, written);
        assert_eq!(saved.signature.as_ref(), Some(&signature));
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn any_original_can_be_quoted_and_the_draft_opened(
        html in "(<(/?(p|div|table|tr|td|a href=x\\.example|br|img src=cid:q|div class=mail-(quote|text|signature|original)|p style='background:url\\(cid:z\\)'))>|<style>(p|\\.mail-original b|body)\\{color:red\\}</style>|[a-z \n&;]{0,4}){0,25}",
        written in "[a-z ]{1,9}[a-z]",
        with_signature: bool,
    ) {
        let quote = Quote::new(&original(OriginalBody::Html(&html)), AnswerKind::Reply);
        let written = Fragment::from_text(&written);
        let signature = with_signature.then(|| Fragment::from_text("Me"));
        let body = Body::new(&written, signature.as_ref(), Some(&quote));
        let saved = SavedBody::read(&body.html);
        prop_assert_eq!(saved.written.fragment, written);
        prop_assert_eq!(saved.signature, signature);
        prop_assert_eq!(saved.quote, Some(quote));
    }
}

proptest! {
    // Each takes the most work there may be, several times.
    #![proptest_config(ProptestConfig {
        cases: 32,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Found by a reviewer: beyond the limit something was seen that was hidden, for its neighbour was gone.
    #[test]
    fn too_much_work_never_shows_more(
        rules in "((p|b|div|\\.a|\\.b)?(\\.a|\\.b|:first-child|:last-child|:nth-child\\(2n\\)|:not\\(\\.a\\)|:empty)( |>|\\+|~))?\
                  (p|b|div|\\.a|\\.b)(\\{display:none\\}|\\{display:block\\}|\\{display:none!important\\}|\\{visibility:hidden\\})",
        more in "(p|\\.b|div)(>|\\+|~| )(b|\\.a)\\{display:(none|block)\\}",
        before in 0..6_usize,
        parts in prop::collection::vec("<(p|b|div)( class=(a|b))?( hidden)?>", 1..12),
        ends in prop::collection::vec(any::<bool>(), 12),
    ) {
        let (rule, element) = too_much();
        let mut body = String::new();
        let mut open = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            if index == before {
                body.push('@');
            }
            let name = part[1..].split([' ', '>']).next().unwrap().to_owned();
            write!(body, "{part}m{index}m").unwrap();
            if ends[index] {
                write!(body, "</{name}>").unwrap();
            } else {
                open.push(name);
            }
        }
        for name in open.iter().rev() {
            write!(body, "</{name}>").unwrap();
        }
        let calm = format!("<style>{rules}{more}</style>{}", body.replace('@', "<u></u>"));
        let slow = format!("<style>{rules}{more}{rule}</style>{}", body.replace('@', &element));
        for ((calm_text, _), (slow_text, is_cut)) in readings(&calm).into_iter().zip(readings(&slow)) {
            for index in 0..parts.len() {
                let mark = format!("m{index}m");
                let (was, is) = (calm_text.contains(&mark), slow_text.contains(&mark));
                prop_assert!(was || !is, "{} is shown: {}", mark, calm);
                prop_assert!(is || !was || is_cut, "{} is gone: {}", mark, calm);
            }
        }
    }
}

/// The quote's text part, the quote in the editor, a mail made anew and a draft read back.
fn words_of(html: &str) -> [String; 4] {
    readings(html).map(|(text, _)| {
        let words = text
            .rsplit("wrote:")
            .next()
            .unwrap()
            .replace(['>', '|'], " ");
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    })
}

#[test]
fn text_nobody_sees_does_not_go_out_as_plain_text() {
    for style in [
        "font-size:0",
        "font-size:1px",
        "color:#fff;background:#fff",
        "color:#fff",
        "max-height:0;overflow:hidden",
    ] {
        for html in [
            format!("<p>Hello</p><div style='{style}'>hidden-word</div>"),
            format!(
                "<style>.x{{{style}}}</style><p>Hello</p><div class=x><b>hidden-word</b></div>"
            ),
        ] {
            let quote = Quote::new(&original(OriginalBody::Html(&html)), AnswerKind::Reply);
            let body = Body::new(&Fragment::from_text("Thanks"), None, Some(&quote));
            assert!(!body.text.contains("hidden-word"), "{html}");
            assert!(body.text.contains("Hello") && !quote.is_cut(), "{html}");
            assert!(!quote.to_fragment().fragment.text().contains("hidden-word"));
            // Saved and opened again.
            let again = SavedBody::read(&body.html).quote.expect("a quote");
            assert!(!again.text().contains("hidden-word"), "{html}");
        }
    }
}

#[test]
fn text_somebody_sees_is_never_lost() {
    for html in [
        // Dark grounds, however they are said.
        "<div style='background:#111;color:#fff'>seen</div>",
        "<body bgcolor=#000000 text=#ffffff>seen",
        "<table bgcolor=black><tr><td><font color=white>seen</font></td></tr></table>",
        "<style>.d{background-color:#222}.d p{color:#fefefe}</style><div class=d><p>seen</p></div>",
        "<div style='background-image:url(cid:a@b);color:#fff'>seen</div>",
        // Dark mode's colours count only there, and those for it do not hide the others.
        "<style>p{color:#111}@media (prefers-color-scheme:dark){p{color:#fff}}</style><p>seen</p>",
        "<style>p{color:#fff}@media (min-width:600px){p{color:#111}}</style><p>seen</p>",
        // A colour on a parent.
        "<div style='color:#fff'><p style='color:#000'>seen</p></div>",
        "<div style='background:#000'><p style='color:#fff'>seen</p></div>",
        "<div style='background:#000;color:#fff'><p style='background:transparent'>seen</p></div>",
        // Light grey on white.
        "<p style='color:#ccc'>seen</p>",
        "<p style='color:#eee'>seen</p>",
        // Sizes that a child or another rule sets right.
        "<div style='font-size:0'><span style='font-size:14px'>seen</span></div>",
        "<style>p{max-height:0;overflow:hidden}p.o{max-height:none}</style><p class=o>seen</p>",
        "<style>p{color:#fff}p:first-child{color:#000}</style><p>seen</p>",
        "<div style='font-size:0'><font size=7>seen</font></div>",
        "<div style='font-size:2px'><h1>seen</h1></div>",
        // Grounds that are not those of the boxes around it.
        "<table><col bgcolor=black><tr><td style='color:#fff'>seen</td></tr></table>",
        "<table><tr><td style='box-shadow:inset 0 0 0 100px #000;color:#fff'>seen</td></tr></table>",
        "<table><tr><td background='cid:a@b' style='color:#fff'>seen</td></tr></table>",
    ] {
        assert_eq!(words_of(html), ["seen"; 4], "{html}");
    }
}

/// The words of a picture are read when the picture is seen, whatever size and colour a text beside it would have.
#[test]
fn a_picture_that_is_seen_keeps_its_words() {
    let read = |html: &str| {
        let quote = Quote::new(&original(OriginalBody::Html(html)), AnswerKind::Reply);
        quote.text().contains("a-lamp")
    };
    for style in ["font-size:0", "color:#fff", "font-size:0;line-height:0"] {
        let html = format!(
            "<table><tr><td style='{style}'><img src=cid:a@b width=90 height=60 alt=a-lamp></td></tr></table>"
        );
        assert!(read(&html), "{html}");
    }
    assert!(!read(
        "<div style='max-height:0;overflow:hidden'><img src=cid:a@b alt=a-lamp></div>"
    ));
}

/// What a text says itself, and which is enough to see it whatever is around it.
fn seen_whatever_is_around() -> impl Strategy<Value = String> {
    let own = prop::sample::select(vec![
        "<p style='font-size:16px;color:#000;background:#fff'>seen</p>",
        "<p style='font-size:1rem;color:#fff;background:#123'>seen</p>",
        "<div style='font:bold 20px/24px Arial;color:#222;background-color:#eee'>seen</div>",
        "<table bgcolor=black><tr><td style='font-size:14px'><font color=white>seen</font></td></tr></table>",
        "<table><col bgcolor=black><tr><td style='color:#fff;font-size:14px'>seen</td></tr></table>",
        "<p style='color:#fff;background:#fff linear-gradient(#000,#000)'><font size=5>seen</font></p>",
        "<p style='color:#fff;box-shadow:inset 0 0 0 200px #000'><font size='+2'>seen</font></p>",
    ]);
    let around = prop::sample::select(vec![
        "<div style='font-size:0'>|</div>",
        "<div style='font-size:1px;line-height:0'>|</div>",
        "<div style='color:#fff'>|</div>",
        "<div style='color:#000;background:#000'>|</div>",
        "<div style='background:#fff;color:hsl(0 0% 100%)'>|</div>",
        "<table bgcolor=white><tr><td style='font-size:0;color:#fff'>|</td></tr></table>",
        "<div style='max-height:0;overflow:hidden'>x</div>|",
        "<div style='display:none'>x</div>|",
        "<style>.x{color:#fff;font-size:0}</style><div class=x>|</div>",
        "<ul style='font-size:0'><li>|</li></ul>",
        "<center>|</center>",
        "<div style='max-height:900px;overflow:hidden'>|</div>",
    ]);
    (own, prop::collection::vec(around, 0..5)).prop_map(|(own, around)| {
        around
            .into_iter()
            .fold(own.to_owned(), |html, around| around.replace('|', &html))
    })
}

proptest! {
    #[test]
    fn text_that_says_itself_that_it_is_seen_always_stays(html in seen_whatever_is_around()) {
        for (text, _) in readings(&html) {
            prop_assert!(text.contains("seen"), "{html}");
        }
    }
}

/// Written on a dark ground in another program, the user's own words are white. They stay, and can be seen here.
#[test]
fn the_users_own_white_words_stay_in_a_draft_and_get_a_colour_that_is_seen() {
    let html = "<p style='color:#fff'>my words</p>";
    let written = SavedBody::read(html).written.fragment;
    assert_eq!(written.text().trim(), "my words");
    let body = Body::new(&written, None, None);
    assert!(!body.html.contains("#ffffff") && body.text.contains("my words"));
}
