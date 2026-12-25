//! Appointments and contacts as Outlook writes them, after [MS-OXOCAL] and [MS-OXOCNTC].

use super::{Attachment, File, Message, Props, Val, props, text};

const fn outlook(last: u8) -> [u8; 16] {
    [last, 0x20, 6, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46]
}

pub const APPOINTMENT: [u8; 16] = outlook(2);
pub const ADDRESS: [u8; 16] = outlook(4);
pub const COMMON: [u8; 16] = outlook(8);
pub const MEETING: [u8; 16] = [
    0x90, 0xda, 0xd8, 0x6e, 0x0b, 0x45, 0x1b, 0x10, 0x98, 0xda, 0, 0xaa, 0, 0x3f, 0x13, 5,
];
pub const PUBLIC: [u8; 16] = [0x29, 3, 2, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];

/// The categories of an item.
pub const KEYWORDS: u16 = 0x8000;

/// The names the files here have.
const NUMBERS: [([u8; 16], &[u32]); 4] = [
    (
        APPOINTMENT,
        &[
            0x8201, 0x8205, 0x8208, 0x820d, 0x820e, 0x8213, 0x8215, 0x8216, 0x8217, 0x8218, 0x8223,
            0x8233, 0x8234, 0x825a, 0x825e, 0x8260,
        ],
    ),
    (MEETING, &[0x03, 0x23]),
    (
        COMMON,
        &[
            0x8501, 0x8503, 0x8516, 0x8517, 0x8534, 0x8535, 0x8539, 0x853a,
        ],
    ),
    (
        ADDRESS,
        &[
            0x8005, 0x801a, 0x801b, 0x801c, 0x802b, 0x802c, 0x802d, 0x802e, 0x8045, 0x8046, 0x8047,
            0x8048, 0x8049, 0x804a, 0x804f, 0x8050, 0x8051, 0x8052, 0x8053, 0x8054, 0x8055, 0x8062,
            0x8064, 0x8080, 0x8083, 0x8084, 0x8085, 0x8090, 0x8093, 0x8094, 0x8095, 0x80a0, 0x80a3,
            0x80a4, 0x80a5, 0x80d8, 0x80de, 0x80df,
        ],
    ),
];

fn numbers() -> impl Iterator<Item = ([u8; 16], u32, u16)> {
    let all = NUMBERS
        .iter()
        .flat_map(|(group, names)| names.iter().map(|name| (*group, *name)));
    all.zip(0x8001..)
        .map(|((group, name), number)| (group, name, number))
}

/// The number that the files here give to a name.
pub fn named(group: [u8; 16], name: u32) -> u16 {
    let found = numbers().find(|(own, known, _)| *own == group && *known == name);
    found.unwrap().2
}

/// Gives a file the names of appointments and contacts.
pub fn with_names(mut file: File) -> File {
    file.names.push((PUBLIC, "Keywords".to_owned(), KEYWORDS));
    file.numbers.extend(numbers());
    file
}

/// Minutes since 1601 at midnight of 3 March 2014, a Monday, and so many days after it.
pub fn day(after: u32) -> u32 {
    (150_906 + after) * 1440
}

/// The same in units of 100 ns, in UTC.
pub fn at(minutes: u32) -> Val {
    Val::Time(u64::from(minutes) * 600_000_000)
}

/// A changed time of a series.
#[derive(Debug, Clone, Default)]
pub struct Change {
    pub start: u32,
    pub end: u32,
    pub original: u32,
    pub subject: Option<&'static str>,
    pub location: Option<&'static str>,
    pub reminder: Option<u32>,
    pub reminder_delta: Option<u32>,
    pub shown_as: Option<u32>,
    pub has_files: bool,
    pub all_day: Option<u32>,
    pub has_body: bool,
}

/// A packed repetition.
#[derive(Debug, Clone)]
pub struct Repetition {
    pub frequency: u16,
    pub kind: u16,
    pub period: u32,
    pub specific: Vec<u32>,
    /// The kind of end, how many, and the last day.
    pub end: (u32, u32, u32),
    pub first: u32,
    /// Minutes after midnight.
    pub from: u32,
    pub to: u32,
    /// Midnights.
    pub deleted: Vec<u32>,
    pub changes: Vec<Change>,
}

impl Repetition {
    /// Every week on Mondays from 10:00 to 11:00, for ever.
    pub fn weekly() -> Self {
        Self {
            frequency: 0x200b,
            kind: 1,
            period: 1,
            specific: vec![2],
            end: (0x2023, 10, 0x5ae9_80df),
            first: day(0),
            from: 600,
            to: 660,
            deleted: Vec::new(),
            changes: Vec::new(),
        }
    }

