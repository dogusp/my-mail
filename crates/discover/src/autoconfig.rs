//! The settings file of a domain (autoconfig, `config-v1.1.xml`), read as a stranger's text.
//!
//! No DTD and no entities but XML's own five, at most 256 KB, 16 levels, 20,000 pieces; what is not
//! understood is passed over. Only servers with encryption and a password are kept.

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::settings::{Encryption, Way};

/// The largest file read. The largest of Thunderbird's own has 9 KB.
pub(crate) const MAX_FILE: usize = 256 * 1024;
const MAX_DEPTH: usize = 16;
const MAX_EVENTS: usize = 20_000;
/// The longest text of one element that is kept.
const MAX_TEXT: usize = 1024;
/// The most servers of one kind, and the most domains, that are kept.
const MAX_SERVERS: usize = 20;
const MAX_DOMAINS: usize = 1000;

/// A file that is none, or that wants something no settings file needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a usable settings file")]
pub(crate) struct BadFile;

/// A server of the file, not yet checked. `Debug` is for the tests: nothing logs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileServer {
    pub(crate) host: String,
    pub(crate) way: Way,
    /// The template of the user name; empty when the file gives none.
    pub(crate) user: String,
    /// Whether it takes a password.
    pub(crate) password: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct File {
    /// Mail servers with encryption, the best first. POP3 is not kept.
    pub(crate) incoming: Vec<FileServer>,
    pub(crate) outgoing: Vec<FileServer>,
    /// The rest is of use only for the table.
    pub(crate) id: String,
    pub(crate) domains: Vec<String>,
    pub(crate) name: String,
    pub(crate) short_name: String,
    /// The page about turning access for mail apps on.
    pub(crate) turn_on: String,
}

/// A server while it is read.
#[derive(Default)]
struct Draft {
    host: String,
    port: String,
    socket: String,
    user: String,
    methods: Vec<String>,
}

impl Draft {
    fn set(&mut self, field: &str, value: &str) {
        let place = match field {
            "hostname" => &mut self.host,
            "port" => &mut self.port,
            "socketType" => &mut self.socket,
            "username" => &mut self.user,
            "authentication" => {
                if self.methods.len() < MAX_SERVERS {
                    self.methods.push(value.to_owned());
                }
                return;
            }
            _ => return,
        };
        // The first of several is the one the file prefers.
        if place.is_empty() {
            value.clone_into(place);
        }
    }

    /// `None` for a server without encryption, or none at all.
    fn finish(self) -> Option<FileServer> {
        let encryption = match self.socket.as_str() {
            "SSL" | "TLS" => Encryption::Tls,
            "STARTTLS" => Encryption::StartTls,
            _ => return None,
        };
        let port = self.port.parse().ok().filter(|port| *port != 0)?;
        if self.host.is_empty() {
            return None;
        }
        // `plain` and `secure` are the names of version 1.0. A file that says nothing means a password.
        let password = self.methods.is_empty()
            || self.methods.iter().any(|method| {
                matches!(
                    method.as_str(),
                    "password-cleartext" | "password-encrypted" | "plain" | "secure"
                )
            });
        Some(FileServer {
            host: self.host,
            way: Way { port, encryption },
            user: self.user,
            password,
        })
    }
}

/// The text of the element being read. One that is too long counts as none: cut, it could pass for
/// another name.
#[derive(Default)]
struct Words {
    text: String,
    too_long: bool,
}

impl Words {
    fn add(&mut self, text: &str) {
        if self.too_long || self.text.len() + text.len() > MAX_TEXT {
            *self = Self {
                text: String::new(),
                too_long: true,
            };
        } else {
            self.text.push_str(text);
        }
    }
}

/// What a file has servers of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Imap,
    Smtp,
    Other,
}

/// A file while it is read.
#[derive(Default)]
struct Reading {
    file: File,
    /// The names of the open elements.
    open: Vec<String>,
    words: Words,
    server: Option<(Kind, Draft)>,
    providers: usize,
    /// The root was closed.
    is_over: bool,
}

