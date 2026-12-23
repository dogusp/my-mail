//! The links of a message as the interface needs them: where each one really goes, and whether its
//! text claims otherwise.

use std::collections::HashSet;
use std::fmt::{self, Write as _};

use my_mail_model::is_default_ignorable;
use percent_encoding::percent_decode_str;
use url::{Host, Url};

use crate::text::one_line;
use crate::urls::{LinkTarget, link_target};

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

/// The link of a message that somebody chose, found by the address the view reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChosenLink {
    /// Where it goes: the message's own [`Link::target`], or the reported address in the same form
    /// (ASCII, a host in its `xn--` form) when the message has no such link.
    pub target: String,
    /// Whether the message has a link to it.
    pub is_known: bool,
    /// See [`Link::claims`]. Links can share an address, and it is enough that one of them misleads.
    /// For an address the message does not have, it is what the links to the same host claim: the
    /// report may only be spelled in a way that is not foreseen, and a warning must not depend on it.
    pub claims: Option<String>,
}

impl ChosenLink {
    /// Finds the link at `url` among a message's `links`; `None` when `url` is no address a link may
    /// have. A browser engine can spell an address in another way than the message (letters for
    /// `xn--` and `%C3%A9`, a space for `%20`), so spellings of one address are the same.
    #[must_use]
    pub fn find(links: &[Link], url: &str) -> Option<Self> {
        let LinkTarget::Url(url) = link_target(url)? else {
            return None;
        };
        let wanted = spelling(url.as_str());
        let mut same: Vec<&Link> = links
            .iter()
            .filter(|link| spelling(&link.target) == wanted)
            .collect();
        // One that is spelled just so is the one that was meant.
        let known = same
            .iter()
            .find(|link| link.target == url.as_str())
            .or_else(|| same.first())
            .map(|link| link.target.clone());
        let is_known = known.is_some();
        if !is_known {
            same = links
                .iter()
                .filter(|link| {
                    url.host().is_some()
                        && Url::parse(&link.target).is_ok_and(|target| target.host() == url.host())
                })
                .collect();
        }
        Some(Self {
            target: known.unwrap_or_else(|| url.into()),
            is_known,
            claims: same.into_iter().find_map(|link| link.claims.clone()),
        })
    }
}

/// `url` in a form that is the same for every way to write its characters: what may stand for itself
/// anywhere does, and what programs do not agree about is percent-encoded.
fn spelling(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    let bytes = url.as_bytes();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let hex = |at: usize| char::from(*bytes.get(at)?).to_digit(16);
        let encoded = (byte == b'%')
            .then(|| Some(hex(at + 1)? * 16 + hex(at + 2)?))
            .flatten()
            .and_then(|value| u8::try_from(value).ok());
        at += if encoded.is_some() { 3 } else { 1 };
        let value = encoded.unwrap_or(byte);
        let is_plain = value.is_ascii_alphanumeric() || b"-._~".contains(&value);
        // Written as it is, it separates parts of the address; encoded, it does not.
        let separates = b":/?#@!$&()*+,;=%".contains(&value);
        if is_plain || (separates && encoded.is_none()) {
            out.push(char::from(value));
        } else {
            // Writing into a `String` cannot fail.
            let _ = write!(out, "%{value:02X}");
        }
    }
    out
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
        let words = text.split(|c: char| {
            !(c.is_alphanumeric()
                || is_mark(c)
                || (c.is_ascii_graphic() && !"<>\"|^`{}".contains(c)))
        });
        // The broken ones first: of `example .com.tr` the end alone is a host too.
        broken_hosts(&text)
            .find_map(|host| self.other_than(Address::Word(&host)))
            .or_else(|| {
                words
                    .flat_map(addresses)
                    .find_map(|address| self.other_than(address))
            })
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
        '\u{3002}' | '\u{ff61}' | '\u{2024}' | '\u{6d4}' | '\u{701}' | '\u{702}' | '\u{a60e}' => {
            '.'
        }
        '\\' => '/',
        c => c,
    }
}

/// Signs that look like a full stop.
const DOT_LOOK_ALIKES: &[char] = &[
    '\u{b7}', '\u{2022}', '\u{2027}', '\u{2219}', '\u{22c5}', '\u{30fb}',
];

