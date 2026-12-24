//! Conversations the way real servers hold them, after their documentation and the RFCs their authors
//! wrote: Dovecot, Cyrus, Gmail, iCloud, Yahoo and Exchange. Every name, address and text is made up.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use common::{Fake, PASSWORD, at, credential, inbox, named, numbers, uid, uids, validity};
use my_mail_imap::{
    Condition, Connection, Feature, FolderCheck, Greeted, KnownFolder, ModSeq, Query, Role,
    SyncLevel, Term,
};
use my_mail_net::{Credential, SecureStream};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

/// Plays a server: each command has to contain the words, and gets the answer.
async fn play(greeting: &str, script: &[(&'static str, &'static str)]) -> Greeted {
    let (client, server) = tokio::io::duplex(64 * 1024);
    let greeting = format!("{greeting}\r\n");
    let script = script.to_vec();
    tokio::spawn(async move {
        let (reading, mut writing) = tokio::io::split(server);
        let mut reading = BufReader::new(reading);
        writing.write_all(greeting.as_bytes()).await.unwrap();
        for (words, answer) in script {
            let mut line = String::new();
            reading.read_line(&mut line).await.unwrap();
            assert!(line.contains(words), "expected {words}, got {line}");
            let tag = line.split(' ').next().unwrap();
            let answer = answer.replace("{tag}", tag).replace('\n', "\r\n");
            writing.write_all(answer.as_bytes()).await.unwrap();
        }
        // Whatever comes after the script would be a surprise.
        let mut rest = String::new();
        let _ = reading.read_to_string(&mut rest).await;
        assert_eq!(rest, "");
    });
    Greeted::over(&Fake::server(143), SecureStream::pipe(client))
        .await
        .unwrap()
}

async fn sign_in(greeting: &str, script: &[(&'static str, &'static str)]) -> Connection {
    let greeted = play(greeting, script).await;
    greeted.sign_in(&credential(PASSWORD)).await.unwrap()
}

#[tokio::test]
async fn dovecot() {
    let mut connection = sign_in(
        "* OK [CAPABILITY IMAP4rev1 SASL-IR LOGIN-REFERRALS ID ENABLE IDLE LITERAL+ AUTH=PLAIN AUTH=LOGIN] Dovecot ready.",
        &[
            (
                "AUTHENTICATE PLAIN",
                "* CAPABILITY IMAP4rev1 SASL-IR LOGIN-REFERRALS ID ENABLE IDLE SORT SORT=DISPLAY THREAD=REFERENCES THREAD=REFS THREAD=ORDEREDSUBJECT MULTIAPPEND URL-PARTIAL CATENATE UNSELECT CHILDREN NAMESPACE UIDPLUS LIST-EXTENDED I18NLEVEL=1 CONDSTORE QRESYNC ESEARCH ESORT SEARCHRES WITHIN CONTEXT=SEARCH LIST-STATUS BINARY MOVE SNIPPET=FUZZY PREVIEW=FUZZY PREVIEW STATUS=SIZE SAVEDATE LITERAL+ NOTIFY SPECIAL-USE\n{tag} OK Logged in\n",
            ),
            ("ENABLE", "* ENABLED QRESYNC\n{tag} OK Enabled (0.001 + 0.000 secs).\n"),
            (
                "SELECT \"INBOX\" (QRESYNC (1700000000 40))",
                "* FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft $Forwarded)\n\
                 * OK [PERMANENTFLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft $Forwarded \\*)] Flags permitted.\n\
                 * 3 EXISTS\n* 0 RECENT\n* OK [UNSEEN 2] First unseen.\n\
                 * OK [UIDVALIDITY 1700000000] UIDs valid\n* OK [UIDNEXT 9] Predicted next UID\n\
                 * OK [HIGHESTMODSEQ 47] Highest\n* VANISHED (EARLIER) 1:2,5\n\
                 * 2 FETCH (UID 4 FLAGS (\\Seen $Forwarded) MODSEQ (44))\n\
                 * 3 FETCH (UID 8 FLAGS () MODSEQ (47))\n\
                 {tag} OK [READ-WRITE] Select completed (0.004 + 0.000 + 0.003 secs).\n",
            ),
            // Numbers 6 and 7 are not spoken for: they are asked about, once.
            ("UID SEARCH", "* ESEARCH (TAG \"A4\") UID ALL 8\n{tag} OK Search completed (0.001 + 0.000 secs).\n"),
            ("LOGOUT", "* BYE Logging out\n{tag} OK Logout completed (0.001 + 0.000 secs).\n"),
        ],
    )
    .await;
    assert_eq!(connection.sync_level(), SyncLevel::QResync);
    let inbox = inbox();
    let known = uids(1..=5);
    let check = connection
        .check_folder(KnownFolder {
            name: &inbox,
            validity: validity(1_700_000_000),
            uid_next: Some(uid(6)),
            modseq: ModSeq::new(40),
            uids: &known,
        })
        .await
        .unwrap();
    let FolderCheck::Changes(changes) = check else {
        panic!("numbered anew")
    };
    assert_eq!(changes.removed, uids([1, 2, 5]));
    assert_eq!(changes.arrived, uids([8]));
    assert_eq!(changes.flags.len(), 1);
    assert!(changes.flags[0].flags.seen && changes.flags_complete);
    assert_eq!(changes.seen_up_to, ModSeq::new(47));
    connection.close().await;
}

