//! Whole files: every layout and encoding, the folders and what they are for, and where reading goes on.

#![expect(clippy::unwrap_used, reason = "the helpers of tests")]

mod maker;
mod support;

use std::io::Cursor;

use maker::{
    CODINGS, Coding, File, Folder, LAYOUTS, Layout, ROOT, TOP, Val, entry_id, props, text,
};
use my_mail_pst::{
    Contents, FolderId, FolderKind, ItemKind, LeftOut, MessageError, MessageId, Options, Pst,
    PstError, Role,
};
use support::{DAY, Open, all, mail, next, open, read, written};

/// The names of the folders with how much is in each.
fn names(contents: &Contents) -> Vec<(&str, u64)> {
    let folders = contents.folders.iter();
    folders.map(|own| (own.name.as_str(), own.items)).collect()
}

fn subjects(pst: &mut Open, folder: FolderId) -> Vec<String> {
    let entries = all(pst, folder).into_iter();
    entries.map(|own| own.subject.unwrap()).collect()
}

#[test]
fn every_layout_and_encoding() {
    for layout in LAYOUTS {
        for coding in CODINGS {
            for is_packed in [false, true] {
                if is_packed && coding == Coding::Hidden {
                    // The tools that made such files never wrote packed blocks.
                    continue;
                }
                let mut file = File::new(layout, coding).folders([
                    Folder::new(0x500, "Inbox").messages([mail("One"), mail("Two")]),
                    Folder::new(0x501, "Sent"),
                ]);
                file.is_packed = is_packed;
                let mut pst = open(file.make().bytes);
                let contents = pst.contents().unwrap();
                assert!(!contents.is_damaged, "{layout:?} {coding:?}");
                assert_eq!(names(&contents), [("Inbox", 2), ("Sent", 0)]);
                let entries = all(&mut pst, contents.folders[0].id);
                assert_eq!(entries[0].subject.as_deref(), Some("One"));
                assert_eq!(entries[1].date.unwrap().unix_millis(), DAY + 5000);
                assert_eq!(entries[1].size, Some(1234));
                assert_eq!(entries[1].kind, ItemKind::Mail);
                let (told, message) = written(&mut pst, entries[1].id);
                assert_eq!(told.losses, []);
                assert_eq!(read(&message).message().subject().as_str(), "Two");
            }
        }
    }
}

#[test]
fn deep_trees_of_small_parts() {
    for layout in LAYOUTS {
        let inner = Folder::new(0x600, "Inner").messages((0..300).map(|n| mail(&format!("{n}"))));
        let mut file = File::new(layout, Coding::Permute)
            .folders([Folder::new(0x500, "Outer").folders([inner])]);
        file.page_entries = 5;
        file.block_data = 3;
        let mut pst = open(file.make().bytes);
        let contents = pst.contents().unwrap();
        assert!(!contents.is_damaged);
        assert_eq!(names(&contents), [("Outer", 0), ("Inner", 300)]);
        let inner = contents.folders[1].id;
        let expected = (0..300).map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(subjects(&mut pst, inner), expected);
    }
}

#[test]
fn reading_goes_on_at_any_place() {
    let folders = [
        Folder::new(0x500, "A").messages((0..1000).map(|n| mail(&n.to_string()))),
        Folder::new(0x501, "B").messages([mail("b")]),
    ];
    let made = File::new(Layout::Unicode, Coding::Permute)
        .folders(folders)
        .make();
    let mut pst = open(made.bytes.clone());
    // Without asking for the contents first.
    let folder = FolderId::from_number(0x500 << 5 | 2);
    let entries = all(&mut pst, folder);
    assert_eq!(entries.len(), 1000);
    for at in [0, 1, 445, 446, 447, 998] {
        // Another day, and the numbers were kept.
        let mut again = open(made.bytes.clone());
        let after = MessageId::from_number(entries[at].id.number());
        let folder = FolderId::from_number(folder.number());
        assert_eq!(
            next(&mut again, folder, Some(after)).unwrap().as_ref(),
            Some(&entries[at + 1])
        );
        // Back and forth.
        assert_eq!(
            next(&mut pst, folder, Some(after)).unwrap().as_ref(),
            Some(&entries[at + 1])
        );
        assert_eq!(
            next(&mut pst, folder, None).unwrap().as_ref(),
            Some(&entries[0])
        );
    }
    assert_eq!(next(&mut pst, folder, Some(entries[999].id)).unwrap(), None);
    // A folder that is not there, and one that has no messages.
    let none = FolderId::from_number(0x700 << 5 | 2);
    assert_eq!(next(&mut pst, none, None).unwrap(), None);
    assert_eq!(next(&mut pst, FolderId::FOUND, None).unwrap(), None);
}

