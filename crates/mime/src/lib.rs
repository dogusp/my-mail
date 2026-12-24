//! Reading and writing internet messages: RFC 5322 headers and MIME bodies (ARCHITECTURE, "MIME").
//!
//! Microsoft Graph gives messages in parts; IMAP, SMTP, Gmail, S/MIME, `OpenPGP` and `.eml` and `.mbox`
//! files hold them as they travel, and this crate is between the two. It owns
//! - reading: [`Mime`] keeps the bytes of a message as they came and says what is where in them:
//!   its headers ([`MessageView`]), its parts by the numbers IMAP uses ([`PartPath`], [`Part`]), and
//!   what a reader is shown of it ([`Content`]);
//! - the transfer encodings ([`TransferDecoder`]) and charsets ([`decode_text`]), also for a part that
//!   was fetched on its own;
//! - writing: [`Outgoing`] and what protects it ([`Protected`]);
//! - mbox files ([`MboxReader`], [`MboxWriter`]).
//!
//! **Everything read is a stranger's.** Nothing here fails on a broken message, only on one that is
//! too large or no message at all; what it gives is not sanitised (`crates/sanitize` does that) and may
//! be false. Depth, number of parts and size of headers are limited, and no input costs more than
//! in proportion to its size.
//!
//! **Signed is what was signed.** The text of a protected part is never in [`Content`]: a
//! [`Block::Protected`] says where it stands, and it is read [from the signed bytes alone](SignedPart).
//!
//! **A signature says nothing about who a message is from.** It covers the signed part, not the headers of the
//! message around it: `From`, `Subject` and `Date` of a signed message are unsigned like any other. Whoever
//! shows a signature as good has to compare the signer with [`MessageView::from`] (and with
//! [`MessageView::has_several_from`]), or somebody else's signed text is shown under any name.
//!
//! **The original bytes are never made again.** A signature is checked over [`Part::raw`], which is a
//! piece of what came.
//!
//! No type here shows a name, an address, a subject, a file name or text in its `Debug` output. Reading
//! and writing take time in proportion to the message, and files are read while writing: call it on
//! a blocking thread (`tokio::task::spawn_blocking`).

mod charset;
mod file_name;
mod header;
mod line_ends;
mod mbox;
mod media_type;
mod read;
mod transfer;
mod write;

pub use charset::{DecodedText, decode_text};
pub use file_name::distinct_names;
pub use header::address::{AddressGroup, Addresses};
pub use header::authentication::{AuthenticationResult, AuthenticationResults};
pub use line_ends::CrlfWriter;
pub use mbox::{MboxEntry, MboxError, MboxReader, MboxWriter};
pub use media_type::{MediaType, ParseMediaTypeError};
pub use read::{
    Block, BodyText, Content, ContentFile, Disposition, FileRole, MAX_BODY_BYTES, MAX_DEPTH,
    MAX_HEADER_BYTES, MAX_HEADER_FIELDS, MAX_LAYERS, MAX_MESSAGE_BYTES, MAX_PARTS, MeetingPart,
    MessageView, Mime, ParsePartPathError, Part, PartPath, ProtectedPart, Protection, ReadError,
    Scheme, SignedPart, SmimeKind, decode_header_text, unflow,
};
pub use transfer::{TransferDecoder, TransferEncoding};
pub use write::{
    Attached, Autocrypt, CalendarPart, Cover, CoverOptions, Covered, FileContent, Hash, Html,
    Outgoing, OutgoingFile, PlainText, Protected, Readers, Seed, SentTime, SubjectOutside,
    WriteError, WriteOptions,
};
