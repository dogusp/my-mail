//! What is asked of a server by itself: one file, and others' busy times.

use my_mail_dav::{BadAnswer, Collection, DavError, Entry, Href, Item};
use my_mail_ical::{Address, Calendar};
use my_mail_model::{EmailAddress, EventNews, NewItemKey, RemoteId, ShowAs, Timestamp};

use super::{CalDav, read_file};
use crate::calendar::busy::BusyTime;
use crate::calendar::error::{CalendarError, Refusal};
use crate::calendar::{Span, remote_id, times};

/// The most people of one question.
const AT_ONCE: usize = 100;

fn href(id: &str) -> Result<Href, Refusal> {
    id.parse()
        .map_err(|_| Refusal::Invalid("no address at a server"))
}

impl CalDav {
    /// The whole file, whichever event of it is meant.
    pub(in crate::calendar) async fn one_event(
        &self,
        calendar: &RemoteId,
        id: &RemoteId,
    ) -> Result<Vec<EventNews>, CalendarError> {
        let file = id.as_str().split('#').next().unwrap_or_default();
        let entry = Entry {
            href: href(file)?,
            listed: None,
        };
        let homes = self.homes().await?;
        let at = self.collection(&href(calendar.as_str())?, false).await?;
        let now = jiff::Timestamp::now();
        let found = self
            .client
            .fetch::<Calendar>(&at, &[entry], &[], now)
            .await?;
        if let Some(item) = found.items.first() {
            let news = read_file(item, &self.addresses(&homes), &self.own);
            return Ok(news.unwrap_or_default());
        }
        let id = remote_id(file);
        if !found.gone.is_empty() {
            return Ok(id.map(EventNews::Removed).into_iter().collect());
        }
        if !found.unreadable.is_empty() {
            return Ok(id.map(EventNews::Unreadable).into_iter().collect());
        }
        // The server did not give it, and says that it is there, or not whether it is.
        Err(DavError::BadAnswer(BadAnswer::Incomplete).into())
    }

    /// The file an event is in; `None` when it is gone.
    pub(super) async fn file_at(
        &self,
        id: &str,
        at: &Collection,
    ) -> Result<Option<Item<Calendar>>, CalendarError> {
        let file = id.split('#').next().unwrap_or_default();
        let entry = Entry {
            href: href(file)?,
            listed: None,
        };
        let now = jiff::Timestamp::now();
        let mut found = self
            .client
            .fetch::<Calendar>(at, &[entry], &[], now)
            .await?;
        if let Some(item) = found.items.pop() {
            return Ok(Some(item));
        }
        if !found.gone.is_empty() {
            return Ok(None);
        }
        if !found.unreadable.is_empty() {
            return Err(Refusal::NotReadWhole.into());
        }
        Err(DavError::BadAnswer(BadAnswer::Incomplete).into())
    }

    pub(in crate::calendar) async fn with_uid(
        &self,
        calendar: &RemoteId,
        uid: &str,
    ) -> Result<Vec<EventNews>, CalendarError> {
        let homes = self.homes().await?;
        let at = self.collection(&href(calendar.as_str())?, false).await?;
        let found = self.client.event_with_uid(&at, uid).await?;
        let me = self.addresses(&homes);
        let news = found.and_then(|item| read_file(&item, &me, &self.own));
        Ok(news.unwrap_or_default())
    }

    pub(in crate::calendar) async fn busy(
        &self,
        people: &[EmailAddress],
        span: Span,
    ) -> Result<Vec<Option<Vec<BusyTime>>>, CalendarError> {
        use my_mail_ical::Busy;
        let homes = self.homes().await?;
        if !homes.abilities().free_busy {
            return Ok(vec![None; people.len()]);
        }
        let (Some(from), Some(until)) =
            (times::from_model(span.from), times::from_model(span.until))
        else {
            return Err(Refusal::Invalid("a time beyond every calendar").into());
        };
        let people: Vec<Address> = people
            .iter()
            .map(|who| Address::mailbox(who.as_str()))
            .collect();
        let mut all = Vec::with_capacity(people.len());
        for some in people.chunks(AT_ONCE) {
            let now = Timestamp::now();
            let uid = NewItemKey::random(now).id();
            let now =
                times::from_model(now).ok_or(Refusal::Invalid("a clock beyond every calendar"))?;
            let found = self
                .client
                .free_busy(&homes, some, (from, until), &uid, now)
                .await?;
            all.extend(found.into_iter().map(|one| {
                let busy = one
                    .times?
                    .spans
                    .into_iter()
                    .map(|(from, until, how)| BusyTime {
                        from: times::to_model(from),
                        until: times::to_model(until),
                        show_as: match how {
                            Busy::Busy => ShowAs::Busy,
                            Busy::Tentative => ShowAs::Tentative,
                            Busy::Away => ShowAs::Away,
                            Busy::Free => ShowAs::Free,
                        },
                    });
                Some(busy.collect())
            }));
        }
        Ok(all)
    }
}
