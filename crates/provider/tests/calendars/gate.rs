//! A gate before a fake server that passes everything on, and loses one request or one answer when it is told to: so that a
//! failure can be planted at every single call of something that takes many.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

use crate::world::Mishap;

#[derive(Default)]
struct State {
    passed: usize,
    fails: Option<(usize, Mishap)>,
    /// Requests from this one on wait.
    closed_from: Option<usize>,
}

/// It is open as long as the test runs.
#[derive(Clone)]
pub(crate) struct Gate {
    at: Url,
    state: Arc<Mutex<State>>,
}

impl Gate {
    /// A gate before the server at `behind`.
    pub(crate) async fn before(behind: &Url) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut at = behind.clone();
        at.set_port(Some(listener.local_addr().unwrap().port()))
            .unwrap();
        let gate = Self {
            at,
            state: Arc::default(),
        };
        let (behind, open) = (behind.clone(), gate.clone());
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let (gate, behind) = (open.clone(), behind.clone());
                // A connection that breaks is what some tests ask for.
                tokio::spawn(async move { gate.pass(client, &behind).await });
            }
        });
        gate
    }

    pub(crate) fn url(&self) -> Url {
        self.at.clone()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// How many requests came by.
    pub(crate) fn passed(&self) -> usize {
        self.state().passed
    }

    /// The request after so many others goes wrong.
    pub(crate) fn fail(&self, after: usize, mishap: Mishap) {
        let mut state = self.state();
        state.fails = Some((state.passed + after, mishap));
    }

    /// Every request from this one on, counted from the first ever, waits until this is said anew.
    pub(crate) fn close_from(&self, which: Option<usize>) {
        self.state().closed_from = which;
    }

    /// Until this many requests came.
    pub(crate) async fn reached(&self, count: usize) {
        while self.passed() < count {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    /// Nothing goes wrong any more.
    pub(crate) fn recover(&self) {
        self.state().fails = None;
    }

    async fn pass(&self, mut client: TcpStream, behind: &Url) -> io::Result<()> {
        let request = message(&mut client).await?;
        let number = {
            let mut state = self.state();
            state.passed += 1;
            state.passed - 1
        };
        let is_closed = || self.state().closed_from.is_some_and(|from| number >= from);
        while is_closed() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        let mishap = {
            self.state()
                .fails
                .filter(|(which, _)| *which == number)
                .map(|(_, mishap)| mishap)
        };
        if matches!(mishap, Some(Mishap::Refused)) {
            return Ok(());
        }
        if matches!(mishap, Some(Mishap::Denied)) {
            // As both Microsoft and Google say it, each reading its own words.
            let body = r#"{"error": {"code": "ErrorAccessDenied", "message": "A made-up message.", "errors": [{"reason": "forbidden"}]}}"#;
            let head =
                "HTTP/1.1 403 Forbidden\r\ncontent-type: application/json\r\nconnection: close\r\n";
            let answer = format!("{head}content-length: {}\r\n\r\n{body}", body.len());
            client.write_all(answer.as_bytes()).await?;
            return client.shutdown().await;
        }
        let mut server = TcpStream::connect(authority(behind)).await?;
        server.write_all(&request).await?;
        let answer = message(&mut server).await?;
        if matches!(mishap, Some(Mishap::LostAnswer)) {
            return Ok(());
        }
        // Whatever leads further leads through the gate again. Both addresses are of one length, or the length is wrong.
        let (from, to) = (authority(behind), authority(&self.at));
        let answer = replaced(&answer, from.as_bytes(), to.as_bytes());
        client.write_all(&answer).await?;
        client.shutdown().await
    }
}

fn authority(url: &Url) -> String {
    format!("{}:{}", url.host_str().unwrap(), url.port().unwrap())
}

/// One message with its body, and the wish to end the connection after it.
async fn message(from: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut all = Vec::new();
    let head = loop {
        if let Some(end) = all.windows(4).position(|four| four == b"\r\n\r\n") {
            break end;
        }
        if from.read_buf(&mut all).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    };
    let words = String::from_utf8(all[..head].to_vec()).unwrap();
    let mut length = 0;
    let mut lines = Vec::new();
    for line in words.split("\r\n") {
        let name = line.split(':').next().unwrap().to_ascii_lowercase();
        assert_ne!(name, "transfer-encoding", "the fakes say how long it is");
        if name == "content-length" {
            length = line.split(':').nth(1).unwrap().trim().parse().unwrap();
        }
        if name != "connection" {
            lines.push(line);
        }
    }
    lines.push("connection: close");
    let mut body = all.split_off(head + 4);
    while body.len() < length {
        if from.read_buf(&mut body).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
    let mut message = lines.join("\r\n").into_bytes();
    message.extend(b"\r\n\r\n");
    message.extend(body);
    Ok(message)
}

fn replaced(all: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len(), "two ports of one length");
    let mut all = all.to_vec();
    let mut at = 0;
    while at + from.len() <= all.len() {
        if &all[at..at + from.len()] == from {
            all[at..at + from.len()].copy_from_slice(to);
            at += from.len();
        } else {
            at += 1;
        }
    }
    all
}
