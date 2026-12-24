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
