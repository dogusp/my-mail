//! `Authentication-Results` (RFC 8601): what a server found out about where a message is from.
//!
//! **Anybody can write such a field into a message.** It is worth something only when the server that is named in it is
//! the reader's own, and known to take out those that others wrote in its name. This only reads what is written; whom to
//! believe is for whoever asks (`crates/provider`, `sender_check`).
//!
//! It is read strictly: a field that can't be understood to its end says nothing. Servers put words of the sender into it
//! (addresses, reasons), and what is guessed at could be theirs.

use std::fmt;
use std::iter::Peekable;
use std::str::Chars;

use super::unfold;

/// The most results of one field, and the most properties of one result. A mailing list's have some twenty.
const MAX_RESULTS: usize = 100;
/// How deep comments may be in each other.
const MAX_DEPTH: usize = 10;

/// What one server says. `Debug` shows no address.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthenticationResults {
    server: String,
    results: Vec<AuthenticationResult>,
}

/// What one method came to.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthenticationResult {
    method: String,
    result: String,
    properties: Vec<(String, String)>,
}

impl fmt::Debug for AuthenticationResults {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AuthenticationResults")
            .field("results", &self.results)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for AuthenticationResult {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}={}", self.method, self.result)
    }
}

impl AuthenticationResults {
    /// Reads the text of one field. `None` when it isn't written as the standard says.
    pub(crate) fn read(field: &str) -> Option<Self> {
        let field = unfold(field);
        let mut reader = Reader {
            rest: field.chars().peekable(),
        };
        reader.skip()?;
        let server = reader.value(|c| c != ';')?.to_ascii_lowercase();
        // Some servers leave their name out and begin with the first result.
        if server.contains('=') {
            return None;
        }
        reader.skip()?;
        // The version of the field, of which there is one.
        if reader.rest.peek().is_some_and(|c| *c != ';') && reader.value(|c| c != ';')? != "1" {
            return None;
        }
        let mut results = Vec::new();
        loop {
            reader.skip()?;
            match reader.rest.next() {
                None => break,
                Some(';') => {}
                Some(_) => return None,
            }
            reader.skip()?;
            // One semicolon more than there are results is usual.
            if reader.is_at_end_of_result() {
                continue;
            }
            if results.len() == MAX_RESULTS {
                return None;
            }
            reader.result(&mut results)?;
        }
        Some(Self { server, results })
    }

    /// The name of the server that says it, in small letters.
    #[must_use]
    pub fn server(&self) -> &str {
        &self.server
    }

    /// What the method `name` (in small letters: `dmarc`, `dkim`, `spf`) came to, each time it was tried.
    pub fn of<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a AuthenticationResult> + 'a {
        self.results
            .iter()
            .filter(move |result| result.method == name)
    }
}

impl AuthenticationResult {
    /// What it came to, in small letters: `pass`, `fail`, `none`.
    #[must_use]
    pub fn result(&self) -> &str {
        &self.result
    }

    /// What it was about: `header.from` is the domain of `From`. `None` also when it is there twice and differs.
    #[must_use]
    pub fn property(&self, name: &str) -> Option<&str> {
        let mut all = self
            .properties
            .iter()
            .filter(|(own, _)| own == name)
            .map(|(_, value)| value.as_str());
        let first = all.next()?;
        all.all(|other| other == first).then_some(first)
    }
}

struct Reader<'a> {
    rest: Peekable<Chars<'a>>,
}

