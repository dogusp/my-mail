//! A whole calendar of a server: its files as they are, with all that my-mail has no place for.

use my_mail_dav::Href;
use my_mail_ical::Calendar;
use my_mail_model::RemoteId;

use super::CalDav;
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::saving::{SaveLoss, SavedEvent, SavedEvents};
use crate::copies::EveryFile;

/// A calendar that is being read.
#[derive(Debug)]
pub struct Reading {
    client: CalDav,
    at: Href,
    files: EveryFile,
}

fn saved(file: Calendar, is_whole: bool) -> SavedEvent {
    let first = file.series.first().and_then(|series| series.any());
    let title = first.map(my_mail_ical::Event::summary).unwrap_or_default();
    let mut losses = Vec::new();
    if !is_whole {
        // Lines that are none, or an end that never came.
        losses.push(SaveLoss::Detail("VCALENDAR".to_owned()));
    }
    // A method would make an invitation of the whole file.
    let calendar = file.without_method();
    SavedEvent {
        calendar,
        title,
        losses,
    }
}

impl CalDav {
    pub(in crate::calendar) fn read_whole(&self, calendar: &RemoteId) -> Result<Reading, Refusal> {
        Ok(Reading {
            client: self.clone(),
            at: Self::href(calendar)?,
            files: EveryFile::default(),
        })
    }
}

impl Reading {
    pub(in crate::calendar) async fn next(&mut self) -> Result<Option<SavedEvents>, CalendarError> {
        let at = self
            .client
            .collection(&self.at, self.files.is_new())
            .await?;
        let found = self.files.next(&self.client.client, &at).await?;
        Ok(found.map(|(items, unreadable)| {
            let events = items.into_iter().map(|item| {
                let is_whole = item.is_whole();
                saved(item.file, is_whole)
            });
            SavedEvents {
                events: events.collect(),
                unreadable,
            }
        }))
    }
}
