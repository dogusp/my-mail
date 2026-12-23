//! Damaged files: they give what they can, and what they cannot give is named.

#![expect(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

mod maker;
mod support;

use std::collections::BTreeMap;
use std::io::{Cursor, Write};

use maker::{
    Attachment, Coding, File, Folder, LAYOUTS, Layout, Made, Message, Part, Val, What, mend, props,
    text,
};
use my_mail_pst::{
    Damage, FolderId, FolderKind, LossKind, MessageError, MessageId, Options, Pst, PstError, Role,
};
use proptest::prelude::*;
use support::{all, mail, next, open};

const INBOX: u32 = 0x500 << 5 | 2;
const PROJECTS: u32 = 0x501 << 5 | 2;

/// Two folders, one in the other, with ten and five messages; every third has a file.
fn file(layout: Layout) -> File {
    let messages = |start: u32, count: u32| {
        (start..start + count).map(|number| {
            let mut message = mail(&format!("Number {number}"));
            if number % 3 == 0 {
                message.attachments.push(Attachment {
                    props: props([
                        (0x3705, Val::I32(1)),
                        (0x3707, text(&format!("{number}.bin"))),
                        (0x3701, Val::Fill(20_000)),
                    ]),
                    ..Attachment::default()
                });
            }
            message
        })
    };
    let projects = Folder::new(0x501, "Projects").messages(messages(100, 5));
    let mut file = File::new(layout, Coding::Permute).folders([Folder::new(0x500, "Inbox")
        .messages(messages(0, 10))
        .folders([projects])]);
    file.page_entries = 6;
    file
}

/// Everything a file gives.
#[derive(Debug, Default, PartialEq, Eq)]
struct Given {
    is_damaged: bool,
    /// The folders by their number: name, and how many are said to be in each.
    folders: BTreeMap<u32, (String, u64)>,
    /// The messages that came out whole, by their number.
    whole: BTreeMap<u32, Vec<u8>>,
    /// Those with a loss, or not at all.
    lost: BTreeMap<u32, Vec<LossKind>>,
}

/// Reads all of a file as an import does, and checks what always holds: as many messages are named as were
/// counted, and each comes out or is told.
fn everything(bytes: Vec<u8>) -> Given {
    let mut given = Given::default();
    let mut pst = match Pst::open(Cursor::new(bytes), Options::default()) {
        Ok(pst) => pst,
        Err(error) => {
            assert!(!matches!(error, PstError::Read(_)));
            return given;
        }
    };
    if pst.about().has_password {
        return given;
    }
    let contents = match pst.contents() {
        Ok(contents) => contents,
        Err(error) => {
            assert!(matches!(error, PstError::NoFolders), "{error:?}");
            return given;
        }
    };
    given.is_damaged = contents.is_damaged;
    for folder in &contents.folders {
        let entries = all(&mut pst, folder.id);
        assert_eq!(entries.len() as u64, folder.items, "{folder:?}");
        assert!(entries.is_sorted_by(|a, b| a.id < b.id));
        given
            .folders
            .insert(folder.id.number(), (folder.name.clone(), folder.items));
        for entry in entries {
            let mut out = Vec::new();
            match pst.write_message(entry.id, &mut out) {
                Ok(told) if told.losses.is_empty() => {
                    given.whole.insert(entry.id.number(), out);
                }
                Ok(told) => {
                    let losses = told.losses.iter().map(|loss| loss.what).collect();
                    given.lost.insert(entry.id.number(), losses);
                }
                Err(
                    MessageError::Damaged(_) | MessageError::NotMail(_) | MessageError::TooLarge,
                ) => {
                    given.lost.insert(entry.id.number(), Vec::new());
                }
                Err(error) => panic!("{error:?}"),
            }
        }
    }
    given
}

fn wipe(made: &Made, part: &Part) -> Vec<u8> {
    let mut bytes = made.bytes.clone();
    let range =
        usize::try_from(part.range.start).unwrap()..usize::try_from(part.range.end).unwrap();
    bytes[range].fill(0);
    bytes
}

