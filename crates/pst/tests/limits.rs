//! Files that ask for more than any real one: work, output and memory end, and it is said where they did.

#![expect(clippy::unwrap_used, reason = "the helpers of tests")]

mod maker;
mod support;

use std::io::{self, Cursor};

use maker::{
    Attachment, Coding, File, Folder, Layout, Made, Message, Val, What, mend, props, text,
};
use my_mail_pst::{
    FolderId, Limits, LossKind, MessageError, MessageId, Options, Pst, PstError, Role, Step,
};
use support::{mail, next, open, read, written};

const INBOX: u32 = 0x500 << 5 | 2;

fn first() -> MessageId {
    MessageId::from_number(0x10000 << 5 | 4)
}

fn second() -> MessageId {
    MessageId::from_number(0x10001 << 5 | 4)
}

fn holding(messages: impl IntoIterator<Item = Message>) -> File {
    let folder = Folder::new(0x500, "Inbox").messages(messages);
    let mut file = File::new(Layout::Unicode, Coding::None).folders([folder]);
    file.is_shared = true;
    file
}

fn file(name: &str, data: Vec<u8>) -> Attachment {
    Attachment {
        props: props([
            (0x3705, Val::I32(1)),
            (0x3707, text(name)),
            (0x3701, Val::Bin(data)),
        ]),
        ..Attachment::default()
    }
}

fn attached(message: Message) -> Attachment {
    Attachment {
        props: props([(0x3705, Val::I32(5)), (0x3001, text("m"))]),
        message: Some(Box::new(message)),
        is_missing: false,
    }
}

fn unlisted(message: Message) -> Message {
    Message {
        is_unlisted: true,
        ..message
    }
}

/// Destroys the top of the tree of nodes, so that everything has to be looked for.
fn without_top(made: &mut Made) {
    let mut parts = made.parts.iter();
    let top = parts
        .rfind(|part| matches!(part.what, What::NodePage(1..)))
        .unwrap();
    let range = usize::try_from(top.range.start).unwrap()..usize::try_from(top.range.end).unwrap();
    made.bytes[range].fill(0);
}

#[test]
fn a_file_is_encoded_once_however_deep_it_lies() {
    let content = 200_000 * 20;
    let mut message = mail("Innermost");
    message.attachments = (0..20).map(|_| file("a.bin", vec![7; 200_000])).collect();
    for depth in 0..15 {
        let mut outer = mail(&depth.to_string());
        // Says that it is signed or encrypted, and is not.
        outer.props.insert(0x001a, text("IPM.Note.SMIME"));
        outer.attachments = vec![attached(message)];
        message = outer;
    }
    let (told, message) = written(&mut open(holding([message]).make().bytes), first());
    assert_eq!(told.losses, []);
    assert!(message.len() < content * 3 / 2, "{}", message.len());
    let mime = read(&message);
    assert_eq!(
        mime.parts().filter(|part| part.message().is_some()).count(),
        15
    );
}

#[test]
fn a_small_file_gives_no_large_message() {
    let mut large = mail("Large");
    large.attachments = (0..70).map(|_| file("a.bin", vec![7; 1_000_000])).collect();
    let bytes = holding([large, mail("Small")]).make().bytes;
    assert!(bytes.len() < 500_000);
    let mut pst = open(bytes);
    let told = pst.write_message(first(), &mut io::sink());
    assert!(matches!(told, Err(MessageError::TooLarge)), "{told:?}");
    // The next one is not touched by it.
    assert!(pst.write_message(second(), &mut io::sink()).is_ok());
}