impl Reader<'_> {
    /// Goes past white space and comments. `None` for a comment without an end.
    fn skip(&mut self) -> Option<()> {
        loop {
            match self.rest.peek() {
                Some(c) if c.is_whitespace() => {
                    self.rest.next();
                }
                Some('(') => self.comment()?,
                _ => return Some(()),
            }
        }
    }

    fn comment(&mut self) -> Option<()> {
        let mut depth = 0;
        loop {
            match self.rest.next()? {
                '\\' => {
                    self.rest.next()?;
                }
                '(' if depth == MAX_DEPTH => return None,
                '(' => depth += 1,
                ')' if depth == 1 => return Some(()),
                ')' => depth -= 1,
                _ => {}
            }
        }
    }

    fn is_at_end_of_result(&mut self) -> bool {
        self.rest.peek().is_none_or(|c| *c == ';')
    }

    /// A text in quotes, or everything up to white space, a comment, or what `is_in` says no to. `None` when nothing is there.
    fn value(&mut self, is_in: impl Fn(char) -> bool) -> Option<String> {
        let mut value = String::new();
        if self.rest.next_if_eq(&'"').is_some() {
            loop {
                match self.rest.next()? {
                    '"' => break,
                    '\\' => value.push(self.rest.next()?),
                    c => value.push(c),
                }
            }
            // Nothing can stand right behind it.
            let is_whole = self
                .rest
                .peek()
                .is_none_or(|c| c.is_whitespace() || matches!(c, ';' | '('));
            return is_whole.then_some(value);
        }
        while let Some(c) = self
            .rest
            .next_if(|c| !c.is_whitespace() && !matches!(c, '(' | ')' | '"') && is_in(*c))
        {
            value.push(c);
        }
        (!value.is_empty()).then_some(value)
    }

    /// `name = value`, the name in small letters.
    fn pair(&mut self) -> Option<(String, String)> {
        let name = self.value(|c| !matches!(c, '=' | ';'))?;
        self.skip()?;
        self.rest.next_if_eq(&'=')?;
        self.skip()?;
        let value = self.value(|c| c != ';')?;
        Some((name.to_ascii_lowercase(), value))
    }

    /// Adds one result, read up to its end; nothing for the word that there is none.
    fn result(&mut self, results: &mut Vec<AuthenticationResult>) -> Option<()> {
        let method = self.value(|c| !matches!(c, '=' | ';'))?;
        self.skip()?;
        if self.rest.next_if_eq(&'=').is_none() {
            let is_none = method.eq_ignore_ascii_case("none") && self.is_at_end_of_result();
            return is_none.then_some(());
        }
        self.skip()?;
        let result = self.value(|c| c != ';')?;
        let mut properties = Vec::new();
        loop {
            self.skip()?;
            if self.is_at_end_of_result() {
                break;
            }
            if properties.len() == MAX_RESULTS {
                return None;
            }
            properties.push(self.pair()?);
        }
        // `dkim/1`: the method's own version.
        let method = method.split('/').next().unwrap_or_default();
        results.push(AuthenticationResult {
            method: method.to_ascii_lowercase(),
            result: result.to_ascii_lowercase(),
            properties,
        });
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn read(field: &str) -> AuthenticationResults {
        AuthenticationResults::read(field).unwrap()
    }

    fn results(field: &str) -> Vec<String> {
        let all = read(field).results;
        all.iter().map(|result| format!("{result:?}")).collect()
    }

    #[test]
    fn what_servers_write_is_read() {
        // As a large provider folds it.
        let said = read(
            " mx.Example.com;\r\n       dkim=pass header.i=@example.org header.s=s1 header.b=\"Ab/c+d=\";\r\n\
             \x20      spf=pass (example.com: domain of a@example.org (relay; one) designates 192.0.2.1 as permitted) \
             smtp.mailfrom=a@example.org;\r\n       dmarc=pass (p=REJECT sp=REJECT dis=NONE) header.from=Example.org\r\n",
        );
        assert_eq!(said.server(), "mx.example.com");
        let dmarc: Vec<_> = said.of("dmarc").collect();
        assert_eq!(dmarc.len(), 1);
        assert_eq!(dmarc[0].result(), "pass");
        assert_eq!(dmarc[0].property("header.from"), Some("Example.org"));
        assert_eq!(dmarc[0].property("header.d"), None);
        let dkim = said.of("dkim").next().unwrap();
        assert_eq!(dkim.property("header.b"), Some("Ab/c+d="));
        // Words of others, without quotes, and one semicolon too many.
        let said = "a.example; dkim=pass header.b=Ab/c+d==; dmarc=pass action=none header.from=x.example;compauth=pass reason=100;";
        assert_eq!(results(said), ["dkim=pass", "dmarc=pass", "compauth=pass"]);
    }

    #[test]
    fn the_examples_of_the_standard_are_read() {
        for (field, expected) in [
            ("example.org 1; none", vec![]),
            (
                "example.com; spf=pass smtp.mailfrom=example.net",
                vec!["spf=pass"],
            ),
            (
                "example.com; auth=pass (cram-md5) smtp.auth=sender@example.net; spf=pass smtp.mailfrom=example.net",
                vec!["auth=pass", "spf=pass"],
            ),
            (
                "foo.example.net (foobar) 1 (baz); dkim (Because I like it) / 1 (One yay) = (wait for it) fail policy (A dot can go here) . (like that) expired (this surprised me) = (as I wasn't expecting it) 1362471462",
                // White space inside of a name is not read, so the field says nothing.
                vec!["not read"],
            ),
            (
                "example.com; dkim=pass reason=\"good signature\" header.i=@mail-router.example.net",
                vec!["dkim=pass"],
            ),
            ("example.com; DKIM/1=PASS header.d=x", vec!["dkim=pass"]),
        ] {
            let read = AuthenticationResults::read(field);
            if expected == ["not read"] {
                assert_eq!(read, None);
            } else {
                assert_eq!(results(field), expected, "{field}");
            }
        }
    }

    #[test]
    fn what_is_not_understood_to_its_end_says_nothing() {
        for field in [
            "",
            ";",
            "; dmarc=pass",
            "(only a comment)",
            "dmarc=pass header.from=example.com",
            "spf=pass; dmarc=pass",
            "a.example 2; dmarc=pass",
            "a.example 1 1; dmarc=pass",
            "a.example; dmarc",
            "a.example; dmarc=",
            "a.example; =pass",
            "a.example; dmarc=pass header.from",
            "a.example; dmarc=pass header.from=",
            "a.example; dmarc=pass (no end",
            "a.example; dmarc=pass reason=\"no end",
            "a.example; dmarc=pass reason=\"a\"b",
            "a.example; dmarc=pass )",
            "a.example; none dmarc=pass",
            "a.example; dmarc=pass (((((((((((deep)))))))))))",
        ] {
            assert_eq!(AuthenticationResults::read(field), None, "{field}");
        }
        let many = |count| format!("a.example{}", "; spf=pass".repeat(count));
        assert_eq!(results(&many(MAX_RESULTS)).len(), MAX_RESULTS);
        assert_eq!(AuthenticationResults::read(&many(MAX_RESULTS + 1)), None);
        let long = |count| format!("a.example; spf=pass{}", " a.b=c".repeat(count));
        assert!(AuthenticationResults::read(&long(MAX_RESULTS)).is_some());
        assert_eq!(AuthenticationResults::read(&long(MAX_RESULTS + 1)), None);
    }

    #[test]
    fn a_result_in_a_comment_or_in_quotes_is_none() {
        let said = "a.example; spf=fail (; dmarc=pass header.from=b.example) reason=\"; dmarc=pass header.from=\\\"b\\\"\" smtp.mailfrom=x";
        assert_eq!(results(said), ["spf=fail"]);
        let read = read(said);
        assert_eq!(
            read.of("spf").next().unwrap().property("reason"),
            Some("; dmarc=pass header.from=\"b\"")
        );
    }

    #[test]
    fn a_property_that_is_said_twice_and_differs_is_none() {
        let of = |field: &str| {
            let said = read(field);
            let dmarc = said.of("dmarc").next().unwrap();
            dmarc.property("header.from").map(str::to_owned)
        };
        let one = "a.example; dmarc=pass header.from=b.example";
        assert_eq!(of(one).as_deref(), Some("b.example"));
        assert_eq!(
            of(&format!("{one} header.from=b.example")).as_deref(),
            Some("b.example")
        );
        assert_eq!(of(&format!("{one} header.from=c.example")), None);
    }

    #[test]
    fn debug_shows_no_address() {
        let said = read("a.example; spf=pass smtp.mailfrom=ann@example.org");
        assert!(!format!("{said:?}").contains("example"));
    }

    proptest! {
        #[test]
        fn any_text_is_read_without_a_panic(field in "\\PC*") {
            let _ = AuthenticationResults::read(&field);
        }

        #[test]
        fn words_of_the_sender_in_quotes_stay_there(said in "[ -~]{0,60}") {
            let quoted = said.replace('\\', "\\\\").replace('"', "\\\"");
            let field = format!("a.example; spf=fail reason=\"{quoted}\" smtp.mailfrom=x; dkim=none");
            prop_assert_eq!(results(&field), ["spf=fail", "dkim=none"]);
        }
    }
}