#[tokio::test]
async fn cyrus() {
    let mut connection = sign_in(
        "* OK [CAPABILITY IMAP4rev1 LITERAL+ ID ENABLE AUTH=PLAIN SASL-IR] mail.example.org Cyrus IMAP server ready",
        &[
            (
                "AUTHENTICATE PLAIN",
                "{tag} OK [CAPABILITY IMAP4rev1 LITERAL+ ID ENABLE ACL ANNOTATE-EXPERIMENT-1 BINARY CATENATE CHILDREN CONDSTORE CREATE-SPECIAL-USE ESEARCH ESORT LIST-EXTENDED LIST-MYRIGHTS LIST-STATUS MAILBOX-REFERRALS METADATA MOVE MULTIAPPEND NAMESPACE OBJECTID PREVIEW QRESYNC QUOTA RIGHTS=kxten SAVEDATE SEARCH=FUZZY SORT SPECIAL-USE STATUS=SIZE THREAD=REFERENCES UIDPLUS UNSELECT URL-PARTIAL WITHIN DIGEST=SHA1 IDLE] User logged in SESSIONID=<x>\n",
            ),
            ("ENABLE", "* ENABLED CONDSTORE QRESYNC\n{tag} OK Completed\n"),
            (
                "NAMESPACE",
                "* NAMESPACE ((\"INBOX.\" \".\")) ((\"user.\" \".\")) ((\"\" \".\"))\n{tag} OK Completed\n",
            ),
            (
                "LIST",
                "* LIST (\\Subscribed \\HasChildren) \".\" INBOX\n\
                 * STATUS INBOX (MESSAGES 12 UIDNEXT 40 UIDVALIDITY 9 UNSEEN 3 HIGHESTMODSEQ 88)\n\
                 * LIST (\\HasNoChildren \\Trash) \".\" INBOX.Trash\n\
                 * STATUS INBOX.Trash (MESSAGES 0 UIDNEXT 1 UIDVALIDITY 10 UNSEEN 0 HIGHESTMODSEQ 1)\n\
                 * LIST (\\HasNoChildren) \".\" \"user.bo.shared\"\n\
                 {tag} OK Completed (0.000 secs 4 calls)\n",
            ),
        ],
    )
    .await;
    let folders = connection.folders().await.unwrap();
    let names: Vec<_> = folders.iter().map(|folder| folder.name.to_text()).collect();
    assert_eq!(names, ["INBOX", "INBOX.Trash"]);
    assert_eq!(folders[1].role, Some(Role::Trash));
    assert_eq!(folders[0].status.as_ref().unwrap().unseen, Some(3));
    let name = connection.new_folder_name(None, "Work").await.unwrap();
    assert_eq!(name.to_text(), "INBOX.Work");
}