#[test]
fn the_caller_says_how_much_may_come_out() {
    let mut large = mail("Large");
    large.attachments = vec![file("a.bin", vec![7; 100_000])];
    let bytes = holding([large, mail("Small")]).make().bytes;
    let with = |message, total| {
        let options = Options {
            limits: Limits { message, total },
            ..Options::default()
        };
        Pst::open(Cursor::new(bytes.clone()), options).unwrap()
    };
    let size = |id| {
        with(u64::MAX, u64::MAX)
            .write_message(id, &mut io::sink())
            .unwrap()
            .size
    };
    let (large, small) = (size(first()), size(second()));

    let mut pst = with(large - 1, u64::MAX);
    let told = pst.write_message(first(), &mut io::sink());
    assert!(matches!(told, Err(MessageError::TooLarge)));
    assert!(
        with(large, u64::MAX)
            .write_message(first(), &mut io::sink())
            .is_ok()
    );

    let mut pst = with(u64::MAX, large + small);
    assert_eq!(pst.left_in_all(), large + small);
    pst.write_message(second(), &mut io::sink()).unwrap();
    assert_eq!(pst.left_in_all(), large);
    pst.write_message(second(), &mut io::sink()).unwrap();
    let told = pst.write_message(first(), &mut io::sink());
    assert!(matches!(told, Err(MessageError::TotalReached)));
    // What came out of one that failed is on the disk too.
    let mut pst = with(large - 1, u64::MAX);
    let before = pst.left_in_all();
    pst.write_message(first(), &mut io::sink()).unwrap_err();
    let used = before - pst.left_in_all();
    assert!(used > large / 2 && used < large, "{used} of {large}");
    // When both limits are the same, the one that ends everything is named.
    let mut pst = with(large - 1, large - 1);
    let told = pst.write_message(first(), &mut io::sink());
    assert!(matches!(told, Err(MessageError::TotalReached)));
}

#[test]
fn many_messages_that_share_a_file_end_too() {
    let mut message = mail("Same");
    message.attachments = vec![file("a.bin", vec![7; 4_000_000])];
    let bytes = holding((0..300).map(|_| message.clone())).make().bytes;
    let most = bytes.len() as u64 * 8 + (1 << 30);
    let mut pst = open(bytes);
    assert_eq!(pst.left_in_all(), most);
    let mut sum = 0;
    let end = (0..300).find_map(|index| {
        let id = MessageId::from_number((0x10000 + index) << 5 | 4);
        match pst.write_message(id, &mut io::sink()) {
            Ok(told) => {
                sum += told.size;
                None
            }
            Err(error) => Some(error),
        }
    });
    assert!(matches!(end, Some(MessageError::TotalReached)));
    assert!(sum <= most);
}

#[test]
fn work_that_is_used_up_is_a_place_to_go_on() {
    let messages = (0..90_000).map(|number| mail(&number.to_string()));
    let lost = (0..5).map(|number| unlisted(mail(&format!("lost {number}"))));
    let mut made = holding(messages.chain(lost)).make();
    without_top(&mut made);
    let mut pst = open(made.bytes);
    let contents = pst.contents().unwrap();
    assert!(contents.is_complete && contents.is_damaged);
    let found = contents.folders.last().unwrap();
    assert_eq!((found.role, found.items), (Some(Role::Found), 5));

    let (mut after, mut pauses, mut subjects) = (None, 0, Vec::new());
    loop {
        match pst.next_message(FolderId::FOUND, after).unwrap() {
            Step::Message(entry) => {
                after = Some(entry.id);
                subjects.push(entry.subject.unwrap());
            }
            Step::Pause(place) => {
                assert!(after.is_none_or(|after| after < place));
                after = Some(place);
                pauses += 1;
            }
            Step::End => break,
        }
    }
    assert_eq!(subjects, ["lost 0", "lost 1", "lost 2", "lost 3", "lost 4"]);
    // This file is large enough for the work to end on the way; without that nothing is tested here.
    assert!(pauses > 0);
}