/// The hosts in `text` that are read as one though they are not written so: with a space or the end of a
/// line beside the full stop (`example .com`), or another sign in its place (`example·com`).
///
/// Honest text has such places too, so only an ending counts that is not taken for a word: `.NET` is
/// none, nor is the beginning of a sentence, and after `·` with a space beside it only the best known count.
fn broken_hosts(text: &str) -> impl Iterator<Item = String> + '_ {
    let in_host = |c: char| c.is_alphanumeric() || is_mark(c) || c == '-' || c == '.';
    let dots = text
        .char_indices()
        .filter(|(_, c)| *c == '.' || DOT_LOOK_ALIKES.contains(c));
    dots.filter_map(move |(at, dot)| {
        let (before, after) = (&text[..at], &text[at + dot.len_utf8()..]);
        let space_before = before.ends_with(char::is_whitespace);
        let space_after = after.starts_with(char::is_whitespace);
        // A dot with nothing beside it is what a host has anyway. `Home • About` parts words.
        let parts_words = dot != '.' && (space_before || space_after);
        if dot == '.' && !space_before && !space_after {
            return None;
        }
        let before = before.trim_end();
        let name = &before[before.trim_end_matches(in_host).len()..];
        let after = after.trim_start();
        let ending = &after[..after.len() - after.trim_start_matches(in_host).len()];
        let ending = ending.trim_end_matches('.');
        // Of a mail address it says nothing about a web link.
        let is_mail = before[..before.len() - name.len()].ends_with('@');
        (!name.is_empty()
            && !is_mail
            && is_plain_ending(ending, space_after)
            && (!parts_words || matches!(ending, "com" | "net" | "org" | "edu" | "gov")))
        .then(|| format!("{name}.{ending}"))
    })
}