#[tokio::test]
async fn gmail() {
    let greeted = play(
        "* OK Gimap ready for requests from 192.0.2.1 x",
        &[
            (
                "CAPABILITY",
                "* CAPABILITY IMAP4rev1 UNSELECT IDLE NAMESPACE QUOTA ID XLIST CHILDREN X-GM-EXT-1 XYZZY SASL-IR AUTH=XOAUTH2 AUTH=PLAIN AUTH=PLAIN-CLIENTTOKEN AUTH=OAUTHBEARER\n{tag} OK Thats all she wrote! x\n",
            ),
            (
                "AUTHENTICATE",
                "* CAPABILITY IMAP4rev1 UNSELECT IDLE NAMESPACE QUOTA ID XLIST CHILDREN X-GM-EXT-1 UIDPLUS COMPRESS=DEFLATE ENABLE MOVE CONDSTORE ESEARCH UTF8=ACCEPT LIST-EXTENDED LIST-STATUS LITERAL- SPECIAL-USE APPENDLIMIT=35651584\n{tag} OK ann@example.org authenticated (Success)\n",
            ),
            ("ENABLE", "* ENABLED UTF8=ACCEPT\n{tag} OK Success\n"),
            ("NAMESPACE", "* NAMESPACE ((\"\" \"/\")) NIL NIL\n{tag} OK Success\n"),
            (
                "LIST",
                "* LIST (\\HasNoChildren \\Subscribed) \"/\" \"INBOX\"\n\
                 * LIST (\\HasChildren \\Noselect) \"/\" \"[Gmail]\"\n\
                 * LIST (\\All \\HasNoChildren \\Subscribed) \"/\" \"[Gmail]/All Mail\"\n\
                 * LIST (\\Drafts \\HasNoChildren) \"/\" \"[Gmail]/Entw\u{fc}rfe\"\n\
                 * LIST (\\HasNoChildren \\Important) \"/\" \"[Gmail]/Important\"\n\
                 {tag} OK Success\n",
            ),
            (
                "SELECT",
                "* FLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen)\n\
                 * OK [PERMANENTFLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen \\*)] Flags permitted.\n\
                 * OK [UIDVALIDITY 7] UIDs valid.\n* 1 EXISTS\n* 0 RECENT\n* OK [UIDNEXT 5] Predicted next UID.\n\
                 * OK [HIGHESTMODSEQ 900] \n{tag} OK [READ-WRITE] INBOX selected. (Success)\n",
            ),
            (
                "X-GM-LABELS",
                "* 1 FETCH (X-GM-THRID 1266894439832287888 X-GM-MSGID 1278455344230334865 X-GM-LABELS (\\Inbox \\Sent Important \"Muy Importante\") UID 4 RFC822.SIZE 900 MODSEQ (871) INTERNALDATE \"17-Dec-2025 10:00:00 +0000\" FLAGS () BODYSTRUCTURE (\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 9 1 NIL NIL NIL) BODY[HEADER.FIELDS (SUBJECT)] {15}\nSubject: hi\n\n)\n{tag} OK Success\n",
            ),
            (
                "X-GM-RAW \"has:attachment\"",
                "* ESEARCH (TAG \"A9\") UID ALL 4\n{tag} OK SEARCH completed (Success)\n",
            ),
        ],
    )
    .await;
    let token = Credential::bearer("ann@example.org", "tok".into()).unwrap();
    let mut connection = greeted.sign_in(&token).await.unwrap();
    assert_eq!(connection.sync_level(), SyncLevel::CondStore);
    let folders = connection.folders().await.unwrap();
    let roles: Vec<_> = folders.iter().filter_map(|folder| folder.role).collect();
    assert_eq!(roles.len(), 4);
    assert!(
        folders
            .iter()
            .any(|folder| folder.name.to_text() == "[Gmail]/Entw\u{fc}rfe")
    );
    assert_eq!(
        folders.iter().filter(|folder| !folder.selectable).count(),
        1
    );
    let inbox = inbox();
    let batch = connection.messages(at(&inbox), &uids([4])).await.unwrap();
    let gmail = batch.found[0].gmail.as_ref().unwrap();
    assert_eq!(gmail.message_id, Some(1_278_455_344_230_334_865));
    assert_eq!(gmail.labels.as_ref().unwrap().len(), 4);
    let query = Query {
        conditions: vec![Condition::Is(Term::Gmail("has:attachment".to_owned()))],
        newest: None,
    };
    let found = connection.search(at(&inbox), &query).await.unwrap();
    assert_eq!(numbers(&found), [4]);
}

