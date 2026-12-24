//! The user's own calendars at Google. The name is the calendar's, for everybody; the colour is the user's own.

use my_mail_gmail::AccessTokens;
use my_mail_google::{Calendar, CalendarColour, CalendarId};
use my_mail_model::{CalendarOutcome, RemoteId, Rgb};

use super::{Google, calendar, calendar_id};
use crate::calendar::Attempt;
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::managing::{NewCalendar, saved};
use crate::error::ErrorKind;

/// A colour with that of words on it, black or white: whichever is easier to read.
fn with_words(colour: Rgb) -> CalendarColour {
    let Rgb([red, green, blue]) = colour;
    let light = 299 * u32::from(red) + 587 * u32::from(green) + 114 * u32::from(blue);
    CalendarColour {
        ground: u32::from_be_bytes([0, red, green, blue]),
        words: if light > 128_000 {
            0x00_0000
        } else {
            0xff_ffff
        },
    }
}

impl<G: AccessTokens> Google<G> {
    pub(in crate::calendar) async fn new_calendar(
        &self,
        new: &NewCalendar<'_>,
        attempt: Attempt,
    ) -> Result<CalendarOutcome, CalendarError> {
        let mut made = None;
        if attempt == Attempt::Again {
            let all = self.client.calendars().await?;
            let own: Vec<_> = all
                .all
                .into_iter()
                .filter(|one| one.rights().can_rename)
                .collect();
            let found = new.among(&own, |one| (one.id.as_str(), &one.name));
            made = found.map(|one| one.id.clone());
            if made.is_none() && all.unreadable > 0 {
                // It can be one of those.
                return Err(CalendarError::Unsettled);
            }
        }
        let id = if let Some(id) = made {
            id
        } else {
            let zone = self.own.iana_name().unwrap_or("UTC");
            self.client.create_calendar(new.name, zone).await?
        };
        let now = self.coloured(&id, new.colour).await?;
        saved(now.as_ref().and_then(calendar), Some(new.name), new.colour)
    }

    /// A calendar after it was given a colour, when one is wished; `None` when it is not there.
    async fn coloured(
        &self,
        id: &CalendarId,
        colour: Option<Rgb>,
    ) -> Result<Option<Calendar>, CalendarError> {
        if let Some(colour) = colour {
            let shown = self
                .client
                .show_calendar(id, None, Some(with_words(colour)));
            match shown.await {
                // The rest is done; the colour stays on this computer.
                Err(error)
                    if matches!(
                        ErrorKind::from(error.kind()),
                        ErrorKind::AccessDenied | ErrorKind::Other
                    ) => {}
                shown => return Ok(shown?),
            }
        }
        Ok(self.client.calendar(id).await?)
    }

    pub(in crate::calendar) async fn change_calendar(
        &self,
        id: &RemoteId,
        name: Option<&str>,
        colour: Option<Rgb>,
    ) -> Result<CalendarOutcome, CalendarError> {
        let id = calendar_id(id)?;
        let Some(now) = self.client.calendar(&id).await? else {
            return Ok(CalendarOutcome::Gone);
        };
        if let Some(name) = name {
            if !now.rights().can_rename {
                return Err(Refusal::NotYours.into());
            }
            if !self.client.rename_calendar(&id, name).await? {
                return Ok(CalendarOutcome::Gone);
            }
        }
        match self.coloured(&id, colour).await? {
            Some(now) => saved(calendar(&now), name, colour),
            None => Ok(CalendarOutcome::Gone),
        }
    }

    pub(in crate::calendar) async fn delete_calendar(
        &self,
        id: &RemoteId,
    ) -> Result<CalendarOutcome, CalendarError> {
        let id = calendar_id(id)?;
        let Some(now) = self.client.calendar(&id).await? else {
            return Ok(CalendarOutcome::Gone);
        };
        if now.is_primary {
            return Err(Refusal::MainCalendar.into());
        }
        if !now.rights().can_delete {
            return Err(Refusal::NotYours.into());
        }
        self.client.delete_calendar(&id).await?;
        Ok(CalendarOutcome::Gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_can_be_read_on_every_colour() {
        for (colour, ground, words) in [
            ([0xff, 0xff, 0xff], 0xff_ffff, 0),
            ([0xff, 0xb9, 0x00], 0xff_b900, 0),
            ([0, 0, 0], 0, 0xff_ffff),
            ([0x1d, 0x6f, 0xd0], 0x1d_6fd0, 0xff_ffff),
        ] {
            assert_eq!(with_words(Rgb(colour)), CalendarColour { ground, words });
        }
    }
}