/// Reads a file.
pub(crate) fn read(bytes: &[u8]) -> Result<File, BadFile> {
    if bytes.len() > MAX_FILE {
        return Err(BadFile);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| BadFile)?;
    let mut reader = Reader::from_str(text);
    let mut reading = Reading::default();
    for _ in 0..MAX_EVENTS {
        match reader.read_event().map_err(|_| BadFile)? {
            Event::Start(tag) => {
                if reading.is_over || reading.open.len() >= MAX_DEPTH {
                    return Err(BadFile);
                }
                reading.open.push(tag.name().as_ref().to_owned());
                reading.words = Words::default();
                reading.start(&tag)?;
            }
            // The reader has checked that it closes what was opened last.
            Event::End(_) => reading.end(),
            Event::Empty(tag) => {
                reading.open.push(tag.name().as_ref().to_owned());
                if reading.path() == [ROOT, PROVIDER, "enable"] {
                    reading.start(&tag)?;
                }
                reading.open.pop();
            }
            Event::Text(text) => reading.words.add(&text),
            Event::CData(text) => reading.words.add(&text),
            // XML's own five and numbers; any other would need a DTD.
            Event::GeneralRef(entity) => {
                let c = match entity.resolve_char_ref().map_err(|_| BadFile)? {
                    Some(c) => c,
                    None => match &*entity {
                        "amp" => '&',
                        "lt" => '<',
                        "gt" => '>',
                        "quot" => '"',
                        "apos" => '\'',
                        _ => return Err(BadFile),
                    },
                };
                reading.words.add(c.encode_utf8(&mut [0; 4]));
            }
            Event::DocType(_) => return Err(BadFile),
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) => {}
            Event::Eof => return reading.finish(),
        }
    }
    Err(BadFile)
}

const ROOT: &str = "clientConfig";
const PROVIDER: &str = "emailProvider";

impl Reading {
    fn path(&self) -> Vec<&str> {
        self.open.iter().map(String::as_str).collect()
    }