#[test]
fn contents_that_are_not_complete_say_so() {
    // 1500 folders that all show the same list of 30,000 messages, none of which is there.
    let rows = (0..30_000).map(|_| Message {
        is_missing: true,
        ..mail("a")
    });
    let mut file = holding(rows);
    let list = 0x500 << 5 | 0xe;
    for index in 0x600..0x600 + 1500 {
        file.folders.push(Folder::new(index, "k"));
        file.same.push((index << 5 | 0xe, list));
    }
    let mut pst = open(file.make().bytes);
    let contents = pst.contents().unwrap();
    assert!(!contents.is_complete && contents.is_damaged);
    assert!(contents.folders.len() > 1 && contents.folders.len() < 1500);
    assert_eq!(contents.folders[0].items, 30_000);
    // A folder that was not reached is not one without messages.
    let known = contents.folders.iter().map(|own| own.id.number());
    let known = known.collect::<std::collections::HashSet<_>>();
    let missing = (0x600..0x600 + 1500).map(|index| index << 5 | 2);
    let missing = missing.filter(|id| !known.contains(id)).collect::<Vec<_>>();
    assert_ne!(missing, [0_u32; 0]);
    for id in [missing[0], missing[missing.len() - 1]] {
        let told = pst.next_message(FolderId::from_number(id), None);
        assert!(matches!(told, Err(PstError::TooMuchWork)), "{told:?}");
    }
    // What is known of it can be read.
    let entry = next(&mut pst, FolderId::from_number(INBOX), None).unwrap();
    assert!(entry.is_some());
}

#[test]
fn a_folder_that_is_named_again_is_one() {
    let mut file = File::new(Layout::Unicode, Coding::None);
    let inside = [Folder::new(0x510, "A"), Folder::new(0x511, "B")];
    file.folders = vec![Folder::new(0x500, "Outer").folders(inside)];
    // Each of the two says that both are in it.
    for index in [0x510, 0x511] {
        file.same.push((index << 5 | 0xd, 0x500 << 5 | 0xd));
    }
    let contents = open(file.make().bytes).contents().unwrap();
    let outer = Some(FolderId::from_number(INBOX));
    let folders = contents
        .folders
        .iter()
        .map(|own| (own.name.as_str(), own.parent));
    assert_eq!(
        folders.collect::<Vec<_>>(),
        [("Outer", None), ("A", outer), ("B", outer)]
    );
    assert!(contents.is_damaged && contents.is_complete);
}

#[test]
fn a_folder_that_is_found_with_its_folders_is_one() {
    let mut file = File::new(Layout::Unicode, Coding::None);
    let inside = Folder::new(0x510, "A").folders([Folder::new(0x511, "B")]);
    file.folders = vec![Folder::new(0x500, "Outer").folders([inside])];
    let mut made = file.make();
    let list = made
        .parts
        .iter()
        .rfind(|part| part.node == (0x500 << 5 | 0xd));
    let list = usize::try_from(list.unwrap().range.start).unwrap();
    made.bytes[list..list + 8].fill(0);
    let contents = open(made.bytes).contents().unwrap();
    let folders = contents
        .folders
        .iter()
        .map(|own| (own.name.as_str(), own.parent));
    let outer = Some(FolderId::from_number(INBOX));
    let a = Some(FolderId::from_number(0x510 << 5 | 2));
    assert_eq!(
        folders.collect::<Vec<_>>(),
        [("Outer", None), ("A", outer), ("B", a)]
    );
    assert!(contents.is_damaged);
}

#[test]
fn a_name_that_is_none_is_left_out() {
    let mut folder = Folder::new(0x500, "a");
    folder.props.insert(0x3001, text(&"n".repeat(5000)));
    let mut message = mail(&"s".repeat(5000));
    message.attachments = vec![Attachment {
        is_missing: true,
        ..file(&"f".repeat(5000), Vec::new())
    }];
    let folder = folder.messages([message]);
    let bytes = File::new(Layout::Unicode, Coding::None)
        .folders([folder])
        .make()
        .bytes;
    let mut pst = open(bytes);
    let contents = pst.contents().unwrap();
    assert_eq!(
        (
            contents.folders[0].name.len(),
            contents.folders[0].is_damaged
        ),
        (0, true)
    );
    let entry = next(&mut pst, contents.folders[0].id, None)
        .unwrap()
        .unwrap();
    assert_eq!(entry.subject.map(|own| own.len()), Some(1000));
    let (told, message) = written(&mut pst, first());
    let file = told.losses.iter().find(|loss| loss.what == LossKind::File);
    assert_eq!(file.unwrap().name.as_ref().map(String::len), Some(250));
    // Of a subject the longest one possible is there, and the rest is told.
    assert_eq!(read(&message).message().subject().as_str().len(), 998);
    let subject = told
        .losses
        .iter()
        .find(|loss| loss.what == LossKind::Details);
    assert_eq!(subject.unwrap().name.as_deref(), Some("Subject"));
}

