//! Rich text ([MS-OXRTFCP], [MS-OXRTFEX], [MSFT-RTF]): how Outlook kept the text of a message for years, also when
//! it had come as HTML or plain text. The original is taken out of it again; what was really written as rich
//! text gives its plain text.

mod read;
mod token;
mod unpack;

pub(crate) use read::{Kind, Text, read};
pub(crate) use unpack::unpack;
