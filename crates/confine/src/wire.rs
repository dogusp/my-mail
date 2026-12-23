//! The form of what goes through the channel, the same on both sides.
//!
//! Everything is a frame: one byte for its kind, four for the length of what follows (little-endian), and that.
//! The length is checked against the kind before anything is taken for it.
//!
//! ```text
//! my-mail  Hello                       Request Content* End
//! helper          Ready or Refused                      (Answer | Content)* Done or Panicked
//! ```
//!
//! A helper takes one job at a time. It may answer before it has the whole content, but it is done only after it.

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::{Lie, Refusal, Step};
use crate::secret::Secret;
use crate::sys::Files;

/// A frame's kind and length.
pub(crate) const HEAD: usize = 5;
/// The most content in one frame.
pub(crate) const CHUNK: usize = 64 * 1024;
/// What a hello begins with. It never changes, and neither does the place of the version behind it, so that two
/// versions can tell that they are two.
const MAGIC: [u8; 8] = *b"my-mail\x01";
/// The longest hello.
const HELLO: u32 = 256;
/// The version both sides must have: their programs come from one build.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The longest place of a panic, in bytes.
const PLACE: u32 = 300;

/// What a frame is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    // From my-mail.
    Hello,
    Request,
    Give,
    End,
    // From the helper.
    Ready,
    Refused,
    Answer,
    Take,
    Done,
    Panicked,
}

impl Kind {
    const FROM_HOST: [(u8, Self); 4] = [
        (0x01, Self::Hello),
        (0x02, Self::Request),
        (0x03, Self::Give),
        (0x04, Self::End),
    ];
    const FROM_HELPER: [(u8, Self); 6] = [
        (0x81, Self::Ready),
        (0x82, Self::Refused),
        (0x83, Self::Answer),
        (0x84, Self::Take),
        (0x85, Self::Done),
        (0x86, Self::Panicked),
    ];

    fn number(self) -> u8 {
        let of = |list: &[(u8, Self)]| {
            list.iter()
                .find(|(_, kind)| *kind == self)
                .map(|(number, _)| *number)
        };
        // Every kind is in one of the two lists (a test goes through them all); 0 is none, and is refused.
        of(&Self::FROM_HOST)
            .or_else(|| of(&Self::FROM_HELPER))
            .unwrap_or(0)
    }

    /// The shortest and the longest a frame of this kind can be.
    #[allow(clippy::cast_possible_truncation)] // 64 KiB.
    fn sizes(self, message: u32) -> (u32, u32) {
        match self {
            Self::Hello => (1, HELLO),
            Self::Request | Self::Answer => (0, message),
            // An empty piece would be work without an end.
            Self::Give | Self::Take => (1, CHUNK as u32),
            Self::End | Self::Done => (0, 0),
            Self::Ready => (2, 2),
            Self::Refused => (5, 5),
            Self::Panicked => (0, PLACE),
        }
    }
}

/// Which side a frame comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum From {
    Host,
    Helper,
}

/// The first five bytes of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) kind: Kind,
    pub(crate) length: usize,
}

impl Head {
    /// Reads and checks one. `message` is the size a request or an answer may have.
    pub(crate) fn read(bytes: [u8; HEAD], from: From, message: u32) -> Result<Self, Lie> {
        let [number, length @ ..] = bytes;
        let length = u32::from_le_bytes(length);
        let kinds: &[(u8, Kind)] = match from {
            From::Host => &Kind::FROM_HOST,
            From::Helper => &Kind::FROM_HELPER,
        };
        let kind = kinds
            .iter()
            .find(|(one, _)| *one == number)
            .map(|(_, kind)| *kind)
            .ok_or(Lie::OutOfPlace)?;
        let (least, most) = kind.sizes(message);
        if length < least || length > most {
            return Err(Lie::Size);
        }
        Ok(Self {
            kind,
            length: length as usize,
        })
    }

    /// Room for the body. A request or an answer may hold a key, so it gets memory that is made for one.
    pub(crate) fn room(self) -> Secret {
        match self.kind {
            Kind::Request | Kind::Answer => Secret::zeros(self.length),
            _ => Secret::plain(self.length),
        }
    }
}

/// A frame as it was read. Its content is wiped when it goes.
pub(crate) struct Frame {
    pub(crate) kind: Kind,
    pub(crate) body: Secret,
}

