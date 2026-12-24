//! The fake server of a test.

use wiremock::MockServer;

/// A server that no other test had or gets.
///
/// `MockServer::start` gives one out of a pool, with the connections it had: a request that an earlier test left behind can
/// still arrive there, is counted in this test and gets its answers.
pub(crate) async fn own_server() -> MockServer {
    MockServer::builder().start().await
}