#[test]
fn every_part_can_be_gone() {
    for layout in LAYOUTS {
        let made = file(layout).make();
        let sound = everything(made.bytes.clone());
        assert_eq!((sound.whole.len(), sound.lost.len()), (15, 0));
        assert!(!sound.is_damaged);
        for part in &made.parts {
            let given = everything(wipe(&made, part));
            let what = format!("{layout:?} {part:?}");
            for (id, message) in &given.whole {
                assert_eq!(
                    sound.whole.get(id),
                    Some(message),
                    "{what}: another message"
                );
            }
            let missing = 15 - given.whole.len();
            match (part.what, part.node & 0x1f) {
                (What::Header, _) => assert_eq!(given, Given::default()),
                // The leaves are found without what is above them.
                (What::BlockPage(level) | What::NodePage(level), _) if level > 0 => {
                    assert_eq!(given.whole, sound.whole, "{what}");
                    assert_eq!(given.folders, sound.folders, "{what}");
                    assert!(given.is_damaged);
                }
                // A leaf has six nodes or blocks.
                (What::BlockPage(_) | What::NodePage(_), _) => {
                    assert!(missing <= 6, "{what}: {missing}");
                }
                // A message: this one, and no other.
                (_, 4) => {
                    assert_eq!(missing, 1, "{what}");
                    assert!(given.lost.contains_key(&part.node), "{what}");
                    assert_eq!(given.folders, sound.folders, "{what}");
                }
                // The tables of folders and the folders themselves: no message.
                _ => assert_eq!(given.whole, sound.whole, "{what}"),
            }
        }
    }
}

#[test]
fn every_part_can_have_a_wrong_byte() {
    for layout in LAYOUTS {
        let made = file(layout).make();
        let sound = everything(made.bytes.clone());
        for (index, part) in made.parts.iter().enumerate() {
            let size = usize::try_from(part.range.end - part.range.start).unwrap();
            for at in [[0, size / 3], [1, size - 17], [2, size - 9], [5, size - 1]][index % 4] {
                let mut changed = made.clone();
                changed.bytes[usize::try_from(part.range.start).unwrap() + at] ^= 0x15;
                let given = everything(changed.bytes.clone());
                let what = format!("{layout:?} {index} {part:?} {at}");
                // A checksum tells it: nothing that differs is taken for whole.
                for (id, message) in &given.whole {
                    assert_eq!(sound.whole.get(id), Some(message), "{what}");
                }
                // And where the checksum is right too, it ends well.
                mend(&mut changed, layout);
                everything(changed.bytes);
            }
        }
    }
}

#[test]
fn a_file_can_be_cut_off_anywhere() {
    for layout in LAYOUTS {
        let made = file(layout).make();
        let sound = everything(made.bytes.clone());
        for part in &made.parts {
            let end = usize::try_from(part.range.start).unwrap() + 40;
            let bytes = made.bytes[..end].to_vec();
            if let Ok(pst) = Pst::open(Cursor::new(bytes.clone()), Options::default()) {
                assert!(pst.about().is_cut_off);
            }
            let given = everything(bytes);
            for (id, message) in &given.whole {
                assert_eq!(sound.whole.get(id), Some(message));
            }
        }
        // The trees are at the end of these files. Without them nothing is known, but no page is taken for one.
        let start = made
            .parts
            .iter()
            .find(|part| matches!(part.what, What::BlockPage(_)))
            .unwrap();
        let bytes = made.bytes[..usize::try_from(start.range.start).unwrap()].to_vec();
        assert_eq!(everything(bytes), Given::default());
    }
}

#[test]
fn a_loss_has_a_name() {
    let made = file(Layout::Unicode).make();
    // The first message of the inbox, which has a file.
    let id = 0x10000 << 5 | 4;
    let own = made
        .parts
        .iter()
        .filter(|part| part.node == id && part.what == What::Data);
    let own = own.collect::<Vec<_>>();
    // Its properties are written last, its file first.
    let mut pst = open(wipe(&made, own.last().unwrap()));
    let folder = pst.contents().unwrap().folders[0].id;
    let entry = next(&mut pst, folder, None).unwrap().unwrap();
    assert_eq!(entry.subject.as_deref(), Some("Number 0"));
    assert!(entry.date.is_some());
    let told = pst.write_message(entry.id, &mut Vec::new());
    assert!(matches!(told, Err(MessageError::Damaged(Damage::Block))));

    let whole = own
        .iter()
        .filter(|part| part.range.end - part.range.start == 8192);
    let blocks = whole.collect::<Vec<_>>();
    assert_eq!(blocks.len(), 2);
    for (index, block) in blocks.into_iter().enumerate() {
        let mut out = Vec::new();
        let told = open(wipe(&made, block))
            .write_message(entry.id, &mut out)
            .unwrap();
        let loss = &told.losses[0];
        // Without its first bytes a file is none.
        let expected = if index == 0 {
            LossKind::File
        } else {
            LossKind::FileEnd
        };
        assert_eq!(
            (told.losses.len(), loss.what, loss.name.as_deref()),
            (1, expected, Some("0.bin"))
        );
        let mime = support::read(&out);
        let start = mime
            .parts()
            .find(|part| part.disposition().is_some())
            .map(|part| part.decode());
        assert_eq!(start.map(|start| start.len()), (index == 1).then_some(8176));
    }
}