/// A whole frame around bytes that fit, or `None`.
pub(crate) fn frame(kind: Kind, body: &[u8]) -> Option<Secret> {
    let mut whole = Secret::plain(HEAD + body.len());
    whole[HEAD..].copy_from_slice(body);
    close(kind, &mut whole)?;
    Some(whole)
}

/// Writes the first five bytes of a frame whose body is there already.
pub(crate) fn close(kind: Kind, whole: &mut [u8]) -> Option<()> {
    let length = u32::try_from(whole.len().checked_sub(HEAD)?).ok()?;
    whole[0] = kind.number();
    whole[1..HEAD].copy_from_slice(&length.to_le_bytes());
    Some(())
}

/// A request or an answer as a frame, or `None` if it is larger than `message` or has no form. It is written
/// once, into memory of the right size, so no copy of a passphrase stays behind in memory that was given back.
pub(crate) fn pack<T: Serialize>(kind: Kind, what: &T, message: u32) -> Option<Secret> {
    let size = postcard::experimental::serialized_size(what).ok()?;
    if size > message as usize {
        return None;
    }
    let mut whole = Secret::zeros(HEAD + size);
    let used = postcard::to_slice(what, &mut whole[HEAD..]).ok()?.len();
    if used != size {
        return None;
    }
    close(kind, &mut whole)?;
    Some(whole)
}

/// The opposite of [`pack`], without the first five bytes. Nothing may be left over.
pub(crate) fn unpack<T: DeserializeOwned>(body: &[u8]) -> Result<T, Lie> {
    match postcard::take_from_bytes(body) {
        Ok((what, [])) => Ok(what),
        _ => Err(Lie::Form),
    }
}

/// What the helper is told before anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hello {
    pub(crate) memory: u64,
    pub(crate) message: u32,
    /// Processor time for the whole life of the helper, in seconds.
    pub(crate) processor: u32,
    /// A file was handed over.
    pub(crate) file: bool,
}

/// Why a hello could not be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BadHello {
    OtherVersion,
    Nonsense,
}

impl Hello {
    #[allow(clippy::cast_possible_truncation)] // At most 100.
    pub(crate) fn pack(self, version: &str) -> Vec<u8> {
        let mut body = MAGIC.to_vec();
        // Our versions are a few characters long; a longer one is cut and equals no other.
        let version = &version.as_bytes()[..version.len().min(100)];
        body.push(version.len() as u8);
        body.extend_from_slice(version);
        body.extend_from_slice(&self.memory.to_le_bytes());
        body.extend_from_slice(&self.message.to_le_bytes());
        body.extend_from_slice(&self.processor.to_le_bytes());
        body.push(u8::from(self.file));
        body
    }

    pub(crate) fn unpack(body: &[u8], version: &str) -> Result<Self, BadHello> {
        let rest = body.strip_prefix(&MAGIC).ok_or(BadHello::Nonsense)?;
        let (&length, rest) = rest.split_first().ok_or(BadHello::Nonsense)?;
        let (theirs, rest) = rest
            .split_at_checked(usize::from(length))
            .ok_or(BadHello::Nonsense)?;
        if theirs != version.as_bytes() {
            return Err(BadHello::OtherVersion);
        }
        let (memory, rest) = rest.split_first_chunk().ok_or(BadHello::Nonsense)?;
        let (message, rest) = rest.split_first_chunk().ok_or(BadHello::Nonsense)?;
        let (processor, rest) = rest.split_first_chunk().ok_or(BadHello::Nonsense)?;
        let file = match rest {
            [0] => false,
            [1] => true,
            _ => return Err(BadHello::Nonsense),
        };
        Ok(Self {
            memory: u64::from_le_bytes(*memory),
            message: u32::from_le_bytes(*message),
            processor: u32::from_le_bytes(*processor),
            file,
        })
    }
}

/// How well a helper that runs is locked in.
///
/// What every running helper has, or it would not run: no system calls but those for reading, writing, memory
/// and time, a limit on memory, and nothing open but the channel and the file it was handed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Confinement {
    /// Whether the system's access control keeps it from files and the network as well.
    pub files: Files,
}

impl Confinement {
    pub(crate) fn pack(self) -> [u8; 2] {
        match self.files {
            Files::Twice { version } => [2, version],
            Files::Partly { version } => [1, version],
            Files::Once => [0, 0],
        }
    }

