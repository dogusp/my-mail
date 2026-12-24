//! The connections of one mailbox: how many, for what, and when to try again.
//!
//! At most three are open: one that waits for news, one for work, one more when needed. A server that
//! refuses one lowers the number, down to a single connection; waiting for news is then broken off
//! whenever there is work. A refused sign-in is never repeated by itself, because servers lock
//! accounts.

use std::fmt;
use std::future::Future;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use my_mail_net::{Credential, Host, TlsClient};
use tokio::sync::Notify;
use tokio::time::{Instant, sleep_until, timeout_at};

use crate::connection::{Connection, FolderRef, Greeted, ImapServer};
use crate::error::{CredentialUnavailable, ImapError, ServerReply};
use crate::idle::{Hints, IdleEnd, IdlePeriod};
use crate::mutf7::MailboxName;

/// The most connections to one mailbox. Many servers allow ten for a whole household.
const MOST_CONNECTIONS: usize = 3;
/// After how long unused a connection is asked whether it still lives before work is given to it.
const CHECK_AFTER: Duration = Duration::from_secs(30);
/// How long that may take.
const CHECK_LIMIT: Duration = Duration::from_secs(10);
/// How long work waits for a free connection.
const WAIT_FOR_CONNECTION: Duration = Duration::from_mins(5);

/// A connection that waited for news for less than this and broke has something wrong with it.
const SHORTEST_WATCH: Duration = Duration::from_mins(1);
/// After so many sign-ins in a row that were refused without the server saying that it was the
/// password, or that it was not, it is taken to be the password. Servers lock accounts after a
/// few more.
const MOST_VAGUE_REFUSALS: u32 = 3;

/// Where the client gets what it signs in with.
pub trait Credentials: Send + Sync + 'static {
    /// The password, or a token good for at least a few minutes.
    fn credential(&self) -> impl Future<Output = Result<Credential, CredentialUnavailable>> + Send;

    /// The server refused this credential. Returns whether [`Credentials::credential`] can give another
    /// one without the user, such as a fresh token; the client then tries once more. A password
    /// source says no.
    fn refused(&self, credential: &Credential) -> impl Future<Output = bool> + Send;
}

impl<T: Credentials> Credentials for Arc<T> {
    fn credential(&self) -> impl Future<Output = Result<Credential, CredentialUnavailable>> + Send {
        T::credential(self)
    }

    fn refused(&self, credential: &Credential) -> impl Future<Output = bool> + Send {
        T::refused(self, credential)
    }
}

/// What a connection is wanted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Work,
    /// Waiting for news gives way to work.
    News,
}

struct Pool {
    limit: usize,
    /// How many are borrowed, or being opened. The resting ones are not in it.
    open: usize,
    resting: Vec<(Connection, Instant)>,
    /// How many wait for a connection to work with.
    waiting: usize,
    /// Set when the server refused the sign-in.
    sign_in_needed: bool,
    /// Refusals since the last sign-in that worked which may or may not be about the password.
    vague_refusals: u32,
    period: IdlePeriod,
    /// Counts up when all connections are to be thrown away.
    generation: u64,
}

struct Shared<C> {
    server: ImapServer,
    tls: TlsClient,
    credentials: C,
    pool: Mutex<Pool>,
    /// A connection was given back, or may be opened.
    freed: Notify,
    /// Work waits for a connection.
    wanted: Notify,
    /// One sign-in at a time: two at once with a wrong password are two mistakes in the server's
    /// count.
    signing_in: tokio::sync::Mutex<()>,
}

/// The mailbox of one account on an IMAP server. Cheap to clone; clones share the connections.
pub struct ImapClient<C> {
    shared: Arc<Shared<C>>,
}

impl<C> Clone for ImapClient<C> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<C> fmt::Debug for ImapClient<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImapClient")
            .field("connections", &self.shared.pool().open)
            .finish_non_exhaustive()
    }
}

impl<C> Shared<C> {
    fn pool(&self) -> MutexGuard<'_, Pool> {
        // The state is plain numbers and is right after every step, also if a thread panicked.
        self.pool.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The right to one connection; given back when dropped, also when connecting is cancelled.
struct Slot<C> {
    shared: Arc<Shared<C>>,
    generation: u64,
}

impl<C> Drop for Slot<C> {
    fn drop(&mut self) {
        self.shared.pool().open -= 1;
        self.shared.freed.notify_waiters();
    }
}

/// A connection borrowed from the client. Given back when dropped; one that failed or was
/// interrupted is closed instead.
pub struct Lease<C> {
    /// Both are there until the lease is dropped.
    connection: Option<Connection>,
    slot: Option<Slot<C>>,
}

impl<C> fmt::Debug for Lease<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Lease").field(&self.connection).finish()
    }
}

