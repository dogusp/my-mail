//! Google and the servers of calendars and contacts that a test of the whole application puts up on this computer (feature
//! `test-endpoints`). No build that is shipped has it.

use my_mail_dav::{Finder, TestNetwork};
use my_mail_gmail::sign_in::{GoogleAccounts, GoogleAuthenticator, SignInConfig};
use my_mail_gmail::{GmailConfig, GmailEndpoint};
use my_mail_google::ServiceConfig;
use url::Url;

use super::ports::Vault;
use super::tokens::{Davs, Google, Shared};
use super::{AccountsConfig, AccountsError};

/// A made-up Google: where one signs in, its mail, its calendar and its contacts.
#[derive(Debug, Clone)]
pub struct TestGoogle {
    accounts: GoogleAccounts,
    gmail: GmailEndpoint,
    calendar: Url,
    contacts: Url,
}

impl TestGoogle {
    /// `None` for an address that is not on this computer.
    #[must_use]
    pub fn at(accounts: Url, gmail: Url, calendar: Url, contacts: Url) -> Option<Self> {
        let is_here = |url: &Url| url.host_str() == Some("127.0.0.1");
        ([&accounts, &gmail, &calendar, &contacts]
            .into_iter()
            .all(is_here))
        .then_some(())?;
        Some(Self {
            accounts: GoogleAccounts::at(accounts).ok()?,
            gmail: GmailEndpoint::at(gmail).ok()?,
            calendar,
            contacts,
        })
    }
}

/// The servers of a test. What is not here is reached as always, which a test build refuses for every other computer.
#[derive(Debug, Clone, Default)]
pub struct TestServers {
    /// Google, for accounts with the user's own client.
    pub google: Option<TestGoogle>,
    /// The network in which servers of calendars and contacts are found.
    pub dav: Option<TestNetwork>,
}

impl AccountsConfig {
    /// The same, with these servers.
    #[must_use]
    pub fn with_test_servers(mut self, servers: TestServers) -> Self {
        self.test_servers = servers;
        self
    }
}

impl TestServers {
    /// Puts them in place of the real ones, before anything is asked.
    pub(super) async fn take_over<V: Vault>(self, shared: &Shared<V>) -> Result<(), AccountsError> {
        if let Some(google) = self.google {
            let sign_in = SignInConfig::default().with_accounts(google.accounts);
            let made = Google {
                authenticator: GoogleAuthenticator::new(sign_in)
                    .map_err(|error| AccountsError::TestServers(error.into()))?,
                gmail: GmailConfig::default().with_endpoint(google.gmail),
                calendar: ServiceConfig::calendar().at(google.calendar),
                contacts: ServiceConfig::contacts().at(google.contacts),
            };
            shared.google.get_or_init(|| made);
        }
        if let Some(network) = self.dav {
            let finder = Finder::for_tests(network.clone())
                .await
                .map_err(|error| AccountsError::TestServers(error.into()))?;
            let made = Davs {
                finder,
                network: Some(network),
                first_pause: Davs::FIRST_PAUSE,
            };
            shared.davs.get_or_init(|| std::future::ready(made)).await;
        }
        Ok(())
    }
}
