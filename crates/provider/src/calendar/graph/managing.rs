//! The user's own calendars at Microsoft. Outlook has nine colours: the nearest one is taken, and that it is another is said.

use my_mail_graph::{AccessTokens, CalendarChanges, CalendarColor, CalendarPlace};
use my_mail_model::{CalendarOutcome, RemoteId, Rgb};

use super::{Microsoft, calendar, colour, place};
use crate::calendar::Attempt;
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::managing::{NewCalendar, saved};

const COLOURS: [CalendarColor; 9] = [
    CalendarColor::Blue,
    CalendarColor::Green,
    CalendarColor::Orange,
    CalendarColor::Gray,
    CalendarColor::Yellow,
    CalendarColor::Teal,
    CalendarColor::Pink,
    CalendarColor::Brown,
    CalendarColor::Red,
];

/// Outlook's colour nearest to one.
fn nearest(wished: Rgb) -> CalendarColor {
    let distance = |named: &CalendarColor| {
        let Rgb(there) = colour(*named).unwrap_or(Rgb([0; 3]));
        let parts = there.iter().zip(wished.0);
        parts
            .map(|(there, wished)| u32::from(there.abs_diff(wished)).pow(2))
            .sum::<u32>()
    };
    COLOURS
        .into_iter()
        .min_by_key(distance)
        .unwrap_or(CalendarColor::Auto)
}

impl<M: AccessTokens> Microsoft<M> {
    pub(in crate::calendar) async fn new_calendar(
        &self,
        new: &NewCalendar<'_>,
        attempt: Attempt,
    ) -> Result<CalendarOutcome, CalendarError> {
        if attempt == Attempt::Again {
            let all = self.client.calendars().await?;
            let own: Vec<_> = all.into_iter().filter(|one| !one.is_shared).collect();
            let made = new.among(&own, |one| (one.id.as_str(), &one.name));
            if let Some(made) = made {
                return saved(calendar(made), Some(new.name), new.colour);
            }
        }
        let wished = new.colour.map_or(CalendarColor::Auto, nearest);
        let made = self.client.create_calendar(None, new.name, wished).await?;
        saved(calendar(&made), Some(new.name), new.colour)
    }

    /// One of the user's own; `None` when it is not there.
    async fn own_calendar(
        &self,
        id: &RemoteId,
    ) -> Result<Option<my_mail_graph::Calendar>, CalendarError> {
        let place = place(id)?;
        if matches!(place, CalendarPlace::Colleague(_)) {
            return Err(Refusal::NotYours.into());
        }
        let Some(now) = self.client.calendar(&place).await? else {
            return Ok(None);
        };
        if now.is_shared {
            return Err(Refusal::NotYours.into());
        }
        Ok(Some(now))
    }

    pub(in crate::calendar) async fn change_calendar(
        &self,
        id: &RemoteId,
        name: Option<&str>,
        wished: Option<Rgb>,
    ) -> Result<CalendarOutcome, CalendarError> {
        let Some(now) = self.own_calendar(id).await? else {
            return Ok(CalendarOutcome::Gone);
        };
        if !now.rights.edit {
            return Err(Refusal::NotYours.into());
        }
        let changes = CalendarChanges {
            name: name.map(str::to_owned),
            color: wished.map(nearest),
        };
        let now = self.client.change_calendar(&now.id, &changes).await?;
        saved(calendar(&now), name, wished)
    }

    pub(in crate::calendar) async fn delete_calendar(
        &self,
        id: &RemoteId,
    ) -> Result<CalendarOutcome, CalendarError> {
        let Some(now) = self.own_calendar(id).await? else {
            return Ok(CalendarOutcome::Gone);
        };
        if now.is_main {
            return Err(Refusal::MainCalendar.into());
        }
        if !now.rights.remove {
            return Err(Refusal::NotYours.into());
        }
        self.client.delete_calendar(&now.id).await?;
        Ok(CalendarOutcome::Gone)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_of_outlooks_is_itself_and_any_other_the_nearest() {
        for named in COLOURS {
            assert_eq!(nearest(colour(named).unwrap()), named);
        }
        for (wished, named) in [
            ([0x00, 0x80, 0x80], CalendarColor::Teal),
            ([0x1d, 0x6f, 0xd0], CalendarColor::Blue),
            ([0xc7, 0x16, 0x2b], CalendarColor::Red),
            ([0x7d, 0x85, 0x92], CalendarColor::Gray),
        ] {
            assert_eq!(nearest(Rgb(wished)), named);
        }
    }
}