#[test]
fn a_wrong_checksum_makes_doubtful() {
    let mut made = file(Layout::Unicode).make();
    let id = 0x10001 << 5 | 4;
    let part = made
        .parts
        .iter()
        .rfind(|part| part.node == id && part.what == What::Data)
        .unwrap();
    // The filling behind the data is not covered, the checksum itself is.
    made.bytes[usize::try_from(part.range.end).unwrap() - 12] ^= 1;
    let given = everything(made.bytes);
    assert_eq!(given.lost, BTreeMap::from([(id, vec![LossKind::Doubtful])]));
}

#[test]
fn messages_without_a_folder_are_found_in_damaged_files_only() {
    let mut own = file(Layout::Unicode);
    own.folders[0].messages.push(Message {
        is_unlisted: true,
        ..mail("No row")
    });
    own.folders[0].messages.push(Message {
        parent: Some(0x777 << 5 | 2),
        is_unlisted: true,
        ..mail("No folder")
    });
    own.outside = vec![Folder::new(0x600, "Search Root").messages([Message {
        is_unlisted: true,
        ..mail("Not shown")
    }])];
    let mut made = own.make();
    let mut pst = open(made.bytes.clone());
    assert!(
        pst.contents()
            .unwrap()
            .folders
            .iter()
            .all(|folder| folder.role != Some(Role::Found))
    );

    let top = made
        .parts
        .iter()
        .rfind(|part| matches!(part.what, What::NodePage(1..)))
        .unwrap()
        .clone();
    made.bytes = wipe(&made, &top);
    let mut pst = open(made.bytes);
    let contents = pst.contents().unwrap();
    let found = contents.folders.last().unwrap();
    assert_eq!(
        (found.id, found.role, found.items),
        (FolderId::FOUND, Some(Role::Found), 2)
    );
    assert_eq!((found.name.as_str(), found.kind), ("", FolderKind::Mail));
    let entries = all(&mut pst, FolderId::FOUND);
    let subjects = entries
        .iter()
        .map(|own| own.subject.as_deref().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(subjects, ["No row", "No folder"]);
}

#[test]
fn a_message_the_list_names_and_that_is_gone_is_told() {
    let mut own = file(Layout::Unicode);
    own.folders[0].messages.push(Message {
        is_missing: true,
        ..mail("Gone")
    });
    let mut pst = open(own.make().bytes);
    let folder = pst.contents().unwrap().folders[0].id;
    let entry = all(&mut pst, folder).pop().unwrap();
    assert_eq!(entry.subject.as_deref(), Some("Gone"));
    let told = pst.write_message(entry.id, &mut Vec::new());
    assert!(matches!(
        told,
        Err(MessageError::Damaged(Damage::MissingNode))
    ));
}

#[test]
fn broken_tables_and_folders_are_made_up_for() {
    let made = file(Layout::Unicode).make();
    let gone = |node: u32| {
        let part = made
            .parts
            .iter()
            .rfind(|part| part.node == node && part.what == What::Data);
        open(wipe(&made, part.unwrap())).contents().unwrap()
    };
    let list = |contents: &my_mail_pst::Contents| {
        let folders = contents.folders.iter();
        folders
            .map(|own| (own.name.clone(), own.items, own.parent, own.is_damaged))
            .collect::<Vec<_>>()
    };
    let inbox = Some(FolderId::from_number(INBOX));
    let named = |name: &str| name.to_owned();
    // The list of its messages, the list of its folders, itself.
    let expected = [
        (INBOX & !0x1f | 0xe, "Inbox", true),
        (INBOX & !0x1f | 0xd, "Inbox", false),
        (INBOX, "", true),
    ];
    for (node, name, is_damaged) in expected {
        let contents = gone(node);
        assert!(contents.is_damaged);
        assert_eq!(
            list(&contents),
            [
                (named(name), 10, None, is_damaged),
                (named("Projects"), 5, inbox, false)
            ]
        );
    }
    // The folder above has no folder in its list any more, but those below it say where they are.
    let contents = gone(maker::TOP & !0x1f | 0xd);
    assert_eq!(list(&contents)[0], (named("Inbox"), 10, None, false));
    // Nothing says what is the top any more: everything is shown.
    let contents = gone(0x21);
    assert_eq!(contents.folders.len(), 3);
    assert_eq!(contents.mail(), 15);
}

/// Puts another copy of a page at the end of the file, with this number.
fn copy_page(made: &mut Made, page: &[u8], number: u64) {
    made.bytes.resize(made.bytes.len().next_multiple_of(512), 0);
    let at = made.bytes.len() as u64;
    let mut page = page.to_vec();
    page[504..512].copy_from_slice(&number.to_le_bytes());
    let mixed = at ^ number;
    let signature = u16::try_from((mixed >> 16 ^ mixed) & 0xffff).unwrap();
    page[498..500].copy_from_slice(&signature.to_le_bytes());
    let sum = maker::crc(&page[..496]);
    page[500..504].copy_from_slice(&sum.to_le_bytes());
    made.bytes.write_all(&page).unwrap();
}

#[test]
fn old_copies_of_a_page_bring_nothing_back() {
    let mut own = File::new(Layout::Unicode, Coding::Permute);
    let messages = [
        mail("Before"),
        Message {
            is_unlisted: true,
            ..mail("Deleted")
        },
        mail("After"),
    ];
    own.folders = vec![Folder::new(0x500, "Inbox").messages(messages)];
    // One leaf with all messages, so that the deleted one is not at its edge.
    own.page_entries = 10;
    let mut made = own.make();
    let deleted = 0x10001_u32 << 5 | 4;
    let place = |bytes: &[u8], part: &Part| {
        let start = usize::try_from(part.range.start).unwrap();
        let page = &bytes[start..start + 512];
        let index = (0..15).find(|index| page[index * 32..][..4] == deleted.to_le_bytes())?;
        Some((start, index))
    };
    let mut leaves = made
        .parts
        .iter()
        .filter(|part| part.what == What::NodePage(0));
    let (start, index) = leaves.find_map(|part| place(&made.bytes, part)).unwrap();
    let old = made.bytes[start..start + 512].to_vec();
    // The page as it is now has no such node.
    let count = usize::from(old[488]);
    made.bytes.copy_within(
        start + (index + 1) * 32..start + count * 32,
        start + index * 32,
    );
    made.bytes[start + 488] -= 1;
    mend(&mut made, Layout::Unicode);
    copy_page(&mut made, &old, 1);
    let top = made
        .parts
        .iter()
        .rfind(|part| matches!(part.what, What::NodePage(1..)))
        .unwrap()
        .clone();
    let bytes = wipe(&made, &top);
    let mut pst = open(bytes);
    let contents = pst.contents().unwrap();
    assert!(contents.is_damaged);
    assert_eq!(
        contents
            .folders
            .iter()
            .map(|own| own.items)
            .collect::<Vec<_>>(),
        [2]
    );

    // When the old copy is all there is, its messages are.
    made.bytes = wipe(&made, &top);
    made.bytes[start..start + 512].fill(0);
    let contents = open(made.bytes).contents().unwrap();
    assert_eq!(
        contents
            .folders
            .iter()
            .map(|own| own.items)
            .collect::<Vec<_>>(),
        [2, 1]
    );
}

#[test]
fn a_block_that_moved_is_found_by_another_leaf() {
    let mut made = file(Layout::Unicode).make();
    // A leaf says a wrong place for a block, an older one the right place.
    let leaves = made
        .parts
        .iter()
        .filter(|part| part.what == What::BlockPage(0))
        .cloned();
    let leaves = leaves.collect::<Vec<_>>();
    let sound = everything(made.bytes.clone());
    let start = usize::try_from(leaves[3].range.start).unwrap();
    let old = made.bytes[start..start + 512].to_vec();
    for entry in 0..usize::from(old[488]) {
        made.bytes[start + entry * 24 + 9] ^= 2;
    }
    mend(&mut made, Layout::Unicode);
    copy_page(&mut made, &old, 1);
    // Something else has to be broken before the whole file is searched.
    let top = made
        .parts
        .iter()
        .rfind(|part| matches!(part.what, What::BlockPage(1..)))
        .unwrap()
        .clone();
    let bytes = wipe(&made, &top);
    assert_eq!(everything(bytes.clone()).whole, sound.whole);
    support::fail_once_everywhere(&bytes, FolderId::from_number(INBOX), 10);
}

#[test]
fn a_damaged_copy_of_a_leaf_is_not_taken_for_a_newer_one() {
    let mut made = file(Layout::Unicode).make();
    let sound = everything(made.bytes.clone());
    // A copy that says it is the newest, and whose checksum tells that it is not what was written.
    let leaves = made
        .parts
        .iter()
        .filter(|part| part.what == What::NodePage(0));
    let first = 0x10000_u32 << 5 | 4;
    let leaf = leaves.map(|part| usize::try_from(part.range.start).unwrap());
    let mut leaf = leaf.filter(|start| {
        (0..6).any(|own| made.bytes[start + own * 32..][..4] == first.to_le_bytes())
    });
    let start = leaf.next_back().unwrap();
    let mut page = made.bytes[start..start + 512].to_vec();
    page[8..12].fill(0);
    copy_page(&mut made, &page, 0xf_fff0);
    let end = made.bytes.len();
    made.bytes[end - 12] ^= 1;
    let mut parts = made.parts.iter();
    let top = parts
        .rfind(|part| matches!(part.what, What::NodePage(1..)))
        .unwrap()
        .clone();
    assert_eq!(everything(wipe(&made, &top)).whole, sound.whole);
}

#[test]
fn a_signed_body_that_is_cut_is_told() {
    let mut data = b"Content-Type: multipart/signed; boundary=a\r\n\r\n--a\r\n".to_vec();
    data.resize(20_000, b'x');
    let mut message = mail("Signed");
    message
        .props
        .insert(0x001a, text("IPM.Note.SMIME.MultipartSigned"));
    message.attachments = vec![Attachment {
        props: props([(0x3705, Val::I32(1)), (0x3701, Val::Bin(data))]),
        ..Attachment::default()
    }];
    let folder = Folder::new(0x500, "Inbox").messages([message]);
    let made = File::new(Layout::Unicode, Coding::None)
        .folders([folder])
        .make();
    let id = MessageId::from_number(0x10000 << 5 | 4);
    let told = open(made.bytes.clone())
        .write_message(id, &mut Vec::new())
        .unwrap();
    assert_eq!(
        (told.body, told.losses.len()),
        (my_mail_pst::Body::Original, 0)
    );
    let blocks = made
        .parts
        .iter()
        .filter(|part| part.range.end - part.range.start == 8192);
    let second = blocks.clone().nth(1).unwrap();
    let told = open(wipe(&made, second))
        .write_message(id, &mut Vec::new())
        .unwrap();
    assert_eq!(told.body, my_mail_pst::Body::Original);
    assert_eq!(
        told.losses.iter().map(|loss| loss.what).collect::<Vec<_>>(),
        [LossKind::Text]
    );
}

/// Values that are likely to matter.
fn interesting() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        any::<u8>().prop_map(|byte| vec![byte]),
        prop::sample::select(vec![0_u16, 1, 0x7fff, 0xffff, 8176])
            .prop_map(|word| word.to_le_bytes().to_vec()),
        prop::sample::select(vec![0_u32, 0x21, 0x122, 0x671, 0x7fff_ffff, u32::MAX])
            .prop_map(|word| word.to_le_bytes().to_vec()),
        (0_u64..40).prop_map(|bid| (bid * 4).to_le_bytes().to_vec()),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    /// Whatever a file says, with checksums that are right: it ends, in bounded work, and the numbers fit.
    #[test]
    fn any_change_ends_well(
        layout in prop::sample::select(LAYOUTS.to_vec()),
        changes in prop::collection::vec((any::<prop::sample::Index>(), any::<prop::sample::Index>(), interesting()), 1..6),
    ) {
        let mut own = file(layout);
        own.coding = Coding::None;
        let mut made = own.make();
        for (part, at, value) in &changes {
            let part = &made.parts[part.index(made.parts.len())];
            let start = usize::try_from(part.range.start).unwrap();
            let size = usize::try_from(part.range.end).unwrap() - start;
            let at = start + at.index(size - value.len());
            made.bytes[at..at + value.len()].copy_from_slice(value);
        }
        mend(&mut made, layout);
        everything(made.bytes);
    }
}

#[test]
fn a_message_number_from_another_file_is_no_danger() {
    let mut pst = open(file(Layout::Unicode).make().bytes);
    for number in [0, 0x21, u32::MAX, PROJECTS] {
        let id = MessageId::from_number(number);
        assert!(pst.write_message(id, &mut Vec::new()).is_err());
        assert_eq!(
            next(&mut pst, FolderId::from_number(number), None)
                .unwrap()
                .is_some(),
            number == PROJECTS
        );
    }
}
