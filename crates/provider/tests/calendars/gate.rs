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
    /// No request arrives after the one that fails.
    is_cut: bool,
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
        state.is_cut = false;
    }

    /// The same, and no later one arrives until it recovers.
    pub(crate) fn cut(&self, after: usize, mishap: Mishap) {
        self.fail(after, mishap);
        self.state().is_cut = true;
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

    /// Everything that comes over one connection goes on over one to the server. Both stay open, as a client keeps them: some
    /// tests make tens of thousands of requests, and each connection that is closed takes its port with it for a minute.
    async fn pass(&self, mut client: TcpStream, behind: &Url) -> io::Result<()> {
        let mut server = TcpStream::connect(authority(behind)).await?;
        loop {
            let request = message(&mut client).await?;
            if !self
                .pass_one(&request, &mut client, &mut server, behind)
                .await?
            {
                return Ok(());
            }
        }
    }

    /// Passes one request on and its answer back. `false` when that was the last one of the connection.
    async fn pass_one(
        &self,
        request: &[u8],
        client: &mut TcpStream,
        server: &mut TcpStream,
        behind: &Url,
    ) -> io::Result<bool> {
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
            let state = self.state();
            match state.fails {
                Some((which, mishap)) if which == number => Some(mishap),
                Some((which, _)) if state.is_cut && which < number => Some(Mishap::Refused),
                _ => None,
            }
        };
        if matches!(mishap, Some(Mishap::Refused)) {
            return Ok(false);
        }
        if matches!(mishap, Some(Mishap::Denied)) {
            // As both Microsoft and Google say it, each reading its own words.
            let body = r#"{"error": {"code": "ErrorAccessDenied", "message": "A made-up message.", "errors": [{"reason": "forbidden"}]}}"#;
            let head = "HTTP/1.1 403 Forbidden\r\ncontent-type: application/json\r\n";
            let answer = format!("{head}content-length: {}\r\n\r\n{body}", body.len());
            client.write_all(answer.as_bytes()).await?;
            return Ok(true);
        }
        server.write_all(request).await?;
        let answer = message(server).await?;
        if matches!(mishap, Some(Mishap::LostAnswer)) {
            return Ok(false);
        }
        // Whatever leads further leads through the gate again. Both addresses are of one length, or the length is wrong.
        let (from, to) = (authority(behind), authority(&self.at));
        let answer = replaced(&answer, from.as_bytes(), to.as_bytes());
        client.write_all(&answer).await?;
        Ok(true)
    }
}

fn authority(url: &Url) -> String {
    format!("{}:{}", url.host_str().unwrap(), url.port().unwrap())
}

/// One message with its body.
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
    for line in words.split("\r\n") {
        let name = line.split(':').next().unwrap().to_ascii_lowercase();
        assert_ne!(name, "transfer-encoding", "the fakes say how long it is");
        if name == "content-length" {
            length = line.split(':').nth(1).unwrap().trim().parse().unwrap();
        }
    }
    while all.len() < head + 4 + length {
        if from.read_buf(&mut all).await? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
    Ok(all)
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