#[tokio::test]
async fn icloud() {
    let mut connection = sign_in(
        "* OK [CAPABILITY st1 XAPPLEPUSHSERVICE IMAP4 IMAP4rev1 SASL-IR AUTH=ATOKEN AUTH=PTOKEN AUTH=WETOKEN AUTH=PLAIN] iSCREAM ready to rumble",
        &[
            (
                "AUTHENTICATE PLAIN",
                "{tag} OK [CAPABILITY XAPPLEPUSHSERVICE IMAP4 IMAP4rev1 ACL QUOTA LITERAL+ NAMESPACE UIDPLUS CHILDREN BINARY UNSELECT SORT CATENATE URLAUTH LANGUAGE ESEARCH ESORT THREAD=ORDEREDSUBJECT THREAD=REFERENCES CONTEXT=SEARCH CONTEXT=SORT WITHIN SASL-IR SEARCHRES XSENDER X-NETSCAPE XSERVERINFO X-SUN-SORT ANNOTATE-EXPERIMENT-1 X-UNAUTHENTICATE X-SUN-IMAP X-ANNOTATEMORE XUM1 ID IDLE] User logged in\n",
            ),
            ("NAMESPACE", "* NAMESPACE ((\"\" \"/\")) NIL NIL\n{tag} OK Completed\n"),
            (
                "LIST \"\" \"*\"",
                "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\n* LIST (\\HasNoChildren) \"/\" \"Sent Messages\"\n\
                 * LIST (\\HasNoChildren) \"/\" \"Deleted Messages\"\n{tag} OK LIST completed (took 3 ms)\n",
            ),
            (
                "SELECT \"INBOX\"",
                "* FLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen $Forwarded)\n* 2 EXISTS\n* 0 RECENT\n\
                 * OK [UIDVALIDITY 7]\n* OK [UIDNEXT 9]\n\
                 * OK [PERMANENTFLAGS (\\Answered \\Flagged \\Draft \\Deleted \\Seen \\*)]\n\
                 {tag} OK [READ-WRITE] SELECT completed (took 2 ms)\n",
            ),
            ("NOOP", "{tag} OK NOOP completed\n"),
            // What it is, and what comes next in the other folder.
            ("UID FETCH 3 ", "* 1 FETCH (UID 3 FLAGS (\\Seen) INTERNALDATE \"01-Dec-2026 10:00:00 +0000\" RFC822.SIZE 900 BODYSTRUCTURE (\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 10 1) BODY[HEADER.FIELDS (DATE FROM SENDER REPLY-TO TO CC SUBJECT MESSAGE-ID IN-REPLY-TO REFERENCES LIST-ID IMPORTANCE CONTENT-TYPE)] {31}\nMessage-ID: <a@example.org>\n\n)\n{tag} OK FETCH completed\n"),
            ("SELECT \"Deleted Messages\"", "* FLAGS (\\Deleted \\Seen)\n* 0 EXISTS\n* OK [UIDVALIDITY 12]\n* OK [UIDNEXT 77]\n{tag} OK [READ-WRITE] SELECT completed (took 2 ms)\n"),
            ("SELECT \"INBOX\"", "* FLAGS (\\Deleted \\Seen)\n* 2 EXISTS\n* OK [UIDVALIDITY 7]\n* OK [UIDNEXT 9]\n{tag} OK [READ-WRITE] SELECT completed (took 2 ms)\n"),
            (
                "UID COPY 3 \"Deleted Messages\"",
                "{tag} OK [COPYUID 12 3 77] COPY completed (took 9 ms)\n",
            ),
            // The copy is there before the original goes.
            ("SELECT \"Deleted Messages\"", "* FLAGS (\\Deleted \\Seen)\n* 1 EXISTS\n* OK [UIDVALIDITY 12]\n* OK [UIDNEXT 78]\n{tag} OK [READ-WRITE] SELECT completed (took 2 ms)\n"),
            ("UID FETCH 77 ", "* 1 FETCH (UID 77 FLAGS (\\Seen) INTERNALDATE \"01-Dec-2026 10:00:00 +0000\" RFC822.SIZE 900 BODYSTRUCTURE (\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 10 1) BODY[HEADER.FIELDS (DATE FROM SENDER REPLY-TO TO CC SUBJECT MESSAGE-ID IN-REPLY-TO REFERENCES LIST-ID IMPORTANCE CONTENT-TYPE)] {31}\nMessage-ID: <a@example.org>\n\n)\n{tag} OK FETCH completed\n"),
            ("SELECT \"INBOX\"", "* FLAGS (\\Deleted \\Seen)\n* 2 EXISTS\n* OK [UIDVALIDITY 7]\n* OK [UIDNEXT 9]\n{tag} OK [READ-WRITE] SELECT completed (took 2 ms)\n"),
            (
                "UID STORE 3 +FLAGS (\\Deleted)",
                "* 1 FETCH (UID 3 FLAGS (\\Seen \\Deleted))\n{tag} OK STORE completed\n",
            ),
            ("UID EXPUNGE 3", "* 1 EXPUNGE\n* 1 EXISTS\n{tag} OK EXPUNGE completed\n"),
        ],
    )
    .await;
    assert_eq!(connection.sync_level(), SyncLevel::Plain);
    assert!(!connection.can(Feature::Move));
    let folders = connection.folders().await.unwrap();
    // It gives no roles: whoever uses this has to know the names.
    assert_eq!(
        folders
            .iter()
            .filter(|folder| folder.role.is_some())
            .count(),
        1
    );
    let inbox = inbox();
    let moved = connection
        .move_messages(at(&inbox), &uids([3]), &named("Deleted Messages"))
        .await
        .unwrap();
    assert_eq!(moved.done[0].1.unwrap().uid, uid(77));
    assert_eq!(connection.open_folder().unwrap().exists, 1);
}

