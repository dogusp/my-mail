//! The links of a message as the interface needs them: where each one really goes, and whether its
//! text claims otherwise.

use std::collections::HashSet;
use std::fmt;

use my_mail_model::is_default_ignorable;
use percent_encoding::percent_decode_str;
use url::{Host, Url};

use crate::text::one_line;

/// The most characters of a link's text that are kept.
const MAX_TEXT_CHARS: usize = 500;

/// The longest part of a word that is read as a host, with a name in front (`user@`).
const MAX_HOST_BYTES: usize = 1024;

/// Endings that make a word a file's name rather than a host's (`report.pdf`), though some are
/// top-level domains too. A word with a scheme or `www.` in front is an address whatever it ends in.
const FILE_ENDINGS: &[&str] = &[
    "7z", "bmp", "c", "cfg", "conf", "cpp", "cs", "css", "csv", "doc", "docx", "eml", "exe", "gif",
    "gz", "h", "htm", "html", "ics", "ini", "java", "jpeg", "jpg", "js", "json", "log", "md",
    "mov", "mp3", "mp4", "msg", "odt", "pdf", "php", "png", "ppt", "pptx", "ps", "py", "rar", "rs",
    "rtf", "sh", "sql", "svg", "tar", "tif", "tiff", "toml", "ts", "txt", "vcf", "webp", "xls",
    "xlsx", "xml", "yaml", "yml", "zip",
];

/// A link in the sanitised message.
#[derive(Clone, PartialEq, Eq)]
pub struct Link {
    /// Where the link goes: an `https:`, `http:` or `mailto:` URL, exactly as in the HTML. It is
    /// ASCII (an internationalised host is in its `xn--` form), so it can be shown as it is: no
    /// look-alike letter and no character that reorders text can hide in it.
    pub target: String,
    /// The link's text (and the descriptions of its pictures) as it is seen, on one line: without
    /// invisible characters and without what the message hides.
    pub text: String,
    /// The host or mail address the link's text shows, when the link goes somewhere else.
    ///
    /// Hosts of one owner by the public suffix list (`shop.example.com` and `www.example.com`)
    /// count as the same place; any other difference is reported, so a newsletter that counts clicks through another company's address is too:
    /// that is what the link does.
    pub claims: Option<String>,
}

/// A link while its text is collected.
#[derive(Debug)]
pub(crate) struct LinkText {
    pub(crate) target: Url,
    /// What is seen. A line feed stands where a block ends or a line breaks.
    seen: String,
    /// The same with what is hidden, if anything is.
    whole: Option<String>,
}

impl LinkText {
    pub(crate) const fn new(target: Url) -> Self {
        Self {
            target,
            seen: String::new(),
            whole: None,
        }
    }

    /// Adds text; `hidden` when the message does not show it.
    pub(crate) fn push(&mut self, text: &str, hidden: bool) {
        if hidden {
            self.whole
                .get_or_insert_with(|| self.seen.clone())
                .push_str(text);
        } else {
            self.seen.push_str(text);
            if let Some(whole) = &mut self.whole {
                whole.push_str(text);
            }
        }
    }
}

impl From<LinkText> for Link {
    fn from(link: LinkText) -> Self {
        let LinkText {
            target,
            seen,
            whole,
        } = link;
        let place = Place::of(&target);
        // Whether something is hidden can depend on the width of the window, so both count.
        let claims = place
            .other_in(&seen)
            .or_else(|| place.other_in(whole.as_deref()?));
        Self {
            claims,
            text: one_line(&seen, MAX_TEXT_CHARS),
            target: target.into(),
        }
    }
}

impl Link {
    /// Whether the link's host has letters outside ASCII (`xn--` in the target): it can be a
    /// perfectly good name, or one made to look like another.
    #[must_use]
    pub fn has_international_host(&self) -> bool {
        Url::parse(&self.target).is_ok_and(|url| {
            url.host_str()
                .is_some_and(|host| host.split('.').any(|label| label.starts_with("xn--")))
        })
    }
}

impl fmt::Debug for Link {
    /// Redacted: links are the message's content and often carry the reader's address.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link")
            .field("claims_another_place", &self.claims.is_some())
            .finish_non_exhaustive()
    }
}

/// Where a link goes.
enum Place<'a> {
    Host(Host<&'a str>),
    /// The recipients of a `mailto:` link, in lower case.
    Mail(HashSet<String>),
    Nowhere,
}