impl<C> Deref for Lease<C> {
    type Target = Connection;

    #[expect(
        clippy::expect_used,
        reason = "set when the lease is made and taken only when it is dropped"
    )]
    fn deref(&self) -> &Connection {
        self.connection.as_ref().expect("a lease has a connection")
    }
}

impl<C> DerefMut for Lease<C> {
    #[expect(
        clippy::expect_used,
        reason = "set when the lease is made and taken only when it is dropped"
    )]
    fn deref_mut(&mut self) -> &mut Connection {
        self.connection.as_mut().expect("a lease has a connection")
    }
}

impl<C> Drop for Lease<C> {
    fn drop(&mut self) {
        let (Some(connection), Some(slot)) = (self.connection.take(), self.slot.take()) else {
            return;
        };
        if connection.is_usable() {
            let mut pool = slot.shared.pool();
            // Borrowed and resting ones together are what the server counts.
            if pool.generation == slot.generation && pool.open + pool.resting.len() <= pool.limit {
                pool.resting.push((connection, Instant::now()));
            }
        }
        // Only now does the place count as free, so that whoever takes it finds the connection.
        drop(slot);
    }
}

/// Why watching a folder ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum WatchEnd {
    /// Something changed: check the folders.
    News(Hints),
    /// The caller stopped it.
    Stopped,
}