    pub fn pack(&self) -> Val {
        let mut out = Vec::new();
        for short in [0x3004, 0x3004, self.frequency, self.kind, 0] {
            out.extend(u16::to_le_bytes(short));
        }
        let long = |out: &mut Vec<u8>, all: &[u32]| {
            out.extend(all.iter().flat_map(|one| one.to_le_bytes()));
        };
        long(&mut out, &[0, self.period, 0]);
        long(&mut out, &self.specific);
        long(&mut out, &[self.end.0, self.end.1, 1]);
        let originals = self
            .changes
            .iter()
            .map(|change| change.original / 1440 * 1440);
        let mut deleted = self.deleted.clone();
        deleted.extend(originals);
        deleted.sort_unstable();
        let modified = self.changes.iter().map(|change| change.start / 1440 * 1440);
        for days in [deleted, modified.collect()] {
            long(&mut out, &[days.len() as u32]);
            long(&mut out, &days);
        }
        long(
            &mut out,
            &[self.first, self.end.2, 0x3006, 0x3009, self.from, self.to],
        );
        out.extend((self.changes.len() as u16).to_le_bytes());
        for change in &self.changes {
            change.pack(&mut out);
        }
        long(&mut out, &[0]);
        for change in &self.changes {
            change.pack_more(&mut out);
        }
        long(&mut out, &[0]);
        Val::Bin(out)
    }
}

impl Change {
    fn pack(&self, out: &mut Vec<u8>) {
        for one in [self.start, self.end, self.original] {
            out.extend(one.to_le_bytes());
        }
        let has = [
            self.subject.is_some(),
            false,
            self.reminder_delta.is_some(),
            self.reminder.is_some(),
            self.location.is_some(),
            self.shown_as.is_some(),
            self.has_files,
            self.all_day.is_some(),
            false,
            self.has_body,
        ];
        let flags = has
            .iter()
            .enumerate()
            .fold(0_u16, |flags, (at, has)| flags | u16::from(*has) << at);
        out.extend(flags.to_le_bytes());
        // What is not ASCII is lost in these; it stands in the second list.
        let words = |out: &mut Vec<u8>, words: Option<&str>| {
            if let Some(words) = words {
                let count = words.chars().count() as u16;
                out.extend((count + 1).to_le_bytes());
                out.extend(count.to_le_bytes());
                out.extend(
                    words
                        .chars()
                        .map(|c| if c.is_ascii() { c as u8 } else { b'?' }),
                );
            }
        };
        let long = |out: &mut Vec<u8>, one: Option<u32>| {
            out.extend(one.into_iter().flat_map(u32::to_le_bytes));
        };
        words(out, self.subject);
        long(out, self.reminder_delta);
        long(out, self.reminder);
        words(out, self.location);
        long(out, self.shown_as);
        long(out, self.has_files.then_some(1));
        long(out, self.all_day);
    }

    fn pack_more(&self, out: &mut Vec<u8>) {
        out.extend([4, 0, 0, 0, 0, 0, 0, 0]);
        out.extend([0; 4]);
        if self.subject.is_none() && self.location.is_none() {
            return;
        }
        for one in [self.start, self.end, self.original] {
            out.extend(one.to_le_bytes());
        }
        for words in [self.subject, self.location].into_iter().flatten() {
            out.extend((words.encode_utf16().count() as u16).to_le_bytes());
            out.extend(words.encode_utf16().flat_map(u16::to_le_bytes));
        }
        out.extend([0; 4]);
    }
}

/// How the clocks go: three numbers of minutes, and month, weekday, which one and hour of the two changes.
pub type Clocks = ([i32; 3], [u16; 4], [u16; 4]);

/// Berlin, and Istanbul as it was up to 2016.
pub const BERLIN: Clocks = ([-60, 0, -60], [10, 0, 5, 3], [3, 0, 5, 2]);
pub const ISTANBUL: Clocks = ([-120, 0, -60], [10, 0, 5, 4], [3, 0, 5, 3]);

fn change(out: &mut Vec<u8>, [month, weekday, which, hour]: [u16; 4]) {
    let all = [0, month, weekday, which, hour, 0, 0, 0];
    out.extend(all.iter().flat_map(|one| one.to_le_bytes()));
}

/// The older way to say the zone of a series.
pub fn zone_rule((biases, standard, daylight): Clocks) -> Val {
    let mut out = biases.map(i32::to_le_bytes).concat();
    for one in [standard, daylight] {
        out.extend([0; 2]);
        change(&mut out, one);
    }
    Val::Bin(out)
}

/// A zone by its name.
pub fn zone(name: &str, (biases, standard, daylight): Clocks) -> Val {
    let name = name.encode_utf16().collect::<Vec<_>>();
    let mut out = vec![2, 1];
    out.extend((6 + name.len() as u16 * 2).to_le_bytes());
    out.extend([2, 0]);
    out.extend((name.len() as u16).to_le_bytes());
    out.extend(name.iter().flat_map(|unit| unit.to_le_bytes()));
    out.extend([1, 0, 2, 1, 0x3e, 0, 2, 0, 0xd0, 7]);
    out.extend([0; 14]);
    out.extend(biases.map(i32::to_le_bytes).concat());
    change(&mut out, standard);
    change(&mut out, daylight);
    Val::Bin(out)
}