impl<'a> Place<'a> {
    fn of(target: &'a Url) -> Self {
        if target.scheme() == "mailto" {
            let to = target
                .query_pairs()
                .filter(|(name, _)| name == "to")
                .map(|(_, value)| value.into_owned());
            let path = percent_decode_str(target.path()).decode_utf8_lossy();
            let lists: Vec<String> = to.chain([path.into_owned()]).collect();
            let recipients = lists.iter().flat_map(|list| list.split(','));
            return Self::Mail(
                recipients
                    .map(|address| address.trim().to_lowercase())
                    .collect(),
            );
        }
        target.host().map_or(Self::Nowhere, Self::Host)
    }

    /// The first address in `text` that is another place.
    fn other_in(&self, text: &str) -> Option<String> {
        let text: String = text
            .chars()
            .filter(|c| !is_default_ignorable(*c))
            .map(plain)
            .collect();
        text.split(|c: char| {
            !(c.is_alphanumeric()
                || is_mark(c)
                || (c.is_ascii_graphic() && !"<>\"|^`{}".contains(c)))
        })
        .flat_map(addresses)
        .find_map(|address| self.other_than(address))
    }

    /// What the address shows, if it is another place.
    fn other_than(&self, address: Address<'_>) -> Option<String> {
        if let Address::Mail(address) = address {
            // In the text of a web link it is no claim about where the link goes.
            let Self::Mail(recipients) = self else {
                return None;
            };
            let address = address.to_lowercase();
            return (!recipients.contains(&address)).then_some(address);
        }
        let shown = address.host()?;
        let same = match (self, shown.host()?) {
            (Self::Host(Host::Domain(real)), Host::Domain(shown)) => same_owner(real, shown),
            (Self::Host(real), shown) => *real == shown,
            _ => false,
        };
        (!same).then(|| shown.host_str().unwrap_or("").to_owned())
    }
}

/// A character as a browser's address bar takes it: the wide forms are the plain ones.
fn plain(c: char) -> char {
    match c {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(u32::from(c) - 0xfee0).unwrap_or(c),
        // Full stops of other scripts, which a host may be written with.
        '\u{3002}' | '\u{ff61}' | '\u{2024}' => '.',
        '\\' => '/',
        c => c,
    }
}

/// Whether a character belongs to the letter in front of it.
fn is_mark(c: char) -> bool {
    // Combining marks are neither letters nor symbols; those hosts use are in these blocks.
    matches!(c, '\u{300}'..='\u{36f}' | '\u{900}'..='\u{dff}' | '\u{3099}' | '\u{309a}')
}

/// Something in a text that shows a place.
#[derive(Clone, Copy)]
enum Address<'a> {
    /// What stands between a scheme and the path.
    Url(&'a str),
    /// A word that could be a host.
    Word(&'a str),
    Mail(&'a str),
}

/// The addresses in a word: at its start, after each scheme, and between signs that part words
/// (`Visit:https://…`). What follows a host after a `/`, `?` or `#` is its path; after something
/// that is no host (`Login/https://…`) it is looked at like the start.
fn addresses(word: &str) -> impl Iterator<Item = Address<'_>> {
    let mut rest = Some(word);
    let mut after_scheme = false;
    std::iter::from_fn(move || {
        let word = rest.take()?;
        let in_url = after_scheme;
        let mut front = word;
        after_scheme = false;
        if let Some(cut) = word.find(['/', '?', '#']) {
            front = &word[..cut];
            if let Some(before) = without_scheme(front)
                && word[cut..].starts_with("//")
            {
                front = before;
                after_scheme = true;
                rest = Some(&word[cut + 2..]);
            } else if parts(front, in_url).all(|part| part.host().is_none()) {
                rest = Some(&word[cut + 1..]);
            }
        }
        Some(parts(front, in_url))
    })
    .flatten()
}

/// The addresses in a piece of a word without a path.
fn parts(piece: &str, in_url: bool) -> impl Iterator<Item = Address<'_>> {
    // The rest of these can be a part of a mail address.
    let signs = if in_url {
        ""
    } else if piece.contains('@') {
        ":,;()[]"
    } else {
        ":,;()[]!$&'*+=~"
    };
    piece.split(|c| signs.contains(c)).map(move |part| {
        if in_url {
            return Address::Url(part);
        }
        match part.split_once('@') {
            Some((local, domain)) if !local.is_empty() && domain.contains('.') => {
                Address::Mail(part.trim_matches('.'))
            }
            Some((_, domain)) => Address::Word(domain),
            None => Address::Word(part),
        }
    })
}