impl<C: Credentials> ImapClient<C> {
    /// A client; nothing is connected yet.
    ///
    /// `connections` is the number found out before ([`ImapClient::connection_limit`]), or `None`.
    #[must_use]
    pub fn new(
        server: ImapServer,
        tls: TlsClient,
        credentials: C,
        connections: Option<usize>,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                server,
                tls,
                credentials,
                pool: Mutex::new(Pool {
                    limit: connections
                        .unwrap_or(MOST_CONNECTIONS)
                        .clamp(1, MOST_CONNECTIONS),
                    open: 0,
                    resting: Vec::new(),
                    waiting: 0,
                    sign_in_needed: false,
                    vague_refusals: 0,
                    period: IdlePeriod::default(),
                    generation: 0,
                }),
                freed: Notify::new(),
                wanted: Notify::new(),
                signing_in: tokio::sync::Mutex::new(()),
            }),
        }
    }

    /// The server.
    #[must_use]
    pub fn host(&self) -> &Host {
        &self.shared.server.host
    }

    /// How many connections the server was found to allow, to remember for the next start.
    #[must_use]
    pub fn connection_limit(&self) -> usize {
        self.shared.pool().limit
    }

    /// There is something new to sign in with: a refused sign-in may be tried again.
    pub fn credentials_changed(&self) {
        let mut pool = self.shared.pool();
        pool.sign_in_needed = false;
        pool.vague_refusals = 0;
    }

    /// Throws away every connection: the network changed, or the computer slept. Whoever uses one now
    /// finds out by himself.
    pub fn reset(&self) {
        let old = {
            let mut pool = self.shared.pool();
            pool.generation += 1;
            std::mem::take(&mut pool.resting)
        };
        drop(old);
        self.shared.freed.notify_waiters();
    }

    /// Closes the connections nobody used for so long, politely.
    pub async fn close_unused(&self, longer_than: Duration) {
        let old: Vec<Connection> = {
            let mut pool = self.shared.pool();
            let (old, rest) = std::mem::take(&mut pool.resting)
                .into_iter()
                .partition(|(_, since)| since.elapsed() >= longer_than);
            pool.resting = rest;
            let old: Vec<(Connection, Instant)> = old;
            old.into_iter().map(|(connection, _)| connection).collect()
        };
        for connection in old {
            connection.close().await;
        }
    }

    /// A connection to work with, signed in. It waits when all are in use.
    ///
    /// # Errors
    ///
    /// [`ImapError::SignInNeeded`] after a refused sign-in until
    /// [`ImapClient::credentials_changed`], [`ImapError::Timeout`] when none became free, or what
    /// connecting said.
    pub async fn connection(&self) -> Result<Lease<C>, ImapError> {
        self.lease(Purpose::Work, None).await
    }

    /// The same, if possible one that has `folder` open.
    ///
    /// # Errors
    ///
    /// As [`ImapClient::connection`].
    pub async fn connection_for(&self, folder: &MailboxName) -> Result<Lease<C>, ImapError> {
        self.lease(Purpose::Work, Some(folder)).await
    }

    async fn lease(
        &self,
        purpose: Purpose,
        folder: Option<&MailboxName>,
    ) -> Result<Lease<C>, ImapError> {
        let end = Instant::now() + WAIT_FOR_CONNECTION;
        // Kept until there is a connection, so that news do not take it first.
        let mut waiting = None;
        loop {
            // Asked for before looking, so that nothing given back in between is missed.
            let mut freed = std::pin::pin!(self.shared.freed.notified());
            freed.as_mut().enable();
            match self.take_place(purpose, folder)? {
                Place::Resting(mut lease, unused_for) => {
                    if unused_for < CHECK_AFTER || lease.is_alive(CHECK_LIMIT).await {
                        return Ok(*lease);
                    }
                    tracing::debug!("a resting connection was dead");
                }
                Place::New(slot) => {
                    if let Some(lease) = self.connect(slot).await? {
                        return Ok(lease);
                    }
                }
                Place::None => {
                    if purpose == Purpose::Work && waiting.is_none() {
                        waiting = Some(Waiting::new(&self.shared));
                    }
                    timeout_at(end, freed)
                        .await
                        .map_err(|_| ImapError::Timeout)?;
                }
            }
        }
    }

    fn take_place(
        &self,
        purpose: Purpose,
        folder: Option<&MailboxName>,
    ) -> Result<Place<C>, ImapError> {
        let mut pool = self.shared.pool();
        if pool.sign_in_needed {
            return Err(ImapError::SignInNeeded);
        }
        // News let waiting work go first, or with a single connection they would take it in turns
        // with nobody getting anything done.
        if pool.open >= pool.limit || (purpose == Purpose::News && pool.waiting > 0) {
            return Ok(Place::None);
        }
        pool.open += 1;
        let slot = Slot {
            shared: Arc::clone(&self.shared),
            generation: pool.generation,
        };
        let best = pool
            .resting
            .iter()
            .position(|(connection, _)| {
                folder.is_some() && connection.open_folder().map(|open| &open.name) == folder
            })
            .or(pool.resting.len().checked_sub(1));
        let Some(best) = best else {
            return Ok(Place::New(slot));
        };
        let (connection, since) = pool.resting.swap_remove(best);
        drop(pool);
        Ok(Place::Resting(
            Box::new(Lease {
                connection: Some(connection),
                slot: Some(slot),
            }),
            since.elapsed(),
        ))
    }

    /// Opens a connection. `None` when the server has enough of them but others are open, to wait for.
    async fn connect(&self, slot: Slot<C>) -> Result<Option<Lease<C>>, ImapError> {
        let _one_at_a_time = self.shared.signing_in.lock().await;
        // The sign-in before this one may have been refused meanwhile.
        if self.shared.pool().sign_in_needed {
            return Err(ImapError::SignInNeeded);
        }
        match self.sign_in().await {
            Ok(connection) => Ok(Some(Lease {
                connection: Some(connection),
                slot: Some(slot),
            })),
            Err(ImapError::TooManyConnections(reply)) => {
                {
                    let mut pool = self.shared.pool();
                    let others = pool.open - 1 + pool.resting.len();
                    let fewer = others.clamp(1, pool.limit);
                    if fewer < pool.limit {
                        tracing::debug!(limit = fewer, "the server allows fewer connections");
                        pool.limit = fewer;
                    }
                    if others == 0 {
                        // Not ours: other programs use them up.
                        return Err(ImapError::TooManyConnections(reply));
                    }
                }
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    async fn sign_in(&self) -> Result<Connection, ImapError> {
        let shared = &self.shared;
        let mut again = true;
        loop {
            // The credential first: without one the server need not be bothered.
            let credential = shared.credentials.credential().await?;
            let greeted = Greeted::connect(&shared.server, &shared.tls).await?;
            match greeted.sign_in(&credential).await {
                Err(ImapError::SignInRefused(reply)) => {
                    if again && shared.credentials.refused(&credential).await {
                        again = false;
                        continue;
                    }
                    return Err(shared.no_more_sign_ins(reply));
                }
                // The password was sent, and the server only said that it did not understand. Trying
                // on for ever could lock the account.
                Err(ImapError::Refused(reply))
                    if shared.count_vague_refusal() >= MOST_VAGUE_REFUSALS =>
                {
                    return Err(shared.no_more_sign_ins(reply));
                }
                Ok(connection) => {
                    shared.pool().vague_refusals = 0;
                    return Ok(connection);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Waits until something changes in `folder`, renewing the wait and the connection as needed, or
    /// until `stop` is ready. With a server that tells about all folders, news of those end it
    /// too.
    ///
    /// It uses a connection of its own, or gives way to work when there is only one. While it had
    /// given way, or was connecting again, changes may have been missed: check the folder before
    /// the first call and after an error.
    ///
    /// # Errors
    ///
    /// [`ImapError::Unsupported`] when the server cannot do this: ask every now and then instead.
    /// [`ImapError::Renumbered`], or what connecting said.
    pub async fn watch(
        &self,
        folder: FolderRef<'_>,
        stop: impl Future<Output = ()> + Send,
    ) -> Result<WatchEnd, ImapError> {
        let mut stop = std::pin::pin!(stop);
        let mut exists = None;
        loop {
            let mut lease = tokio::select! {
                biased;
                () = &mut stop => return Ok(WatchEnd::Stopped),
                lease = self.lease(Purpose::News, Some(folder.name)) => lease?,
            };
            let mut wanted = std::pin::pin!(self.shared.wanted.notified());
            wanted.as_mut().enable();
            if self.shared.gives_way() {
                drop(lease);
                tokio::task::yield_now().await;
                continue;
            }
            lease.notify_about_all_folders().await?;
            let open = lease.at(folder).await?;
            // Something arrived or left while the connection was away.
            let now = (open.exists, open.uid_next, open.highest_modseq);
            if exists.is_some_and(|before| before != now) {
                return Ok(WatchEnd::News(Hints {
                    everything: true,
                    ..Hints::default()
                }));
            }
            exists = Some(now);
            let period = self.shared.pool().period;
            let only_one = async {
                loop {
                    wanted.as_mut().await;
                    if self.shared.gives_way() {
                        return;
                    }
                    wanted.set(self.shared.wanted.notified());
                }
            };
            let began = Instant::now();
            let mut stopped = false;
            let end = lease
                .idle(folder, period, async {
                    tokio::select! {
                        () = &mut stop => stopped = true,
                        () = only_one => {}
                    }
                })
                .await;
            match end {
                Ok(IdleEnd::News(hints)) => return Ok(WatchEnd::News(hints)),
                Ok(_) if stopped => return Ok(WatchEnd::Stopped),
                Ok(IdleEnd::Quiet) if began.elapsed() < SHORTEST_WATCH => {
                    // The server ended it by itself, at once: asking again without a pause would keep
                    // both busy for ever. Work can have the connection meanwhile.
                    drop(lease);
                    tokio::select! {
                        () = &mut stop => return Ok(WatchEnd::Stopped),
                        () = sleep_until(began + SHORTEST_WATCH) => {}
                    }
                }
                Ok(IdleEnd::Quiet | IdleEnd::Stopped) => {}
                // A connection that lasted and then ended is ordinary: servers close them, and routers
                // forget them. One that ends at once is an error, or this would go in circles.
                Err(error @ (ImapError::Timeout | ImapError::Broken(_) | ImapError::Closed(_)))
                    if began.elapsed() >= SHORTEST_WATCH =>
                {
                    if !matches!(error, ImapError::Closed(_)) {
                        self.shared.shorten(period);
                    }
                    return Ok(WatchEnd::News(Hints {
                        everything: true,
                        ..Hints::default()
                    }));
                }
                Err(error) => return Err(error),
            }
        }
    }
}

impl<C> Shared<C> {
    /// No password is sent any more until there is another one.
    fn no_more_sign_ins(&self, reply: ServerReply) -> ImapError {
        self.pool().sign_in_needed = true;
        // Whoever waits would wait for nothing.
        self.freed.notify_waiters();
        ImapError::SignInRefused(reply)
    }

    fn count_vague_refusal(&self) -> u32 {
        let mut pool = self.pool();
        pool.vague_refusals += 1;
        pool.vague_refusals
    }

    /// Whether a connection that waits for news is needed for work.
    fn gives_way(&self) -> bool {
        let pool = self.pool();
        pool.waiting > 0 && pool.open >= pool.limit
    }

    fn shorten(&self, period: IdlePeriod) {
        let mut pool = self.pool();
        if pool.period == period {
            pool.period = period.shorter();
        }
    }
}

enum Place<C> {
    Resting(Box<Lease<C>>, Duration),
    New(Slot<C>),
    None,
}

/// Counts whoever waits for a connection to work with.
struct Waiting<'a, C>(&'a Shared<C>);

impl<'a, C> Waiting<'a, C> {
    fn new(shared: &'a Shared<C>) -> Self {
        shared.pool().waiting += 1;
        shared.wanted.notify_waiters();
        Self(shared)
    }
}

impl<C> Drop for Waiting<'_, C> {
    fn drop(&mut self) {
        let last = {
            let mut pool = self.0.pool();
            pool.waiting -= 1;
            pool.waiting == 0
        };
        if last {
            // News may have a connection again.
            self.0.freed.notify_waiters();
        }
    }
}
