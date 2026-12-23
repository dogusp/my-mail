//! What a folder is for and what an item is, by the names Outlook gives them ([MS-OXOSFLD] 2.2.3,
//! [MS-OXCMSG] 2.2.1.3).

/// What a folder holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum FolderKind {
    /// Mail.
    Mail,
    /// A calendar.
    Calendar,
    /// Contacts.
    Contacts,
    /// Tasks.
    Tasks,
    /// Notes.
    Notes,
    /// A journal.
    Journal,
    /// Something else that is no mail.
    Other,
}

/// What an item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ItemKind {
    /// Mail: messages, reports about them, invitations and answers to those.
    Mail,
    /// An appointment.
    Calendar,
    /// A contact or a list of contacts.
    Contact,
    /// A task.
    Task,
    /// A note.
    Note,
    /// An entry of a journal.
    Journal,
    /// Something the program keeps for itself.
    Other,
}

/// Whether `class` is `family` or below it: `IPM.Task.Mine`, but not `IPM.TaskRequest`.
pub(crate) fn is_in(class: &str, family: &str) -> bool {
    class
        .get(..family.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(family))
        && matches!(class.as_bytes().get(family.len()), None | Some(b'.'))
}

impl FolderKind {
    pub(crate) fn of(class: &str) -> Self {
        if class.is_empty() {
            // Folders made by other programs often say nothing.
            return Self::Mail;
        }
        [
            ("IPF.Note", Self::Mail),
            ("IPF.Imap", Self::Mail),
            ("IPF.Appointment", Self::Calendar),
            ("IPF.Contact", Self::Contacts),
            ("IPF.Task", Self::Tasks),
            ("IPF.StickyNote", Self::Notes),
            ("IPF.Journal", Self::Journal),
        ]
        .into_iter()
        .find(|(family, _)| is_in(class, family))
        .map_or(Self::Other, |(_, kind)| kind)
    }
}

impl ItemKind {
    /// What is not known to be something else is mail: rather one item too many than a message lost.
    pub(crate) fn of(class: &str) -> Self {
        [
            ("IPM.Appointment", Self::Calendar),
            ("IPM.OLE.CLASS", Self::Calendar),
            ("IPM.Contact", Self::Contact),
            ("IPM.DistList", Self::Contact),
            ("IPM.AbchPerson", Self::Contact),
            ("IPM.Task", Self::Task),
            ("IPM.StickyNote", Self::Note),
            ("IPM.Activity", Self::Journal),
            ("IPM.Configuration", Self::Other),
            ("IPM.Microsoft", Self::Other),
        ]
        .into_iter()
        .find(|(family, _)| is_in(class, family))
        .map_or(Self::Mail, |(_, kind)| kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_by_their_class() {
        for (class, kind) in [
            ("", FolderKind::Mail),
            ("IPF.Note", FolderKind::Mail),
            ("ipf.note.OutlookHomepage", FolderKind::Mail),
            ("IPF.Appointment", FolderKind::Calendar),
            ("IPF.Contact.MOC.QuickContacts", FolderKind::Contacts),
            ("IPF.Task", FolderKind::Tasks),
            ("IPF.StickyNote", FolderKind::Notes),
            ("IPF.Journal", FolderKind::Journal),
            ("IPF.Notes", FolderKind::Other),
            ("IPF.Configuration", FolderKind::Other),
        ] {
            assert_eq!(FolderKind::of(class), kind, "{class}");
        }
    }

    #[test]
    fn items_by_their_class() {
        for (class, kind) in [
            ("IPM.Note", ItemKind::Mail),
            ("IPM.Note.SMIME.MultipartSigned", ItemKind::Mail),
            ("REPORT.IPM.Note.NDR", ItemKind::Mail),
            ("IPM.Schedule.Meeting.Request", ItemKind::Mail),
            ("IPM.TaskRequest", ItemKind::Mail),
            ("IPM.Post", ItemKind::Mail),
            ("", ItemKind::Mail),
            ("é", ItemKind::Mail),
            ("IPM.Appointment", ItemKind::Calendar),
            ("ipm.contact", ItemKind::Contact),
            ("IPM.DistList", ItemKind::Contact),
            ("IPM.Task.Mine", ItemKind::Task),
            ("IPM.StickyNote", ItemKind::Note),
            ("IPM.Activity", ItemKind::Journal),
            ("IPM.Microsoft.FolderDesign.NamedView", ItemKind::Other),
        ] {
            assert_eq!(ItemKind::of(class), kind, "{class}");
        }
    }
}