    pub(crate) fn unpack(body: &[u8]) -> Result<Self, Lie> {
        let files = match *body {
            [2, version] => Files::Twice { version },
            [1, version] => Files::Partly { version },
            [0, 0] => Files::Once,
            _ => return Err(Lie::Form),
        };
        Ok(Self { files })
    }
}

/// A refusal, or the other version if there is none.
#[allow(clippy::cast_possible_truncation)] // There are eight steps.
pub(crate) fn pack_refusal(refusal: Option<Refusal>) -> [u8; 5] {
    let step = refusal
        .and_then(|refusal| Step::ALL.iter().position(|step| *step == refusal.step))
        .map_or(0, |place| place as u8 + 1);
    let [a, b, c, d] = refusal.map_or(0, |refusal| refusal.code).to_le_bytes();
    [step, a, b, c, d]
}

/// The opposite of [`pack_refusal`].
pub(crate) fn unpack_refusal(body: &[u8]) -> Result<Option<Refusal>, Lie> {
    let [step, code @ ..]: [u8; 5] = body.try_into().map_err(|_| Lie::Form)?;
    let Some(place) = usize::from(step).checked_sub(1) else {
        return Ok(None);
    };
    Ok(Some(Refusal {
        step: *Step::ALL.get(place).ok_or(Lie::Form)?,
        code: i32::from_le_bytes(code),
    }))
}