#[tokio::test]
async fn yahoo() {
    let mut connection = sign_in(
        "* OK [CAPABILITY IMAP4rev1 SASL-IR AUTH=PLAIN AUTH=XOAUTH2 AUTH=OAUTHBEARER ID MOVE NAMESPACE XYMHIGHESTMODSEQ UIDPLUS LITERAL+ CHILDREN UNSELECT X-MSG-EXT OBJECTID IDLE ENABLE CONDSTORE UIDONLY MESSAGELIMIT=1000] IMAP4rev1 Hello",
        &[
            (
                "AUTHENTICATE PLAIN",
                "{tag} OK AUTHENTICATE completed - Mailbox size in bytes is 2048\n",
            ),
            (
                "CAPABILITY",
                "* CAPABILITY IMAP4rev1 ID MOVE NAMESPACE XYMHIGHESTMODSEQ UIDPLUS LITERAL+ CHILDREN UNSELECT X-MSG-EXT OBJECTID IDLE ENABLE CONDSTORE MESSAGELIMIT=1000\n{tag} OK CAPABILITY completed\n",
            ),
            ("NAMESPACE", "* NAMESPACE ((\"\" \"/\")) NIL NIL\n{tag} OK NAMESPACE completed\n"),
            (
                "LIST",
                "* LIST (\\Junk \\HasNoChildren) \"/\" \"Bulk\"\n* LIST (\\Drafts \\HasNoChildren) \"/\" \"Draft\"\n\
                 * LIST (\\HasNoChildren) \"/\" \"Inbox\"\n{tag} OK LIST completed\n",
            ),
            (
                "SELECT \"INBOX\"",
                "* 1 EXISTS\n* 0 RECENT\n* OK [UIDVALIDITY 7] UIDs valid\n* OK [UIDNEXT 3] Predicted next UID\n\
                 * FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft $Forwarded $Junk $NotJunk)\n\
                 * OK [PERMANENTFLAGS ()] No permanent flags permitted\n* OK [MAILBOXID (1)] Ok\n\
                 * OK [HIGHESTMODSEQ 5]\n{tag} OK [READ-WRITE] SELECT completed; now in selected state\n",
            ),
            (
                "EMAILID THREADID",
                "* 1 FETCH (UID 2 FLAGS (\\Seen) EMAILID (M1) THREADID (T1) MODSEQ (4) RFC822.SIZE 100 INTERNALDATE \" 1-Dec-2025 10:00:00 +0000\" BODYSTRUCTURE (\"text\" \"html\" (\"charset\" \"utf-8\") NIL NIL \"quoted-printable\" 50 2 NIL NIL NIL NIL) BODY[HEADER.FIELDS (DATE)] {2}\n\n)\n{tag} OK UID FETCH completed\n",
            ),
        ],
    )
    .await;
    let folders = connection.folders().await.unwrap();
    let roles: Vec<_> = folders.iter().map(|folder| folder.role).collect();
    assert_eq!(roles.len(), 3);
    assert!(roles.contains(&Some(Role::Inbox)) && roles.contains(&Some(Role::Junk)));
    let inbox = inbox();
    let batch = connection.messages(at(&inbox), &uids([2])).await.unwrap();
    let message = &batch.found[0];
    assert_eq!(message.email_id.as_ref().unwrap().as_str(), "M1");
    assert!(message.flags.seen && message.received.is_some());
}

