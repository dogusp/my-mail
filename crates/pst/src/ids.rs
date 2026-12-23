//! The numbers of nodes ([MS-PST] 2.2.2.1), and those of them the outside sees.

/// The kinds of nodes, in the lower five bits of a number.
pub(crate) const FOLDER: u32 = 0x02;
pub(crate) const MESSAGE: u32 = 0x04;
pub(crate) const ATTACHMENT: u32 = 0x05;
const FOLDERS_IN: u32 = 0x0d;
const MESSAGES_IN: u32 = 0x0e;

/// Nodes that are always there.
pub(crate) const STORE: u32 = 0x21;
pub(crate) const ROOT: u32 = 0x122;
pub(crate) const ATTACHMENTS: u32 = 0x671;
pub(crate) const RECIPIENTS: u32 = 0x692;

/// The kind of a node.
pub(crate) const fn kind(nid: u32) -> u32 {
    nid & 0x1f
}

/// The table of the folders in a folder.
pub(crate) const fn folders_in(folder: u32) -> u32 {
    folder & !0x1f | FOLDERS_IN
}

/// The table of the messages in a folder.
pub(crate) const fn messages_in(folder: u32) -> u32 {
    folder & !0x1f | MESSAGES_IN
}

/// A folder of a file. The number stays the same however often the file is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FolderId(pub(crate) u32);

/// A message of a file. The number stays the same however often the file is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MessageId(pub(crate) u32);

macro_rules! number {
    ($name:ident) => {
        impl $name {
            /// The one that was remembered.
            #[must_use]
            pub const fn from_number(number: u32) -> Self {
                Self(number)
            }

            /// For remembering it.
            #[must_use]
            pub const fn number(self) -> u32 {
                self.0
            }
        }
    };
}

number!(FolderId);
number!(MessageId);

impl FolderId {
    /// Messages of a damaged file whose folder is not known any more.
    pub const FOUND: Self = Self(0);
}