/// The name a meeting has everywhere.
pub fn global_id(day: [u8; 4], data: &[u8]) -> Val {
    let mut id = vec![
        4, 0, 0, 0, 0x82, 0, 0xe0, 0, 0x74, 0xc5, 0xb7, 0x10, 0x1a, 0x82, 0xe0, 8,
    ];
    id.extend(day);
    id.extend([0; 16]);
    id.extend((data.len() as u32).to_le_bytes());
    id.extend(data);
    Val::Bin(id)
}

/// An appointment on 3 March 2014 from 10:00 to 11:00 in Berlin.
pub fn appointment(subject: &str) -> Message {
    let own = |name| named(APPOINTMENT, name);
    Message {
        props: props([
            (0x001a, text("IPM.Appointment")),
            (0x0037, text(subject)),
            (0x3007, at(day(0) - 2880)),
            (0x3008, at(day(0) - 1440)),
            (0x1000, text("Bring the plans.\r\n")),
            (own(0x820d), at(day(0) + 540)),
            (own(0x820e), at(day(0) + 600)),
            (own(0x8208), text("Room 1, second floor")),
            (own(0x825e), zone("W. Europe Standard Time", BERLIN)),
            (named(MEETING, 0x23), global_id([0; 4], &[0xab, 0xcd])),
        ]),
        ..Message::default()
    }
}

/// The same as a series.
pub fn series(subject: &str, repetition: &Repetition) -> Message {
    let mut message = appointment(subject);
    let own = |name| named(APPOINTMENT, name);
    message.props.extend([
        (own(0x8216), repetition.pack()),
        (own(0x8223), Val::Bool(true)),
        (own(0x8233), zone_rule(BERLIN)),
        (own(0x8260), zone("W. Europe Standard Time", BERLIN)),
    ]);
    message
}

/// What is different about one time of a series: a hidden message that nobody sees in Outlook.
pub fn exception(more: Props, recipients: Vec<Props>, attachments: Vec<Attachment>) -> Attachment {
    let mut own = props([(
        0x001a,
        text("IPM.OLE.CLASS.{00061055-0000-0000-C000-000000000046}"),
    )]);
    own.extend(more);
    Attachment {
        props: props([
            (0x3705, Val::I32(5)),
            (0x7ffd, Val::I32(2)),
            (0x7ffe, Val::Bool(true)),
        ]),
        message: Some(Box::new(Message {
            props: own,
            recipients,
            attachments,
            ..Message::default()
        })),
        is_missing: false,
    }
}

/// A contact with a name and an address.
pub fn contact(given: &str, family: &str, address: &str) -> Message {
    let own = |name| named(ADDRESS, name);
    Message {
        props: props([
            (0x001a, text("IPM.Contact")),
            (0x3001, text(&format!("{given} {family}"))),
            (0x3008, at(day(0))),
            (0x3a06, text(given)),
            (0x3a11, text(family)),
            (own(0x8080), text(&format!("{given} ({address})"))),
            (own(0x8083), text(address)),
        ]),
        ..Message::default()
    }
}

/// The id of somebody who is in no address book.
pub fn one_off(name: &str, address: &str) -> Vec<u8> {
    let mut id = vec![0; 4];
    id.extend([
        0x81, 0x2b, 0x1f, 0xa4, 0xbe, 0xa3, 0x10, 0x19, 0x9d, 0x6e, 0, 0xdd, 1, 0x0f, 0x54, 2,
    ]);
    id.extend([0, 0, 1, 0x90]);
    for text in [name, "SMTP", address] {
        id.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    id
}

/// A member of a list: what kind of id it is, and that.
pub fn wrapped(kind: u8, id: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 4];
    out.extend([
        0xc0, 0x91, 0xad, 0xd3, 0x51, 0x9d, 0xcf, 0x11, 0xa4, 0xa9, 0, 0xaa, 0, 0x47, 0xfa, 0xa4,
    ]);
    out.push(kind);
    out.extend(id);
    out
}

/// The id of the item that is so many after the first in a file.
pub fn item_id(index: u32) -> Vec<u8> {
    let mut id = vec![0; 4];
    id.extend([7; 16]);
    id.extend(((0x10000 + index) << 5 | 4).to_le_bytes());
    id
}

/// A list of contacts: the ids of its members, and who they are.
pub fn list(name: &str, members: Vec<(Vec<u8>, Vec<u8>)>) -> Message {
    let (ids, one_offs) = members.into_iter().unzip();
    let own = |name| named(ADDRESS, name);
    Message {
        props: props([
            (0x001a, text("IPM.DistList")),
            (0x3001, text(name)),
            (own(0x8053), text(name)),
            (own(0x8055), Val::ManyBin(ids)),
            (own(0x8054), Val::ManyBin(one_offs)),
        ]),
        ..Message::default()
    }
}