#[test]
fn a_disk_that_fails_once_costs_no_message() {
    let messages = (0..40).map(|number| mail(&number.to_string()));
    let mut file = holding(messages);
    file.is_shared = false;
    file.page_entries = 6;
    let mut made = file.make();
    without_top(&mut made);
    // The list of the folder is gone too: its messages are found by the leaves alone.
    let list = made
        .parts
        .iter()
        .rfind(|part| part.node == (0x500 << 5 | 0xe) && part.what == What::Data);
    let list = usize::try_from(list.unwrap().range.start).unwrap();
    made.bytes[list..list + 64].fill(0);
    support::fail_once_everywhere(&made.bytes, FolderId::from_number(INBOX), 40);
}

/// Counts what is read.
struct Counted(Cursor<Vec<u8>>, std::rc::Rc<std::cell::Cell<u64>>);

impl io::Read for Counted {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.0.read(buffer)?;
        self.1.set(self.1.get() + count as u64);
        Ok(count)
    }
}

impl io::Seek for Counted {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

#[test]
fn files_are_read_once() {
    let size = 20_000_000;
    let with_file = |mut message: Message| {
        message.attachments = vec![Attachment {
            props: props([
                (0x3705, Val::I32(1)),
                (0x3707, text("a.bin")),
                (0x3701, Val::Fill(size)),
            ]),
            ..Attachment::default()
        }];
        message
    };
    let mut outer = mail("Outer");
    outer.attachments = vec![attached(with_file(mail("Inner")))];
    for message in [with_file(mail("Large")), outer] {
        let count = std::rc::Rc::default();
        let disk = Counted(
            Cursor::new(holding([message]).make().bytes),
            std::rc::Rc::clone(&count),
        );
        let mut pst = Pst::open(disk, Options::default()).unwrap();
        let told = pst.write_message(first(), &mut io::sink()).unwrap();
        assert!(told.has_made_number);
        assert!(
            count.get() > size && count.get() < size * 5 / 4,
            "{}",
            count.get()
        );
    }
}

#[test]
fn html_that_would_take_long_is_read_in_a_plainer_way() {
    let html = |size: usize| {
        let mut message = mail("a");
        message.props.remove(&0x1000);
        let text = "<style>x</style><p>gr&uuml;n &amp; more".repeat(size / 40);
        message.props.insert(0x1013, Val::Bin(text.into_bytes()));
        message
    };
    let plain = |message: Message| {
        let (told, message) = written(&mut open(holding([message]).make().bytes), first());
        assert_eq!(told.losses, []);
        let mime = read(&message);
        let parts = mime
            .parts()
            .filter(|part| part.media_type().as_str() == "text/plain");
        parts
            .map(|part| part.text().unwrap().text)
            .collect::<Vec<_>>()
    };
    assert!(plain(html(1000))[0].starts_with("grün & more"));
    // Both together are too much, so the second one is made without looking closely.
    let mut two = html(500_000);
    two.attachments = (0..9).map(|_| attached(html(500_000))).collect();
    let texts = plain(two);
    assert!(texts[0].starts_with("grün & more"));
    assert!(
        texts[9].trim_start().starts_with("gr&uuml;n & more"),
        "{:.40}",
        texts[9]
    );
}

#[test]
fn numbers_out_of_their_range_are_no_part_of_a_tree() {
    let build = || {
        let mut file = holding((0..60).map(|number| mail(&number.to_string())));
        file.page_entries = 5;
        file.make()
    };
    // The last number of a leaf is that of the last one of the next leaf, and nothing but the leaves says what is in the
    // folder. Going on after that number would skip the four before it.
    let mut made = build();
    let list = made
        .parts
        .iter()
        .rfind(|part| part.node == (0x500 << 5 | 0xe));
    let list = usize::try_from(list.unwrap().range.start).unwrap();
    made.bytes[list..list + 8].fill(0);
    let nid = |bytes: &[u8], at: usize| u32::from_le_bytes(*bytes[at..].first_chunk().unwrap());
    let leaves = made
        .parts
        .iter()
        .filter(|part| part.what == What::NodePage(0));
    let leaves = leaves.map(|part| usize::try_from(part.range.start).unwrap());
    // Of messages only.
    let leaves =
        leaves.filter(|leaf| (0..5).all(|own| nid(&made.bytes, leaf + own * 32) & 0x1f == 4));
    let leaves = leaves.collect::<Vec<_>>();
    let other = nid(&made.bytes, leaves[4] + 4 * 32).to_le_bytes();
    made.bytes[leaves[3] + 4 * 32..][..4].copy_from_slice(&other);
    mend(&mut made, Layout::Unicode);
    let mut pst = open(made.bytes);
    let contents = pst.contents().unwrap();
    assert!(contents.is_damaged);
    assert_eq!(contents.mail(), 59);
    assert_eq!(
        support::all(&mut pst, FolderId::from_number(INBOX)).len(),
        59
    );

    // A page that says another level than its parent.
    let mut made = build();
    let inner = made
        .parts
        .iter()
        .filter(|part| part.what == What::NodePage(1));
    let inner = usize::try_from(inner.clone().next().unwrap().range.start).unwrap();
    assert_eq!(made.bytes[inner + 491], 1);
    made.bytes[inner + 491] = 3;
    mend(&mut made, Layout::Unicode);
    let contents = open(made.bytes).contents().unwrap();
    assert!(contents.is_damaged);
    assert_eq!(contents.mail(), 60);
}

#[test]
fn a_row_out_of_its_range_is_no_part_of_a_list() {
    // More rows than one piece of the heap has, so there is an index above them.
    let build = || {
        let mut file = holding((0..1000).map(|number| mail(&number.to_string())));
        file.is_shared = false;
        file.make()
    };
    let mut made = build();
    let sound = open(made.bytes.clone()).contents().unwrap();
    assert!(!sound.is_damaged && sound.mail() == 1000);
    // The last number before the next piece of rows, wherever it stands in the list's blocks.
    let last = 3580 / 8 - 1;
    let wanted = [(0x10000 + last) << 5 | 4_u32, last]
        .map(u32::to_le_bytes)
        .concat();
    let blocks = made
        .parts
        .iter()
        .filter(|part| part.node == (0x500 << 5 | 0xe) && part.what == What::Data);
    let at = blocks.clone().find_map(|part| {
        let range =
            usize::try_from(part.range.start).unwrap()..usize::try_from(part.range.end).unwrap();
        let place = made.bytes[range.clone()]
            .windows(8)
            .position(|own| own == wanted)?;
        Some(range.start + place)
    });
    let at = at.unwrap();
    made.bytes[at..at + 4].copy_from_slice(&0x7ff_ffc4_u32.to_le_bytes());
    mend(&mut made, Layout::Unicode);
    let contents = open(made.bytes).contents().unwrap();
    // The list is broken, and the messages are found by their nodes.
    assert!(contents.folders[0].is_damaged);
    assert_eq!(contents.mail(), 1000);
}

#[test]
fn a_loss_of_people_is_told() {
    let mut message = mail("a");
    let mut broken = support::recipient(1, "Kim", "kim@example.net");
    broken.insert(0x3001, Val::Dangling(0x1f));
    broken.insert(0x3003, Val::Dangling(0x1f));
    message.recipients.push(broken);
    let (told, message) = written(&mut open(holding([message]).make().bytes), first());
    assert_eq!(told.losses.len(), 1);
    assert_eq!(told.losses[0].what, LossKind::People);
    assert_eq!(read(&message).message().to().mailboxes.len(), 1);
}

#[test]
fn people_without_their_table_are_told() {
    let losses = |to: Option<Val>| {
        let mut message = mail("a");
        message.recipients.clear();
        message.props.extend(to.map(|to| (0x0e04, to)));
        let (told, _) = written(&mut open(holding([message]).make().bytes), first());
        told.losses.iter().map(|loss| loss.what).collect::<Vec<_>>()
    };
    assert_eq!(losses(Some(text("Alex Novak; Kim"))), [LossKind::People]);
    assert_eq!(losses(Some(text(""))), []);
    assert_eq!(losses(None), []);
}