/// Where a panic was, as it is sent. my-mail believes only the places it knows, see `Place::find`.
pub(crate) fn pack_place(file: &str, line: u32) -> Vec<u8> {
    let line = format!(":{line}");
    let room = PLACE as usize - line.len();
    // The end of a path says more than its beginning.
    let mut from = file.len().saturating_sub(room);
    while !file.is_char_boundary(from) {
        from += 1;
    }
    [&file.as_bytes()[from..], line.as_bytes()].concat()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const HELLO_OF_TESTS: Hello = Hello {
        memory: 1 << 30,
        message: 1 << 20,
        processor: 300,
        file: true,
    };

    #[test]
    fn every_kind_has_a_number_of_its_own() {
        let all: Vec<u8> = Kind::FROM_HOST
            .iter()
            .chain(&Kind::FROM_HELPER)
            .map(|(number, kind)| {
                assert_eq!(kind.number(), *number);
                *number
            })
            .collect();
        let different: std::collections::BTreeSet<_> = all.iter().collect();
        assert_eq!(different.len(), all.len());
        assert!(!all.contains(&0));
    }

    #[test]
    fn a_length_is_checked_against_the_kind_and_its_side() {
        let head = |number: u8, length: u32, from| {
            let [a, b, c, d] = length.to_le_bytes();
            Head::read([number, a, b, c, d], from, 1000).map(|head| head.length)
        };
        assert_eq!(head(0x83, 1000, From::Helper), Ok(1000));
        assert_eq!(head(0x83, 1001, From::Helper), Err(Lie::Size));
        assert_eq!(head(0x84, 65_536, From::Helper), Ok(65_536));
        assert_eq!(head(0x84, 65_537, From::Helper), Err(Lie::Size));
        assert_eq!(head(0x84, 0, From::Helper), Err(Lie::Size));
        assert_eq!(head(0x85, 1, From::Helper), Err(Lie::Size));
        assert_eq!(head(0x02, 10, From::Helper), Err(Lie::OutOfPlace));
        assert_eq!(head(0x02, 10, From::Host), Ok(10));
        assert_eq!(head(0x83, 10, From::Host), Err(Lie::OutOfPlace));
        assert_eq!(head(0, 0, From::Host), Err(Lie::OutOfPlace));
    }

    #[test]
    fn what_is_packed_is_unpacked_and_nothing_may_follow() {
        let what = (5_u32, "text".to_owned(), vec![1_u8, 2, 3]);
        let whole = pack(Kind::Answer, &what, 100).unwrap();
        assert_eq!(usize::from(whole[1]), whole.len() - HEAD);
        assert_eq!(unpack::<(u32, String, Vec<u8>)>(&whole[HEAD..]), Ok(what));
        let mut longer = whole[HEAD..].to_vec();
        longer.push(0);
        assert_eq!(unpack::<(u32, String, Vec<u8>)>(&longer), Err(Lie::Form));
        assert_eq!(
            unpack::<(u32, String, Vec<u8>)>(&whole[HEAD..whole.len() - 1]),
            Err(Lie::Form)
        );
    }

    #[test]
    fn a_message_has_a_largest_size() {
        // A list of 100 bytes and the byte for its length.
        assert!(pack(Kind::Request, &vec![0_u8; 100], 101).is_some());
        assert!(pack(Kind::Request, &vec![0_u8; 100], 100).is_none());
    }

    #[test]
    fn a_hello_is_understood_by_its_own_version_only() {
        let body = HELLO_OF_TESTS.pack("1.2.3");
        assert_eq!(Hello::unpack(&body, "1.2.3"), Ok(HELLO_OF_TESTS));
        for other in ["1.2.4", "1.2", "1.2.30", ""] {
            assert_eq!(Hello::unpack(&body, other), Err(BadHello::OtherVersion));
        }
        // A later version may say more behind its number; it is still known as another version.
        let mut later = HELLO_OF_TESTS.pack("9.0.0");
        later.extend([1; 50]);
        assert_eq!(Hello::unpack(&later, "1.2.3"), Err(BadHello::OtherVersion));
        // Every version fits.
        assert!(HELLO_OF_TESTS.pack(&"9".repeat(500)).len() <= HELLO as usize);
    }

    #[test]
    fn no_part_of_a_hello_is_a_hello() {
        let body = HELLO_OF_TESTS.pack(VERSION);
        for cut in 0..body.len() {
            assert_eq!(
                Hello::unpack(&body[..cut], VERSION),
                Err(BadHello::Nonsense),
                "{cut}"
            );
        }
        let mut longer = body.clone();
        longer.push(0);
        assert_eq!(Hello::unpack(&longer, VERSION), Err(BadHello::Nonsense));
        let mut maybe = body;
        *maybe.last_mut().unwrap() = 2;
        assert_eq!(Hello::unpack(&maybe, VERSION), Err(BadHello::Nonsense));
    }

    #[test]
    fn every_refusal_comes_back_as_it_was() {
        assert_eq!(unpack_refusal(&pack_refusal(None)), Ok(None));
        for step in Step::ALL {
            for code in [0, 38, i32::MAX, -1] {
                let refusal = Refusal { step, code };
                assert_eq!(
                    unpack_refusal(&pack_refusal(Some(refusal))),
                    Ok(Some(refusal))
                );
                assert_ne!(refusal.to_string(), "");
            }
        }
        assert_eq!(unpack_refusal(&[9, 0, 0, 0, 0]), Err(Lie::Form));
        assert_eq!(unpack_refusal(&[1, 0, 0, 0]), Err(Lie::Form));
    }

    #[test]
    fn every_confinement_comes_back_as_it_was() {
        for files in [
            Files::Twice { version: 7 },
            Files::Partly { version: 3 },
            Files::Once,
        ] {
            let confinement = Confinement { files };
            assert_eq!(Confinement::unpack(&confinement.pack()), Ok(confinement));
        }
        for wrong in [&[3, 0][..], &[0, 1], &[1], &[]] {
            assert_eq!(Confinement::unpack(wrong), Err(Lie::Form));
        }
    }

    #[test]
    fn a_place_is_short() {
        assert_eq!(pack_place("src/a_b.rs", 17), b"src/a_b.rs:17");
        let packed = pack_place(&format!("{}/end.rs", "é".repeat(400)), 1);
        assert!(packed.len() <= PLACE as usize);
        assert!(packed.ends_with(b"/end.rs:1"));
        assert!(std::str::from_utf8(&packed).is_ok());
    }

    proptest! {
        #[test]
        fn a_hello_is_never_misread(body in proptest::collection::vec(any::<u8>(), 0..300)) {
            if let Ok(hello) = Hello::unpack(&body, VERSION) {
                prop_assert_eq!(hello.pack(VERSION), body);
            }
        }

        #[test]
        fn a_head_is_never_longer_than_allowed(bytes: [u8; HEAD], message in 0..Limits::MESSAGE) {
            for from in [From::Host, From::Helper] {
                if let Ok(head) = Head::read(bytes, from, message) {
                    prop_assert!(head.length <= (message as usize).max(CHUNK));
                }
            }
        }
    }

    use crate::Limits;
}