/// What stands in front of `http:` or `https:` at the end of a piece.
fn without_scheme(piece: &str) -> Option<&str> {
    ["https:", "http:"].into_iter().find_map(|scheme| {
        let (before, end) = piece.split_at_checked(piece.len().checked_sub(scheme.len())?)?;
        end.eq_ignore_ascii_case(scheme).then_some(before)
    })
}

impl Address<'_> {
    /// The host it shows, in the form a URL has it.
    fn host(self) -> Option<Url> {
        let (host, is_word) = match self {
            Self::Url(host) => (host, false),
            Self::Word(host) => (host, true),
            Self::Mail(_) => return None,
        };
        let host = host.trim_matches(|c: char| ".,;:!'()*…".contains(c));
        if host.len() > MAX_HOST_BYTES {
            return None;
        }
        if is_word {
            let (_, ending) = host.rsplit_once('.')?;
            let www = host
                .get(..4)
                .is_some_and(|start| start.eq_ignore_ascii_case("www."));
            if ending.chars().count() < 2
                || (!www && FILE_ENDINGS.contains(&&*ending.to_ascii_lowercase()))
            {
                return None;
            }
            let url = Url::parse(&format!("https://{host}")).ok()?;
            let known = matches!(url.host()?, Host::Domain(name)
                if psl::suffix(name.as_bytes()).is_some_and(|suffix| suffix.is_known()));
            return (www || known).then_some(url);
        }
        Url::parse(&format!("https://{host}")).ok()
    }
}