/// Whether `ending` is one of a host and hardly anything else. In front of it there may be a space, so
/// a sentence could begin with it.
fn is_plain_ending(ending: &str, after_space: bool) -> bool {
    let is_lower = !ending.contains(char::is_uppercase);
    match &*ending.to_ascii_lowercase() {
        "com" | "org" | "edu" | "gov" | "info" => is_lower || !after_space,
        "net" => is_lower,
        // `co.uk` and `com.tr`, and a country's own where no sentence can begin.
        other => {
            let suffix = psl::suffix(other.as_bytes()).filter(psl::Suffix::is_known);
            suffix.is_some_and(|suffix| suffix.as_bytes() == other.as_bytes())
                && (other.contains('.') || (!after_space && other.len() == 2))
        }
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
    fn a_host_is_read_across_what_breaks_it_up() {
        for text in [
            "example .com",
            "example. com",
            "example . com",
            "example\n.com",
            "example.\n com",
            "example\u{a0}.com",
            "example\u{b7}com",
            "example\u{2022}com",
            "EXAMPLE .COM",
            "example \u{2022} com",
            "example\u{b7} com",
            "example\u{6d4}com",
            "example\u{6d4} com",
            "Log in at example .com/login now",
            "example .\u{200b}com",
            "Go. See example .com",
        ] {
            let claim = claims(text, "https://evil.example.net/");
            assert_eq!(claim.as_deref(), Some("example.com"), "{text}");
            assert_eq!(claims(text, "https://www.example.com/"), None, "{text}");
        }
        for (text, claim) in [
            ("example .com.tr", "example.com.tr"),
            ("example. co.uk", "example.co.uk"),
            ("example .de", "example.de"),
            ("www.example .com", "www.example.com"),
            ("shop\u{b7}example .org", "example.org"),
            ("example .net", "example.net"),
        ] {
            let found = claims(text, "https://evil.invalid.com/");
            assert_eq!(found.as_deref(), Some(claim), "{text}");
        }
    }

    #[test]
    fn honest_text_with_full_stops_is_no_broken_host() {
        for text in [
            "Get started with Microsoft .NET today",
            "Read our story. In this issue",
            "Read our story.\nIt is new",
            "Bis bald. de",
            "See the terms. Com",
            "Home \u{b7} About \u{b7} Com",
            "Home \u{2022} info",
            "Home \u{b7} de",
            "\u{6cc}\u{6c1}\u{6d4} \u{646}\u{6cc}\u{627}",
            "col\u{b7}lecci\u{f3}",
            "News\u{b7}Blog",
            "all .js and .rs files",
            "the plan .pdf",
            "Write to a@example .com",
            "wait ... com",
            ". com",
            "10 . 5",
        ] {
            assert_eq!(claims(text, "https://evil.example.net/"), None, "{text}");
        }
    }

    #[test]
    fn many_broken_hosts_are_read_in_time() {
        for piece in ["a .", "a\u{b7}", ". ", " ", ".", "a-"] {
            let _ = claims(&piece.repeat(200_000), "https://example.net/");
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

    fn link(target: &str, claims: Option<&str>) -> Link {
        Link {
            target: target.to_owned(),
            text: String::new(),
            claims: claims.map(str::to_owned),
        }
    }

    #[test]
    fn a_link_is_found_however_its_address_is_spelled() {
        for (target, reported) in [
            (
                "https://xn--80ak6aa92e.com/login",
                "https://\u{430}\u{440}\u{440}\u{4cf}\u{435}.com/login",
            ),
            (
                "https://example.com/a%20b?c=d%20e",
                "https://example.com/a b?c=d e",
            ),
            (
                "https://example.com/caf%C3%A9",
                "https://example.com/caf\u{e9}",
            ),
            ("https://example.com/%7euser", "https://example.com/~user"),
            ("https://example.com/a%2fb", "https://example.com/a%2Fb"),
            (
                "https://example.com/it's|[x]",
                "https://example.com/it%27s%7C%5Bx%5D",
            ),
            ("https://example.com/100%", "https://example.com/100%"),
            ("https://example.com/", "HTTPS://user@EXAMPLE.com"),
            (
                "mailto:a@example.com?subject=a%20b",
                "mailto:a@example.com?subject=a b",
            ),
        ] {
            let links = [
                link("https://other.example/", None),
                link(target, Some("x.example")),
            ];
            let expected = ChosenLink {
                target: target.to_owned(),
                is_known: true,
                claims: Some("x.example".to_owned()),
            };
            for reported in [target, reported] {
                assert_eq!(ChosenLink::find(&links, reported).as_ref(), Some(&expected));
            }
        }
    }

    #[test]
    fn an_encoded_separator_is_another_address() {
        let links = [link("https://example.com/a%2Fb%3Fc", None)];
        for other in ["https://example.com/a/b%3Fc", "https://example.com/a%2Fb?c"] {
            assert!(
                !ChosenLink::find(&links, other).unwrap().is_known,
                "{other}"
            );
        }
    }

    #[test]
    fn one_misleading_link_is_enough() {
        let links = [
            link("https://example.com/%41", None),
            link("https://example.com/A", None),
            link("https://example.com/%41", Some("bank.example")),
        ];
        let found = ChosenLink::find(&links, "https://example.com/A").unwrap();
        assert_eq!(
            found.target, "https://example.com/A",
            "just as it was reported"
        );
        assert_eq!(found.claims.as_deref(), Some("bank.example"));
    }

    #[test]
    fn an_unknown_address_is_told_with_what_is_claimed_of_its_host() {
        let links = [
            link("mailto:a@example.com", Some("b@example.com")),
            link("https://evil.example/a", None),
            link("https://evil.example/b", Some("bank.example")),
        ];
        let find = |url| ChosenLink::find(&links, url).unwrap();
        let found = find("https://evil.example/c d");
        assert!(!found.is_known);
        assert_eq!(found.target, "https://evil.example/c%20d");
        assert_eq!(found.claims.as_deref(), Some("bank.example"));
        assert_eq!(
            find("https://ex\u{430}mple.com/").target,
            "https://xn--exmple-4nf.com/"
        );
        for unclaimed in ["https://elsewhere.example/", "mailto:c@example.com"] {
            assert_eq!(find(unclaimed).claims, None, "{unclaimed}");
        }
        for none in [
            "",
            "javascript:x()",
            "file:///etc/passwd",
            "#place",
            "https://",
        ] {
            assert_eq!(ChosenLink::find(&links, none), None, "{none}");
        }
    }
}