    fn start(&mut self, tag: &BytesStart<'_>) -> Result<(), BadFile> {
        let kind = |wanted, kind| {
            let found = attribute(tag, "type")?;
            Ok(if found == wanted { kind } else { Kind::Other })
        };
        match self.path()[..] {
            [ROOT] => {}
            [_] => return Err(BadFile),
            [_, PROVIDER] => {
                self.providers += 1;
                if self.providers == 1 {
                    self.file.id = attribute(tag, "id")?;
                }
            }
            [_, PROVIDER, "incomingServer"] => {
                self.server = Some((kind("imap", Kind::Imap)?, Draft::default()));
            }
            [_, PROVIDER, "outgoingServer"] => {
                self.server = Some((kind("smtp", Kind::Smtp)?, Draft::default()));
            }
            [_, PROVIDER, "enable"] if self.providers == 1 => {
                self.file.turn_on = attribute(tag, "visiturl")?;
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self) {
        let words = std::mem::take(&mut self.words);
        let value = words.text.trim();
        let path: Vec<&str> = self.open.iter().map(String::as_str).collect();
        // Only the first provider of a file counts.
        if self.providers == 1
            && let [_, PROVIDER, inside @ ..] = &path[..]
        {
            match (inside, &mut self.server) {
                (["incomingServer" | "outgoingServer"], server) => {
                    if let Some((kind, draft)) = server.take() {
                        self.file.add(kind, draft);
                    }
                }
                (["incomingServer" | "outgoingServer", field], Some((_, draft))) => {
                    draft.set(field, value);
                }
                (["domain"], _) if self.file.domains.len() < MAX_DOMAINS => {
                    self.file.domains.push(value.to_owned());
                }
                (["displayName"], _) => value.clone_into(&mut self.file.name),
                (["displayShortName"], _) => value.clone_into(&mut self.file.short_name),
                _ => {}
            }
        }
        self.open.pop();
        self.is_over = self.open.is_empty();
    }

    fn finish(mut self) -> Result<File, BadFile> {
        if !self.is_over || self.providers == 0 {
            return Err(BadFile);
        }
        // Encryption from the start is preferred (RFC 8314); within a kind the file's order counts.
        for list in [&mut self.file.incoming, &mut self.file.outgoing] {
            list.sort_by_key(|server| server.way.encryption != Encryption::Tls);
        }
        Ok(self.file)
    }
}

impl File {
    fn add(&mut self, kind: Kind, draft: Draft) {
        let list = match kind {
            Kind::Imap => &mut self.incoming,
            Kind::Smtp => &mut self.outgoing,
            Kind::Other => return,
        };
        if list.len() < MAX_SERVERS {
            list.extend(draft.finish());
        }
    }
}

fn attribute(tag: &BytesStart<'_>, name: &str) -> Result<String, BadFile> {
    let found = tag.try_get_attribute(name).map_err(|_| BadFile)?;
    let Some(found) = found else {
        return Ok(String::new());
    };
    let value = found
        .normalized_value(XmlVersion::Implicit1_0)
        .map_err(|_| BadFile)?;
    Ok(if value.len() > MAX_TEXT {
        String::new()
    } else {
        value.into_owned()
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const SERVERS: &str = r#"
        <incomingServer type="pop3"><hostname>pop.example.org</hostname><port>995</port>
          <socketType>SSL</socketType></incomingServer>
        <incomingServer type="imap"><hostname>imap.example.org</hostname><port>143</port>
          <socketType>STARTTLS</socketType><username>%EMAILADDRESS%</username>
          <authentication>OAuth2</authentication><authentication>password-cleartext</authentication>
        </incomingServer>
        <incomingServer type="imap"><hostname> imap.example.org
          </hostname><port>993</port><socketType>SSL</socketType>
          <username>%EMAILLOCALPART%</username><username>second</username></incomingServer>
        <incomingServer type="imap"><hostname>imap.example.org</hostname><port>143</port>
          <socketType>plain</socketType></incomingServer>
        <outgoingServer type="smtp"><hostname>smtp.example.org</hostname><port>465</port>
          <socketType>SSL</socketType><authentication>OAuth2</authentication></outgoingServer>"#;

    fn file(inside: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<clientConfig version=\"1.1\">\
             <emailProvider id=\"example.org\">{inside}</emailProvider></clientConfig>"
        )
    }

    #[test]
    fn servers_with_encryption_are_kept_the_best_first() {
        let file = read(
            file(&format!(
                "<domain>example.org</domain><displayName>A &amp; B&#33;</displayName>\
                 <displayShortName><![CDATA[A<]]></displayShortName>{SERVERS}\
                 <enable visiturl=\"https://example.org/?a=1&amp;b=2\"><instruction>x</instruction></enable>"
            ))
            .as_bytes(),
        )
        .unwrap();
        assert_eq!(file.id, "example.org");
        assert_eq!(file.domains, ["example.org"]);
        assert_eq!(
            (file.name.as_str(), file.short_name.as_str()),
            ("A & B!", "A<")
        );
        assert_eq!(file.turn_on, "https://example.org/?a=1&b=2");
        let [best, second] = &file.incoming[..] else {
            panic!("two servers with encryption");
        };
        assert_eq!(
            best,
            &FileServer {
                host: "imap.example.org".to_owned(),
                way: Way::tls(993),
                user: "%EMAILLOCALPART%".to_owned(),
                password: true,
            }
        );
        assert_eq!(second.way, Way::start_tls(143));
        assert!(second.password);
        assert_eq!(file.outgoing.len(), 1);
        assert!(!file.outgoing[0].password, "OAuth2 alone is no password");
        let with_empty_tag = file_with("<enable visiturl='https://a.example/'/>");
        assert_eq!(with_empty_tag.turn_on, "https://a.example/");
    }

    fn file_with(inside: &str) -> File {
        read(file(inside).as_bytes()).unwrap()
    }

    #[test]
    fn only_the_first_provider_counts() {
        let second = SERVERS.replace("example.org", "evil.example");
        let text = file(SERVERS).replace(
            "</clientConfig>",
            &format!(
                "<emailProvider id=\"b\">{second}<domain>b</domain></emailProvider></clientConfig>"
            ),
        );
        assert_eq!(read(text.as_bytes()).unwrap(), file_with(SERVERS));
    }

    #[test]
    fn servers_that_are_none_are_left_out() {
        for (from, to) in [
            (">993<", ">0<"),
            (">993<", ">70000<"),
            (">993<", "><"),
            (">SSL<", ">none<"),
            (" imap.example.org\n", ""),
        ] {
            let kept = file_with(&SERVERS.replace(from, to)).incoming.len();
            assert_eq!(kept, 1, "{from} {to}");
        }
        let long = "a".repeat(MAX_TEXT + 1);
        let long = file_with(&SERVERS.replace("imap.example.org", &long));
        assert!(
            long.incoming.is_empty(),
            "a name that is too long is none, not a shorter one"
        );
        let many = file_with(&SERVERS.repeat(50));
        assert_eq!(many.incoming.len(), MAX_SERVERS);
    }

    #[test]
    fn hostile_files_are_refused() {
        let doctype = file("").replace(
            "<clientConfig",
            "<!DOCTYPE x [<!ENTITY a \"aaaa\"><!ENTITY b \"&a;&a;\">]><clientConfig",
        );
        let external = file("").replace(
            "<clientConfig",
            "<!DOCTYPE x SYSTEM \"https://evil.example/x.dtd\"><clientConfig",
        );
        let deep = file(&format!("{}{}", "<a>".repeat(20), "</a>".repeat(20)));
        for text in [
            "",
            "hello",
            "<html><body>404</body></html>",
            "<clientConfig/>",
            "<clientConfig></clientConfig>",
            "<clientConfig><emailProvider>",
            "<clientConfig><emailProvider></clientConfig></emailProvider>",
            &doctype,
            &external,
            &deep,
            &file("<domain>&b;</domain>"),
            &file("<domain>&#0;</domain>"),
            &file("<domain>&#xD800;</domain>"),
            &file(&"<a></a>".repeat(MAX_EVENTS)),
            &file(&" ".repeat(MAX_FILE)),
            &format!("{}<b></b>", file("")),
        ] {
            let start: String = text.chars().take(80).collect();
            assert_eq!(read(text.as_bytes()), Err(BadFile), "{start}");
        }
        assert_eq!(read(b"<clientConfig>\xff</clientConfig>"), Err(BadFile));
    }

    proptest! {
        #[test]
        fn any_bytes_are_survived(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
            let _ = read(&bytes);
        }

        /// Pieces of real files in any order: whatever comes out is within its limits and encrypted.
        #[test]
        fn any_pieces_keep_the_rules(pieces in proptest::collection::vec(0..14_usize, 0..60)) {
            let parts = [
                "<clientConfig>", "</clientConfig>", "<emailProvider id='a'>", "</emailProvider>",
                "<incomingServer type='imap'>", "</incomingServer>", "<outgoingServer type='smtp'>",
                "</outgoingServer>", "<hostname>h.example</hostname>", "<port>993</port>",
                "<socketType>SSL</socketType>", "<socketType>plain</socketType>", "&amp;", "text",
            ];
            let text: String = pieces.into_iter().map(|at| parts[at]).collect();
            for text in [file(&text), text] {
                if let Ok(file) = read(text.as_bytes()) {
                    for server in file.incoming.iter().chain(&file.outgoing) {
                        prop_assert!(server.way.port != 0 && server.host.starts_with("h.example"));
                    }
                }
            }
        }
    }
}
