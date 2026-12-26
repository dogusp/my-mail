//! The stand-in for Microsoft's identity platform (`wiremock`, on this computer, made-up people and tokens). It needs
//! nothing of a system: the desk uses it on Linux, and `app/tests/tour.rs` everywhere.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use my_mail_model::IdentityKey;
use serde_json::json;
use url::Url;
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};

pub(crate) const TENANT: &str = "aaaabbbb-0000-cccc-1111-dddd2222eeee";
/// The people the fake platform signs in, by [`Desk::person`].
pub(crate) struct Person {
    pub(crate) object: &'static str,
    pub(crate) address: &'static str,
    pub(crate) name: &'static str,
}

pub(crate) const PEOPLE: [Person; 2] = [
    Person {
        object: "11112222-bbbb-3333-cccc-4444dddd5555",
        address: "person@example.com",
        name: "Test Person",
    },
    Person {
        object: "66667777-eeee-8888-ffff-9999aaaa0000",
        address: "second@example.org",
        name: "Second Person",
    },
];

pub(crate) fn key(person: usize) -> IdentityKey {
    IdentityKey {
        tenant_id: TENANT.parse().unwrap(),
        object_id: PEOPLE[person].object.parse().unwrap(),
    }
}

/// What the fake platform's token endpoint answers next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Tokens for the person [`Desk::person`] names.
    Tokens,
    /// The same, and the user allowed the contacts.
    Contacts,
    /// AADSTS65001: an administrator has to approve the app (Microsoft's recorded answer).
    Consent,
}

/// Microsoft's recorded answer for AADSTS65001.
fn consent_answer() -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../crates/auth/tests/fixtures/error-65001.json"),
    )
    .expect("the recorded AADSTS65001 answer")
}

/// Where the sign-in page leads back to, with a code.
fn back(authorize_url: &Url) -> Url {
    let query: HashMap<String, String> = authorize_url.query_pairs().into_owned().collect();
    let answer = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("code", "fake-code")
        .append_pair("state", &query["state"])
        .finish();
    Url::parse(&format!("{}/?{answer}", query["redirect_uri"])).unwrap()
}

/// The browser follows the sign-in page's redirect back to my-mail with a code.
pub(crate) async fn follow(authorize_url: &str) {
    let back = back(&Url::parse(authorize_url).unwrap());
    my_mail_auth::guard::local_only(&back);
    let _ = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
        .get(back)
        .send()
        .await;
}

/// The sign-in page for a real browser: it signs in at once, and leads back to my-mail as Microsoft's does.
pub(crate) async fn page(server: &MockServer) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(r"^/[^/]+/oauth2/v2\.0/authorize$"))
        .respond_with(|request: &Request| {
            ResponseTemplate::new(302).insert_header("location", back(&request.url).as_str())
        })
        .mount(server)
        .await;
}

/// The fake identity platform: it signs in the person [`Desk::person`] names, or gives the next
/// of `answers`.
pub(crate) async fn platform(
    server: &MockServer,
    person: Arc<AtomicUsize>,
    answers: Arc<Mutex<Vec<Answer>>>,
) {
    let serial = Arc::new(Mutex::new(0_u32));
    Mock::given(matchers::method("POST"))
        .and(matchers::path_regex(r"^/[^/]+/oauth2/v2\.0/token$"))
        .respond_with(move |request: &Request| {
            let answer = {
                let mut answers = answers.lock().unwrap();
                if answers.is_empty() {
                    Answer::Tokens
                } else {
                    answers.remove(0)
                }
            };
            if answer == Answer::Consent {
                return ResponseTemplate::new(400)
                    .insert_header("content-type", "application/json; charset=utf-8")
                    .set_body_string(consent_answer());
            }
            let form: HashMap<String, String> = url::form_urlencoded::parse(&request.body)
                .into_owned()
                .collect();
            // Contacts, colleagues' calendars and the directory are asked for only when they are used, and then stay allowed.
            let mut further = String::new();
            for name in [
                "Contacts.ReadWrite",
                "Calendars.ReadWrite.Shared",
                "User.ReadBasic.All",
            ] {
                let asked = form.get("scope").is_some_and(|asked| asked.contains(name));
                if asked || (answer == Answer::Contacts && name == "Contacts.ReadWrite") {
                    further.push_str(" https://graph.microsoft.com/");
                    further.push_str(name);
                }
            }
            let mut serial = serial.lock().unwrap();
            *serial += 1;
            let who = &PEOPLE[person.load(Ordering::SeqCst)];
            let claims = json!({
                "ver": "2.0",
                "iss": format!("https://login.microsoftonline.com/{TENANT}/v2.0"),
                "aud": form["client_id"],
                "exp": 4_000_000_000_u64,
                "iat": 1_765_000_000_u64,
                "oid": who.object,
                "tid": TENANT,
                "preferred_username": who.address,
                "name": who.name,
            });
            let id_token = format!(
                "{}.{}.ZmFrZS1zaWduYXR1cmU",
                URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"RS256","kid":"fake-key"}"#),
                URL_SAFE_NO_PAD.encode(claims.to_string())
            );
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/json; charset=utf-8")
                .set_body_string(
                    json!({
                        "token_type": "Bearer",
                        "scope": format!(
                            "openid profile email https://graph.microsoft.com/Mail.ReadWrite https://graph.microsoft.com/User.Read{further}"
                        ),
                        "expires_in": 3599,
                        "access_token": format!("FAKE-ACCESS-TOKEN-{serial}"),
                        "refresh_token": format!("FAKE-REFRESH-TOKEN-{serial}"),
                        "id_token": id_token,
                    })
                    .to_string(),
                )
        })
        .mount(server)
        .await;
}
