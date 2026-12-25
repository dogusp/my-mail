//! The user's own calendars at a `CalDAV` server. A new one has an address of our choosing, so that it is never made twice.

use my_mail_dav::{Collection, DavError, Look};
use my_mail_model::{CalendarOutcome, RemoteId, Rgb};

use super::{CalDav, Listed, Main, calendar};
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::managing::{NewCalendar, saved};

fn look(name: Option<&str>, colour: Option<Rgb>) -> Look {
    Look {
        name: name.map(str::to_owned),
        colour: colour.map(|colour| colour.to_string()),
    }
}

impl CalDav {
    fn remember(&self, collection: &Collection) {
        self.session(|session| {
            let listed = Listed {
                collection: collection.clone(),
                fresh: None,
            };
            session.collections.insert(collection.href.clone(), listed);
        });
    }

    pub(in crate::calendar) async fn new_calendar(
        &self,
        new: &NewCalendar<'_>,
    ) -> Result<CalendarOutcome, CalendarError> {
        let homes = self.homes().await?;
        let look = look(Some(new.name), new.colour);
        let made = self
            .client
            .create_collection(&homes, &new.key.id(), &look)
            .await?;
        self.remember(&made);
        saved(
            calendar(&made, &Main::Unknown, &homes),
            Some(new.name),
            new.colour,
        )
    }

    pub(in crate::calendar) async fn change_calendar(
        &self,
        id: &RemoteId,
        name: Option<&str>,
        colour: Option<Rgb>,
    ) -> Result<CalendarOutcome, CalendarError> {
        let at = self.collection(&Self::href(id)?, true).await?;
        if !at.rights.rename {
            return Err(Refusal::NotYours.into());
        }
        let changed = self
            .client
            .change_collection(&at, &look(name, colour))
            .await?;
        self.remember(&changed);
        let main = self.main(&self.list(&[at.href]).await?).await?;
        let homes = self.homes().await?;
        saved(calendar(&changed, &main, &homes), name, colour)
    }

    pub(in crate::calendar) async fn delete_calendar(
        &self,
        id: &RemoteId,
    ) -> Result<CalendarOutcome, CalendarError> {
        let href = Self::href(id)?;
        // Which one is the main one, or the last, can have changed since the list was read.
        let found = self.list(std::slice::from_ref(&href)).await?;
        let main = self.main(&found).await?;
        if main.is(&href) {
            return Err(Refusal::MainCalendar.into());
        }
        let at = self.collection(&href, true).await?;
        if !at.rights.delete {
            return Err(Refusal::NotYours.into());
        }
        match self.client.delete_collection(&at).await {
            // The server knows better (RFC 6638 4.3).
            Err(DavError::Refused { conditions, .. })
                if conditions
                    .iter()
                    .any(|one| one == "default-calendar-needed") =>
            {
                return Err(Refusal::MainCalendar.into());
            }
            done => done?,
        }
        self.session(|session| session.collections.remove(&at.href));
        Ok(CalendarOutcome::Gone)
    }
}