/// Whether two hosts belong to the same owner: they are the same below their public suffix.
fn same_owner(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim_end_matches('.'), b.trim_end_matches('.'));
    a == b || psl::domain_str(a).is_some_and(|domain| psl::domain_str(b) == Some(domain))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims(text: &str, target: &str) -> Option<String> {
        let mut link = LinkText::new(Url::parse(target).unwrap());
        link.push(text, false);
        Link::from(link).claims
    }

    #[test]
    fn a_text_that_shows_another_address_is_reported() {
        for (text, target, claim) in [
            (
                "https://bank.example.com/login",
                "https://evil.example.net/",
                "bank.example.com",
            ),
            (
                "HTTPS://Bank.Example.com",
                "https://evil.example.net/",
                "bank.example.com",
            ),
            (
                "bank.example.com",
                "https://evil.example.net/",
                "bank.example.com",
            ),
            (
                "www.example.com",
                "https://example.com.evil.example.net/",
                "www.example.com",
            ),
            (
                "Go to (https://example.com).",
                "https://example.net/",
                "example.com",
            ),
            (
                "Go to www.example.com now",
                "https://example.net/",
                "www.example.com",
            ),
            ("exam\u{200b}ple.com", "https://example.net/", "example.com"),
            ("example.com", "mailto:a@example.com", "example.com"),
            ("a@example.com", "mailto:b@example.net", "a@example.com"),
            // The text shows a look-alike of the target, or the target of the text.
            ("example.com", "https://xn--exmple-4nf.com/", "example.com"),
            // A part of a public address is not the whole of it.
            ("example.com", "https://badexample.com/", "example.com"),
        ] {
            assert_eq!(claims(text, target).as_deref(), Some(claim), "{text}");
        }
    }

    #[test]
    fn an_address_is_found_however_it_is_written() {
        for (text, target, claim) in [
            // Any word counts, and wherever in it the address starts.
            (
                "see example.com today",
                "https://example.net/",
                "example.com",
            ),
            ("example.com\nLog in", "https://example.net/", "example.com"),
            (
                "Visit:https://example.com",
                "https://example.net/",
                "example.com",
            ),
            (
                "(www.example.com)",
                "https://example.net/",
                "www.example.com",
            ),
            (
                "example.net:https://example.com",
                "https://example.net/",
                "example.com",
            ),
            (
                "example.net|example.com",
                "https://example.net/",
                "example.com",
            ),
            (
                "https://example.nethttps://example.com",
                "https://example.net/",
                "example.com",
            ),
            (
                "example.com?u=a@example.net",
                "https://example.net/",
                "example.com",
            ),
            (
                "https://example.com/?u=a@example.net",
                "https://example.net/",
                "example.com",
            ),
            ("@example.com", "https://example.net/", "example.com"),
            (
                "Login/https://example.com",
                "https://example.net/",
                "example.com",
            ),
            (
                "Login?https:///example.com/",
                "https://example.net/",
                "example.com",
            ),
            (
                "either/www.example.com",
                "https://example.net/",
                "www.example.com",
            ),
            (
                "go=https://example.com",
                "https://example.net/",
                "example.com",
            ),
            // Other ways to write a dot, a slash and letters.
            ("example\u{3002}com", "https://example.net/", "example.com"),
            (
                "example\u{ff0e}com\u{ff0f}login",
                "https://example.net/",
                "example.com",
            ),
            ("\u{ff45}xample.com", "https://example.net/", "example.com"),
            (
                "https:\\\\example.com",
                "https://example.net/",
                "example.com",
            ),
            // Hosts below a public suffix have different owners.
            ("https://github.io", "https://evil.github.io/", "github.io"),
            ("a.github.io", "https://b.github.io/", "a.github.io"),
            ("example.co.uk", "https://evil.co.uk/", "example.co.uk"),
            ("https://192.0.2.1/", "https://198.51.2.1/", "192.0.2.1"),
            ("https://192.0.2.1/", "https://example.net/", "192.0.2.1"),
            // A sentence without its space can look like a host; better told than not.
            ("Yes.No way", "https://example.net/", "yes.no"),
        ] {
            assert_eq!(claims(text, target).as_deref(), Some(claim), "{text}");
        }
    }

    #[test]
    fn a_text_that_agrees_or_shows_no_address_is_not_reported() {
        for (text, target) in [
            ("https://example.com/a", "https://example.com/b"),
            ("example.com", "https://www.example.com/"),
            ("www.example.com", "https://click.example.com/x"),
            ("shop.example.com", "https://example.com/"),
            ("ex\u{430}mple.com", "https://xn--exmple-4nf.com/"),
            ("a@example.com", "mailto:A@Example.com?subject=x"),
            ("b@example.com", "mailto:a@example.com,b@example.com"),
            ("Contact a@example.com", "https://example.net/form"),
            ("Read more", "https://example.net/"),
            ("report.pdf", "https://example.net/"),
            ("v1.2", "https://example.net/"),
            ("pay.example.com", "https://shop.example.com/"),
            ("https://example.com.", "https://example.com/"),
            ("https://192.0.2.1/a", "https://192.0.2.1/"),
            // What stands in the path of an address is not one.
            (
                "https://example.net/https://example.com",
                "https://example.net/",
            ),
            (
                "example.net/www.example.com?u=example.com",
                "https://example.net/",
            ),
            ("a@example.com", "mailto:?to=a@example.com&cc=b@example.com"),
            ("a+b@example.com", "mailto:a%2Bb@example.com"),
            ("Node.js and report.v2", "https://example.net/"),
            ("https://", "https://example.net/"),
            ("", "https://example.net/"),
        ] {
            assert_eq!(claims(text, target), None, "{text}");
        }
    }

    #[test]
    fn hidden_text_is_left_out_and_still_checked() {
        let link = |parts: &[(&str, bool)]| {
            let mut link = LinkText::new(Url::parse("https://example.net/").unwrap());
            for (text, hidden) in parts {
                link.push(text, *hidden);
            }
            let link = Link::from(link);
            (link.text, link.claims)
        };
        let claim = Some("example.com".to_owned());
        assert_eq!(
            link(&[("example", false), (" x ", true), (".com", false)]),
            ("example.com".to_owned(), claim.clone())
        );
        assert_eq!(link(&[("example.com", true)]), (String::new(), claim));
        assert_eq!(link(&[("a", false), ("b", true)]), ("a".to_owned(), None));
    }

    #[test]
    fn a_long_word_is_read_once() {
        for word in [
            "https://",
            "https://a",
            "a.b,",
            "a@",
            "://",
            "https://a/",
            "a/",
            "=https://",
            "a.b",
        ] {
            assert_eq!(
                claims(&word.repeat(200_000), "https://example.net/")
                    .as_deref()
                    .map(str::len),
                claims(&word.repeat(3), "https://example.net/")
                    .as_deref()
                    .map(str::len),
                "{word}"
            );
        }
    }

    #[test]
    fn international_hosts_are_told() {
        let link = |target: &str| Link::from(LinkText::new(Url::parse(target).unwrap()));
        assert!(link("https://xn--exmple-4nf.com/").has_international_host());
        assert!(!link("https://example.com/xn--a").has_international_host());
        assert!(!link("mailto:a@example.com").has_international_host());
    }

    #[test]
    fn debug_output_shows_no_address() {
        let mut link = LinkText::new(Url::parse("https://example.com/secret").unwrap());
        link.push("secret", false);
        let link = Link::from(link);
        assert!(!format!("{link:?}").contains("secret"));
    }

    #[test]
    fn the_file_endings_are_sorted() {
        assert!(FILE_ENDINGS.windows(2).all(|pair| pair[0] < pair[1]));
    }
}