#[test]
fn folders_and_what_they_are_for() {
    let mut file = File::new(Layout::Unicode, Coding::None).folders([
        Folder::new(0x500, "Inbox").folders([
            Folder::new(0x510, "Projects")
                .folders([Folder::new(0x520, "Hall").messages([mail("a")])]),
            Folder::new(0x511, "News").class("IPF.Note.OutlookHomepage"),
        ]),
        Folder::new(0x501, "Deleted").messages([mail("b")]),
        Folder::new(0x502, "Sent"),
        Folder::new(0x503, "Outbox"),
        Folder::new(0x504, "Junk"),
        Folder::new(0x505, "Calendar")
            .class("IPF.Appointment")
            .messages([mail("c"), mail("d")]),
        Folder::new(0x506, "Contacts")
            .class("IPF.Contact")
            .messages([mail("e")]),
        Folder::new(0x507, "Tasks")
            .class("IPF.Task")
            .messages([mail("f")]),
        Folder::new(0x508, "Notes")
            .class("IPF.StickyNote")
            .messages([mail("g")]),
        Folder::new(0x509, "Journal")
            .class("IPF.Journal")
            .messages([mail("h")]),
        Folder::new(0x50a, "Settings")
            .class("IPF.Configuration")
            .messages([mail("i")]),
    ]);
    // Nobody sees what is beside the top.
    file.outside = vec![Folder::new(0x600, "Search Root").messages([mail("z")])];
    let folder = |index: u32| entry_id(index << 5 | 2);
    file.store.insert(0x35e2, folder(0x503));
    file.store.insert(0x35e3, folder(0x501));
    file.store.insert(0x35e4, folder(0x502));
    let Val::Bin(junk) = folder(0x504) else {
        unreachable!()
    };
    let ids = [vec![], vec![], vec![], vec![], junk];
    file.folders[0]
        .props
        .insert(0x36d8, Val::ManyBin(ids.to_vec()));

    let mut pst = open(file.make().bytes);
    let contents = pst.contents().unwrap();
    assert_eq!(
        contents.left_out,
        LeftOut {
            calendar: 2,
            contacts: 1,
            tasks: 1,
            notes: 1,
            journal: 1,
            other: 1
        }
    );
    assert_eq!(contents.mail(), 2);
    let own = |name: &str| {
        contents
            .folders
            .iter()
            .find(|own| own.name == name)
            .unwrap()
    };
    assert_eq!(contents.path(own("Hall").id), ["Inbox", "Projects", "Hall"]);
    assert_eq!(contents.path(FolderId::from_number(2)), [""; 0]);
    assert_eq!(own("Hall").parent, Some(own("Projects").id));
    assert_eq!(own("Inbox").parent, None);
    for (name, role) in [
        ("Deleted", Some(Role::Deleted)),
        ("Sent", Some(Role::Sent)),
        ("Outbox", Some(Role::Outbox)),
        ("Junk", Some(Role::Junk)),
        ("Inbox", None),
    ] {
        assert_eq!(own(name).role, role);
    }
    assert_eq!(own("News").kind, FolderKind::Mail);
    assert_eq!(own("Calendar").kind, FolderKind::Calendar);
    assert!(
        contents
            .folders
            .iter()
            .all(|own| own.name != "Search Root" && !own.is_damaged)
    );
}

#[test]
fn folders_in_folders_end_somewhere() {
    let mut folder = Folder::new(0x500, "0").messages([mail("a")]);
    for depth in 1..150_u32 {
        folder = Folder::new(0x500 + depth, &depth.to_string()).folders([folder]);
    }
    let file = File::new(Layout::Unicode, Coding::None).folders([folder]);
    let contents = open(file.make().bytes).contents().unwrap();
    // Those that are too deep stand at the top, with what is in them.
    assert_eq!((contents.folders.len(), contents.mail()), (150, 1));
    let depths = contents
        .folders
        .iter()
        .map(|own| contents.path(own.id).len());
    assert!(depths.clone().max().unwrap() <= 65, "{depths:?}");
    assert_eq!(depths.filter(|depth| *depth == 1).count(), 3);
}

#[test]
fn a_store_without_a_top_shows_everything() {
    let mut file = File::new(Layout::Unicode, Coding::None).folders([Folder::new(0x500, "Inbox")]);
    file.store.remove(&0x35e0);
    let contents = open(file.clone().make().bytes).contents().unwrap();
    assert_eq!(
        names(&contents),
        [("Top of Personal Folders", 0), ("Inbox", 0)]
    );
    // One that names something else.
    for wrong in [entry_id(0x21), entry_id(0x999 << 5 | 2)] {
        file.store.insert(0x35e0, wrong);
        let contents = open(file.clone().make().bytes).contents().unwrap();
        assert_eq!(contents.folders.len(), 2);
        assert!(contents.is_damaged);
    }
}