#[tokio::test]
async fn exchange() {
    let mut connection = sign_in(
        "* OK The Microsoft Exchange IMAP4 service is ready. [x]",
        &[
            (
                "CAPABILITY",
                "* CAPABILITY IMAP4 IMAP4rev1 AUTH=PLAIN AUTH=NTLM AUTH=GSSAPI SASL-IR UIDPLUS MOVE ID UNSELECT CHILDREN IDLE NAMESPACE LITERAL+\n{tag} OK CAPABILITY completed.\n",
            ),
            ("AUTHENTICATE PLAIN", "{tag} OK AUTHENTICATE completed.\n"),
            (
                "CAPABILITY",
                "* CAPABILITY IMAP4 IMAP4rev1 AUTH=PLAIN AUTH=NTLM AUTH=GSSAPI SASL-IR UIDPLUS MOVE ID UNSELECT CLIENTACCESSRULES CLIENTNETWORKPRESENCELOCATION BACKENDAUTHENTICATE CHILDREN IDLE NAMESPACE LITERAL+\n{tag} OK CAPABILITY completed.\n",
            ),
            (
                "SELECT \"INBOX\"",
                "* 1 EXISTS\n* 0 RECENT\n* FLAGS (\\Seen \\Answered \\Flagged \\Deleted \\Draft $MDNSent)\n\
                 * OK [PERMANENTFLAGS (\\Seen \\Answered \\Flagged \\Deleted \\Draft $MDNSent)] Permanent flags\n\
                 * OK [UNSEEN 1] Is the first unseen message\n* OK [UIDVALIDITY 7] UIDVALIDITY value\n\
                 * OK [UIDNEXT 5] The next unique identifier value\n{tag} OK [READ-WRITE] SELECT completed.\n",
            ),
            (
                "UID FETCH 4",
                "* 1 FETCH (UID 4 FLAGS () INTERNALDATE \"17-Dec-2025 10:00:00 +0000\" RFC822.SIZE 900 BODYSTRUCTURE (((\"text\" \"plain\" (\"charset\" \"us-ascii\") NIL NIL \"7bit\" 9 1 NIL NIL NIL NIL)(\"text\" \"html\" (\"charset\" \"us-ascii\") NIL NIL \"7bit\" 9 1 NIL NIL NIL NIL) \"alternative\" (\"boundary\" \"b\") NIL NIL)(\"application\" \"pdf\" (\"name\" \"a.pdf\") NIL \"a.pdf\" \"base64\" 90 NIL (\"attachment\" (\"filename\" \"a.pdf\" \"size\" \"66\")) NIL NIL) \"mixed\" (\"boundary\" \"c\") NIL \"en-US\") BODY[HEADER.FIELDS (DATE)] {2}\n\n)\n{tag} OK FETCH completed.\n",
            ),
            ("UID MOVE 4 \"Deleted Items\"", "* OK [COPYUID 12 4 9]\n* 1 EXPUNGE\n* 0 EXISTS\n{tag} OK MOVE completed.\n"),
        ],
    )
    .await;
    assert_eq!(connection.sync_level(), SyncLevel::Plain);
    let inbox = inbox();
    let batch = connection.messages(at(&inbox), &uids([4])).await.unwrap();
    let structure = batch.found[0].structure.as_ref().unwrap();
    let paths: Vec<_> = structure
        .parts()
        .iter()
        .filter_map(|part| part.path.as_ref())
        .map(my_mail_imap::PartPath::as_str)
        .collect();
    assert_eq!(paths, ["1", "1.1", "1.2", "2"]);
    let moved = connection
        .move_messages(at(&inbox), &uids([4]), &named("Deleted Items"))
        .await
        .unwrap();
    assert_eq!(moved.done[0].1.unwrap().uid, uid(9));
}