#[test]
fn mail_in_the_top_itself_is_shown() {
    let file = File::new(Layout::Unicode, Coding::None).folders([Folder::new(0x500, "Inbox")]);
    let mut root = file.clone();
    root.outside = vec![];
    root.store.insert(0x35e0, entry_id(0x500 << 5 | 2));
    root.folders[0].messages.push(mail("a"));
    let contents = open(root.make().bytes).contents().unwrap();
    assert_eq!(names(&contents), [("Inbox", 1)]);
    assert_eq!(contents.folders[0].parent, None);
}

#[test]
fn a_password_is_asked_for() {
    let mut file = File::new(Layout::Unicode, Coding::Permute)
        .folders([Folder::new(0x500, "Inbox").messages([mail("a")])]);
    let id = MessageId::from_number(0x10000 << 5 | 4);
    let sum = maker::crc(
        "gehéim"
            .chars()
            .map(|c| u8::try_from(c).unwrap())
            .collect::<Vec<_>>()
            .as_slice(),
    );
    file.store.insert(0x67ff, Val::I32(sum.cast_signed()));
    let mut pst = open(file.clone().make().bytes);
    assert!(pst.about().has_password);
    assert!(matches!(pst.contents(), Err(PstError::PasswordNeeded)));
    assert!(matches!(
        next(&mut pst, FolderId::FOUND, None),
        Err(PstError::PasswordNeeded)
    ));
    let write = pst.write_message(id, &mut Vec::new());
    assert!(matches!(write, Err(MessageError::PasswordNeeded)));
    assert!(!pst.unlock(""));
    assert!(!pst.unlock("geheim"));
    assert!(pst.unlock("gehéim"));
    assert!(pst.contents().is_ok());
    assert_eq!(written(&mut pst, id).0.losses, []);
    // None is what a zero means.
    file.store.insert(0x67ff, Val::I32(0));
    let mut pst = open(file.make().bytes);
    assert!(!pst.about().has_password && pst.unlock("anything"));
}

#[test]
fn what_is_no_such_file_is_told() {
    let file = File::new(Layout::Unicode, Coding::Permute).folders([Folder::new(0x500, "Inbox")]);
    let bytes = file.clone().make().bytes;
    let refused = |bytes: Vec<u8>| Pst::open(Cursor::new(bytes), Options::default()).unwrap_err();
    assert!(matches!(refused(Vec::new()), PstError::NotPst));
    assert!(matches!(
        refused(b"From mara@example.com".to_vec()),
        PstError::NotPst
    ));
    let changed = |at: usize, byte: u8| {
        let mut bytes = bytes.clone();
        bytes[at] = byte;
        bytes
    };
    // An address book, an old version, two ways of protection, an encoding nobody knows.
    assert!(matches!(refused(changed(8, b'A')), PstError::NotPst));
    assert!(matches!(refused(changed(10, 9)), PstError::Unknown));
    assert!(matches!(refused(changed(10, 37)), PstError::Protected));
    assert!(matches!(refused(changed(513, 0x10)), PstError::Protected));
    assert!(matches!(refused(changed(513, 3)), PstError::Unknown));
    for end in [4, 9, 11, 200, 513] {
        assert!(matches!(refused(bytes[..end].to_vec()), PstError::CutOff));
    }
    // Only the header.
    let mut pst = open(bytes[..600].to_vec());
    assert!(pst.about().is_cut_off);
    assert!(matches!(pst.contents(), Err(PstError::NoFolders)));

    let mut copy = file;
    copy.client = *b"SO";
    copy.version = Some(21);
    let mut pst = open(copy.make().bytes);
    assert!(pst.about().is_working_copy && !pst.about().is_cut_off);
    assert_eq!(pst.contents().unwrap().folders.len(), 1);
}

#[test]
fn a_file_that_another_program_writes_is_noticed() {
    let bytes = File::new(Layout::Unicode, Coding::Permute).make().bytes;
    let mut disk = Shared(std::rc::Rc::new(std::cell::RefCell::new(Cursor::new(
        bytes,
    ))));
    let mut pst = Pst::open(disk.clone(), Options::default()).unwrap();
    assert!(!pst.has_changed().unwrap());
    // Every writer counts this up.
    disk.0.borrow_mut().get_mut()[40] += 1;
    assert!(pst.has_changed().unwrap());
    disk.0.borrow_mut().get_mut()[40] -= 1;
    disk.0.borrow_mut().get_mut().push(0);
    assert!(pst.has_changed().unwrap());
    disk.0.borrow_mut().get_mut().clear();
    assert!(pst.has_changed().unwrap());
    let _ = &mut disk;
}

/// A file two hold.
#[derive(Clone)]
struct Shared(std::rc::Rc<std::cell::RefCell<Cursor<Vec<u8>>>>);

impl std::io::Read for Shared {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().read(buffer)
    }
}

impl std::io::Seek for Shared {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.0.borrow_mut().seek(to)
    }
}

/// A disk that fails after so many reads.
struct Failing(Cursor<Vec<u8>>, usize);

impl std::io::Read for Failing {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.1 = self
            .1
            .checked_sub(1)
            .ok_or_else(|| std::io::Error::other("a bad place"))?;
        self.0.read(buffer)
    }
}

impl std::io::Seek for Failing {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

#[test]
fn a_disk_that_fails_is_no_damage() {
    let folder = Folder::new(0x500, "Inbox").messages([mail("a")]);
    let made = File::new(Layout::Unicode, Coding::Permute)
        .folders([folder])
        .make();
    let id = MessageId::from_number(0x10000 << 5 | 4);
    let (mut opened, mut listed, mut went) = (0, 0, 0);
    for reads in 0.. {
        let disk = Failing(Cursor::new(made.bytes.clone()), reads);
        let mut pst = match Pst::open(disk, Options::default()) {
            Ok(pst) => pst,
            Err(error) => {
                assert!(matches!(error, PstError::Read(_)));
                opened += 1;
                continue;
            }
        };
        match pst.contents() {
            Ok(contents) => assert!(!contents.is_damaged),
            Err(error) => {
                assert!(matches!(error, PstError::Read(_)));
                listed += 1;
                continue;
            }
        }
        match pst.write_message(id, &mut Vec::new()) {
            Ok(told) => {
                assert_eq!(told.losses, []);
                break;
            }
            Err(error) => {
                assert!(matches!(error, MessageError::Read(_)));
                went += 1;
            }
        }
    }
    assert!(opened > 1 && listed > 1 && went > 1);
}

#[test]
fn an_output_that_fails_is_told() {
    struct Full(usize);
    impl std::io::Write for Full {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self
                .0
                .checked_sub(bytes.len())
                .ok_or_else(|| std::io::Error::other("full"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl my_mail_pst::Output for Full {
        fn patch(&mut self, _: my_mail_pst::Patch<'_>) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut message = mail("a");
    message.attachments.push(maker::Attachment {
        props: props([
            (0x3705, Val::I32(1)),
            (0x3707, text("a.bin")),
            (0x3701, Val::Fill(100_000)),
        ]),
        ..maker::Attachment::default()
    });
    let folder = Folder::new(0x500, "Inbox").messages([message]);
    let mut pst = open(
        File::new(Layout::Unicode, Coding::None)
            .folders([folder])
            .make()
            .bytes,
    );
    let id = MessageId::from_number(0x10000 << 5 | 4);
    let size = written(&mut pst, id).1.len();
    for room in [0, 100, 700, 50_000, size - 1] {
        let told = pst.write_message(id, &mut Full(room));
        assert!(matches!(told, Err(MessageError::Output(_))), "{room}");
    }
    assert!(pst.write_message(id, &mut Full(size)).is_ok());
}

#[test]
fn nothing_private_is_in_the_debug_output() {
    let folder = Folder::new(0x500, "Secret").messages([mail("Private")]);
    let mut pst = open(
        File::new(Layout::Unicode, Coding::None)
            .folders([folder])
            .make()
            .bytes,
    );
    let contents = pst.contents().unwrap();
    let entry = next(&mut pst, contents.folders[0].id, None)
        .unwrap()
        .unwrap();
    let (told, _) = written(&mut pst, entry.id);
    let shown = format!("{pst:?} {contents:?} {entry:?} {told:?}");
    for private in ["Secret", "Private", "Mara", "example"] {
        assert!(!shown.contains(private), "{shown}");
    }
}

#[test]
fn the_numbers_of_the_maker_are_those_of_the_format() {
    assert_eq!(ROOT, 0x122);
    assert_eq!(TOP & 0x1f, 2);
    assert!(!my_mail_pst::is_in_use(&std::io::Error::from_raw_os_error(
        2
    )));
    assert_eq!(
        my_mail_pst::is_in_use(&std::io::Error::from_raw_os_error(32)),
        cfg!(windows)
    );
}
