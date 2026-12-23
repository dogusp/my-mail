//! URLs in a message: which link targets are kept and what a picture's address becomes under the
//! policy. URLs are parsed by the WHATWG standard (the `url` crate), as the viewer parses them, and
//! written back in that standard's form, so what was checked is exactly what the viewer reads. That
//! form is ASCII only: an internationalised host is in its `xn--` form and everything else is
//! percent-encoded, so no address can carry look-alike letters or characters that reorder text.

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use percent_encoding::percent_decode_str;
use url::{Host, Url};

use crate::names::is_reserved;
use crate::picture::{Format, Measure, measure};
use crate::policy::{Policy, RemoteContent};
use crate::text::clean_attribute;

/// The scheme of the URLs that stand for a message's inline parts. The viewer registers a handler
/// for it that answers from the message being shown, and nothing else.
pub const CID_SCHEME: &str = "my-mail-cid";

/// The longest URL that is kept, `data:` URLs aside.
const MAX_URL_BYTES: usize = 16 * 1024;

/// The longest Content-ID that is looked for (a header line holds at most 998 characters).
const MAX_CONTENT_ID_BYTES: usize = 998;

/// Host name endings that name something on the user's own network, never the public web.
const LOCAL_DOMAINS: &[&str] = &[
    "corp",
    "home",
    "home.arpa",
    "internal",
    "intranet",
    "lan",
    "local",
    "localdomain",
    "localhost",
    "onion",
    "private",
];

/// The header fields a `mailto:` link may fill in. Others (`attach`, `from`, `in-reply-to`…) would
/// let a page someone clicked on attach the user's files or forge the message being written.
const MAILTO_FIELDS: &[&str] = &["bcc", "body", "cc", "subject", "to"];

/// What a link points to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    /// An `http`, `https` or `mailto` URL.
    Url(Url),
    /// `#name`: a place in the message itself.
    Fragment(String),
}

/// What a link's `href` becomes: `None` drops the attribute (the text stays).
pub(crate) fn link_target(raw: &str) -> Option<LinkTarget> {
    let value = trim(raw);
    if value.starts_with('#') {
        let value = clean_attribute(value);
        let name = &value[1..];
        return (!name.is_empty() && value.len() <= MAX_URL_BYTES && !is_reserved(name))
            .then(|| LinkTarget::Fragment(value.clone()));
    }
    let mut url = parse(value)?;
    match url.scheme() {
        "http" | "https" => {
            // `https://bank.example@evil.example/` opens evil.example: what stands before the `@`
            // is only there to be misread.
            url.set_username("").ok()?;
            url.set_password(None).ok()?;
            Some(LinkTarget::Url(url))
        }
        "mailto" => mailto(&url).map(LinkTarget::Url),
        _ => None,
    }
}

/// Parses an absolute URL that is not too long. An address without its scheme (`//host/path`) is
/// read as HTTPS.
fn parse(value: &str) -> Option<Url> {
    if value.len() > MAX_URL_BYTES {
        return None;
    }
    let url = if value.starts_with("//") {
        Url::parse(&format!("https:{value}"))
    } else {
        Url::parse(value)
    };
    url.ok().filter(|url| url.as_str().len() <= MAX_URL_BYTES)
}

/// A `mailto:` URL with only the fields a link may fill in, and no line breaks that would add
/// header fields.
fn mailto(url: &Url) -> Option<Url> {
    let breaks_line =
        |text: &str| percent_decode_str(text).any(|byte| byte == b'\r' || byte == b'\n');
    // `mailto://host/…` is no address, and its path changes each time it is written and read.
    if breaks_line(url.path()) || url.has_authority() || url.path().starts_with('/') {
        return None;
    }
    let mut out = format!("mailto:{}", url.path());
    let mut separator = '?';
    for field in url.query().unwrap_or("").split('&') {
        let (name, value) = field.split_once('=').unwrap_or((field, ""));
        let name = name.to_ascii_lowercase();
        if MAILTO_FIELDS.contains(&&*name) && (name == "body" || !breaks_line(value)) {
            // Writing into a `String` cannot fail.
            let _ = write!(out, "{separator}{name}={value}");
            separator = '&';
        }
    }
    Url::parse(&out).ok()
}

/// What the address of a picture becomes under the policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImageSource {
    /// An inline part of the message.
    Inline {
        /// Its [`CID_SCHEME`] URL.
        url: String,
        /// Its Content-ID.
        content_id: String,
    },
    /// A picture inside the HTML.
    Data {
        /// Its checked `data:` URL.
        url: String,
        /// What it counts for among the message's pictures.
        pixels: u64,
        /// In pixels.
        width: u32,
        /// In pixels.
        height: u32,
    },
    /// A remote picture the policy allows.
    Remote(String),
    /// A remote picture that would show if the policy allowed it.
    Blocked,
    /// A remote address that never loads.
    RefusedRemote,
    /// Anything else: `javascript:`, `file:`, relative or broken URLs. Nothing would be fetched.
    Refused,
}

impl ImageSource {
    /// Whether the picture is on the web, whatever the policy says about it.
    pub(crate) const fn is_remote(&self) -> bool {
        matches!(self, Self::Remote(_) | Self::Blocked | Self::RefusedRemote)
    }
}

/// Classifies the address of a picture.
pub(crate) fn image_source(raw: &str, policy: &Policy) -> ImageSource {
    let value = trim(raw);
    if let Some(data) = strip_scheme(value, "data") {
        return data_image(data, policy.limits.max_data_image_bytes).map_or(
            ImageSource::Refused,
            |(url, measure)| ImageSource::Data {
                url,
                pixels: measure.pixels,
                width: measure.width,
                height: measure.height,
            },
        );
    }
    let Some(url) = parse(value) else {
        return ImageSource::Refused;
    };
    match url.scheme() {
        "http" | "https" => match (remote_picture(url), policy.remote_content) {
            (None, _) => ImageSource::RefusedRemote,
            (Some(_), RemoteContent::Block) => ImageSource::Blocked,
            (Some(url), RemoteContent::Allow) => ImageSource::Remote(url.into()),
        },
        "ftp" | "ws" | "wss" => ImageSource::RefusedRemote,
        "cid" | CID_SCHEME => {
            content_id(&url).map_or(ImageSource::Refused, |content_id| ImageSource::Inline {
                url: content_id_url(&content_id),
                content_id,
            })
        }
        _ => ImageSource::Refused,
    }
}

/// The HTTPS address a remote picture may be loaded from, or `None`.
///
/// Plain HTTP is asked for over HTTPS instead, as browsers do with pictures in secure pages:
/// otherwise everyone on the way would see which message is read and could change the picture. A
/// picture on the user's own machine or network is refused: a message must not make requests to
/// the user's router. A name could still resolve to such an address; refusing that is the part of
/// whoever fetches it ([`is_public_address`]).
fn remote_picture(mut url: Url) -> Option<Url> {
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    if url.scheme() == "http" {
        // An explicit port belongs to the plain protocol.
        if url.port().is_some() {
            return None;
        }
        url.set_scheme("https").ok()?;
    }
    is_public(&url.host()?).then_some(url)
}

/// The address `url` may be fetched from as a remote picture, with everything [`Policy`] says about
/// them; `None` when it may not be. For whoever fetches the pictures, and for each redirect on the
/// way.
#[must_use]
pub fn remote_picture_url(url: &str) -> Option<Url> {
    parse(trim(url))
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .and_then(remote_picture)
}

/// Whether `address` is on the public internet, and not on this computer or the user's own network.
/// A name with a public look can still resolve to such an address; whoever fetches a picture
/// checks each address it resolves to.
#[must_use]
pub fn is_public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public(&Host::Ipv4(address)),
        IpAddr::V6(address) => is_public(&Host::Ipv6(address)),
    }
}

/// Whether a host is on the public internet, as far as its name or number says.
fn is_public(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            name.contains('.')
                && !LOCAL_DOMAINS.iter().any(|local| {
                    name.strip_suffix(local)
                        .is_some_and(|rest| rest.ends_with('.'))
                })
        }
        Host::Ipv4(address) => is_public_v4(*address),
        // Global unicast addresses, without 6to4 (2002::/16) and Teredo (2001:0::/32), which wrap
        // any IPv4 address.
        Host::Ipv6(address) => {
            let [first, second, ..] = address.segments();
            first & 0xe000 == 0x2000 && first != 0x2002 && (first, second) != (0x2001, 0)
        }
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        // Protocol assignments, the old 6to4 relays and benchmarks.
        || [a, b, c] == [192, 0, 0]
        || [a, b, c] == [192, 88, 99]
        || (a == 198 && (18..20).contains(&b)))
}

/// The Content-ID a `cid:` URL (RFC 2392) or one of ours names.
fn content_id(url: &Url) -> Option<String> {
    let encoded = url.as_str().split_once(':')?.1;
    let id = percent_decode_str(encoded).decode_utf8_lossy();
    let id = id.trim_matches(|c: char| c == '<' || c == '>' || c.is_whitespace());
    (!id.is_empty() && id.len() <= MAX_CONTENT_ID_BYTES && !id.chars().any(char::is_control))
        .then(|| id.to_owned())
}

/// The Content-ID (without angle brackets) that a `my-mail-cid:` URL names, for the viewer's
/// handler of that scheme; `None` for every other URL.
#[must_use]
pub fn content_id_of(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    (url.scheme() == CID_SCHEME).then(|| content_id(&url))?
}

/// The [`CID_SCHEME`] URL of an inline part.
fn content_id_url(id: &str) -> String {
    let mut out = format!("{CID_SCHEME}:");
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~@+=$".contains(&byte) {
            out.push(char::from(byte));
        } else {
            // Writing into a `String` cannot fail.
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Checks the part of a `data:` URL behind the scheme and returns the whole URL, written anew.
/// Only raster pictures are accepted, in base64, and the bytes must be of that format: an SVG picture
/// is a document, and a wrong type could be read as something else. They are held to the size every
/// picture has ([`measure`]), and what was read of them is returned too.
fn data_image(data: &str, max_bytes: usize) -> Option<(String, Measure)> {
    let (head, body) = data.split_once(',')?;
    let mut parameters = head.split(';').map(str::trim);
    let format = named_format(parameters.clone().next()?)?;
    if !parameters.next_back()?.eq_ignore_ascii_case("base64") {
        return None;
    }
    // Base64 is 4/3 as long; the exact size is checked once it is decoded. White space (folded
    // lines) may come on top.
    let mut encoded = body.replace(|c: char| c.is_ascii_whitespace(), "");
    if body.contains('%') {
        encoded = percent_decode_str(&encoded)
            .decode_utf8()
            .ok()?
            .into_owned();
        encoded.retain(|c| !c.is_ascii_whitespace());
    }
    if encoded.len() / 4 * 3 > max_bytes.saturating_add(3) {
        return None;
    }
    let bytes = STANDARD
        .decode(&encoded)
        .or_else(|_| STANDARD_NO_PAD.decode(&encoded))
        .ok()?;
    if bytes.len() > max_bytes {
        return None;
    }
    let measure = measure(&bytes).ok().filter(|m| m.format == format)?;
    let mut url = format!("data:{};base64,", format.media_type());
    STANDARD.encode_string(&bytes, &mut url);
    Some((url, measure))
}

/// The raster format a message may carry inside its HTML by this name.
fn named_format(media_type: &str) -> Option<Format> {
    if media_type.eq_ignore_ascii_case("image/jpg") {
        return Some(Format::Jpeg);
    }
    [Format::Png, Format::Jpeg, Format::Gif, Format::Webp]
        .into_iter()
        .find(|format| media_type.eq_ignore_ascii_case(format.media_type()))
}

/// Whether an address in something that is removed would have been fetched from the network, for
/// counting it.
pub(crate) fn is_remote(raw: &str) -> bool {
    let value = trim(raw);
    strip_scheme(value, "data").is_none()
        && parse(value)
            .is_some_and(|url| matches!(url.scheme(), "http" | "https" | "ftp" | "ws" | "wss"))
}

/// The address of the first candidate of a `srcset` attribute.
pub(crate) fn first_candidate(srcset: &str) -> &str {
    let start = srcset.trim_start_matches(|c: char| is_space(c) || c == ',');
    let end = start.find(is_space).unwrap_or(start.len());
    start[..end].trim_end_matches(',')
}

fn strip_scheme<'a>(value: &'a str, scheme: &str) -> Option<&'a str> {
    let (name, rest) = value.split_once(':')?;
    name.eq_ignore_ascii_case(scheme).then_some(rest)
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0c' | '\r')
}

/// Removes ASCII white space at both ends, as HTML does for addresses.
fn trim(value: &str) -> &str {
    value.trim_matches(is_space)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(raw: &str) -> Option<String> {
        link_target(raw).map(|target| match target {
            LinkTarget::Url(url) => url.into(),
            LinkTarget::Fragment(name) => name,
        })
    }

    #[test]
    fn links_keep_web_and_mail_targets_only() {
        for (raw, kept) in [
            ("https://example.com/a?b=c#d", "https://example.com/a?b=c#d"),
            ("  HTTP://EXAMPLE.com  ", "http://example.com/"),
            ("//example.com/a", "https://example.com/a"),
            // Tabs and newlines inside a URL are removed before the scheme is read.
            ("ht\ttps://exa\nmple.com/", "https://example.com/"),
            ("https:example.com", "https://example.com/"),
            ("#section-2", "#section-2"),
            (" #a\tb", "#a b"),
        ] {
            assert_eq!(link(raw).as_deref(), Some(kept), "{raw:?}");
        }
        for refused in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "java\tscript:alert(1)",
            "java\nscript:alert(1)",
            " \u{1}javascript:alert(1)",
            "\u{a0}javascript:alert(1)",
            "vbscript:msgbox(1)",
            "data:text/html,<script>alert(1)</script>",
            "blob:https://example.com/1",
            "file:///etc/passwd",
            "ftp://example.com/",
            "tel:+15555550100",
            "cid:part@example.com",
            "my-mail-cid:part@example.com",
            "/relative",
            "relative",
            "https://",
            "",
            "#",
            "#my-mail-body",
            "#MY-MAIL-x",
        ] {
            assert_eq!(link(refused), None, "{refused:?}");
        }
        assert_eq!(
            link(&format!(
                "https://example.com/{}",
                "a".repeat(MAX_URL_BYTES)
            )),
            None
        );
        // Short as written, long once encoded.
        assert_eq!(
            link(&format!(
                "https://example.com/{}",
                "é".repeat(MAX_URL_BYTES / 4)
            )),
            None
        );
    }

    #[test]
    fn link_targets_are_written_in_ascii_without_a_name_in_front() {
        for (raw, kept) in [
            // A Cyrillic letter that looks like the Latin one.
            ("https://ex\u{430}mple.com/", "https://xn--exmple-4nf.com/"),
            (
                "https://example.com/\u{202e}gpj.exe",
                "https://example.com/%E2%80%AEgpj.exe",
            ),
            (
                "https://example.com@evil.example.net/",
                "https://evil.example.net/",
            ),
            ("https://a:b@example.com/", "https://example.com/"),
        ] {
            let link = link(raw).unwrap();
            assert_eq!(link, kept);
            assert!(link.is_ascii());
        }
    }

    #[test]
    fn mail_links_fill_in_harmless_fields_only() {
        for (raw, kept) in [
            ("mailto:a@example.com", "mailto:a@example.com"),
            (
                "MAILTO:a@example.com?Subject=Hi&body=x%0Ay",
                "mailto:a@example.com?subject=Hi&body=x%0Ay",
            ),
            (
                "mailto:?to=a@example.com&cc=b@example.com",
                "mailto:?to=a@example.com&cc=b@example.com",
            ),
            (
                "mailto:a@example.com?attach=/etc/passwd&subject=x",
                "mailto:a@example.com?subject=x",
            ),
            (
                "mailto:a@example.com?subject=x%0d%0aBcc:b@example.com",
                "mailto:a@example.com",
            ),
            (
                "mailto:a@example.com?subject#x",
                "mailto:a@example.com?subject=",
            ),
        ] {
            let once = link(raw).unwrap();
            assert_eq!(once, kept);
            assert_eq!(link(&once).as_deref(), Some(kept));
        }
        for refused in [
            "mailto:a@example.com%0aBcc:b@example.com",
            "mailto://example.com/x",
            "mailto:/a@example.com",
            "mailto:////////////////////x",
            "mailto:///..//x",
        ] {
            assert_eq!(link(refused), None, "{refused}");
        }
    }

    fn blocked(raw: &str) -> ImageSource {
        image_source(raw, &Policy::default())
    }

    fn allowed(raw: &str) -> ImageSource {
        image_source(raw, &Policy::allowing_remote_pictures())
    }

    #[test]
    fn remote_pictures_follow_the_policy_and_use_https() {
        for (raw, kept) in [
            (
                "https://EXAMPLE.com/a b.png",
                "https://example.com/a%20b.png",
            ),
            (" http://example.com/a.png ", "https://example.com/a.png"),
            ("//example.com/a.png", "https://example.com/a.png"),
            ("http://example.com:80/a.png", "https://example.com/a.png"),
            (
                "https://example.com:8443/a.png",
                "https://example.com:8443/a.png",
            ),
            ("https://192.0.2.1/a.png", "https://192.0.2.1/a.png"),
            ("https://[2001:db8::1]/a.png", "https://[2001:db8::1]/a.png"),
        ] {
            assert_eq!(blocked(raw), ImageSource::Blocked, "{raw}");
            assert_eq!(allowed(raw), ImageSource::Remote(kept.to_owned()), "{raw}");
        }
        for raw in [
            "http://example.com:8080/a.png",
            "https://user@example.com/a.png",
            "https://:pass@example.com/a.png",
            "https://localhost/a.png",
            "https://localhost./a.png",
            "https://router/a.png",
            "https://printer.local/a.png",
            "https://nas.home.arpa/a.png",
            "https://127.0.0.1/a.png",
            "https://2130706433/a.png",
            "https://0x7f.1/a.png",
            "https://10.0.0.1/a.png",
            "https://172.16.0.1/a.png",
            "https://192.168.1.1/a.png",
            "https://169.254.169.254/latest/meta-data",
            "https://100.64.0.1/a.png",
            "https://192.0.0.1/a.png",
            "https://192.88.99.1/a.png",
            "https://198.19.0.1/a.png",
            "https://[2001:0:c0a8:101::1]/a.png",
            "https://0.0.0.0/a.png",
            "https://224.0.0.1/a.png",
            "https://255.255.255.255/a.png",
            "https://[::1]/a.png",
            "https://[::ffff:192.168.1.1]/a.png",
            "https://[fd00::1]/a.png",
            "https://[fe80::1]/a.png",
            "https://[2002:c0a8:101::1]/a.png",
            "ftp://example.com/a.png",
            "wss://example.com/",
        ] {
            assert_eq!(blocked(raw), ImageSource::RefusedRemote, "{raw}");
            assert_eq!(allowed(raw), ImageSource::RefusedRemote, "{raw}");
        }
    }

    #[test]
    fn everything_else_is_refused() {
        for raw in [
            "javascript:alert(1)",
            "file:///home/user/a.png",
            "a.png",
            "/a.png",
            "https://",
            "",
            "cid:",
            "cid:%0a",
            "cid:<>",
            "qrc:/logo.png",
            "image://avatars/1",
        ] {
            assert_eq!(allowed(raw), ImageSource::Refused, "{raw:?}");
        }
        assert_eq!(
            allowed(&format!("cid:{}", "a".repeat(999))),
            ImageSource::Refused
        );
    }

    #[test]
    fn inline_parts_get_our_scheme_and_find_their_way_back() {
        for (raw, id, url) in [
            (
                "cid:logo@example.com",
                "logo@example.com",
                "my-mail-cid:logo@example.com",
            ),
            (
                "CID:%3Clogo@example.com%3E",
                "logo@example.com",
                "my-mail-cid:logo@example.com",
            ),
            ("cid:a b/c", "a b/c", "my-mail-cid:a%20b%2Fc"),
            ("cid:a?b#c", "a?b#c", "my-mail-cid:a%3Fb%23c"),
            ("cid:é\"", "é\"", "my-mail-cid:%C3%A9%22"),
            ("cid:<<a>>", "a", "my-mail-cid:a"),
        ] {
            let expected = ImageSource::Inline {
                url: url.to_owned(),
                content_id: id.to_owned(),
            };
            assert_eq!(blocked(raw), expected, "{raw}");
            assert_eq!(blocked(url), expected, "{raw}");
            assert_eq!(content_id_of(url).as_deref(), Some(id));
        }
        assert_eq!(content_id_of("cid:a"), None);
        assert_eq!(content_id_of("https://example.com/"), None);
        assert_eq!(content_id_of("my-mail-cid:"), None);
        assert_eq!(content_id_of("nothing"), None);
    }

    /// The beginning of a PNG of 3 by 2 pixels.
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x03\0\0\0\x02";

    fn data(media_type: &str, bytes: &[u8]) -> String {
        format!("data:{media_type};base64,{}", STANDARD.encode(bytes))
    }

    #[test]
    fn data_urls_hold_raster_pictures_only() {
        const JPEG: &[u8] = b"\xff\xd8\xff\xc0\0\x11\x08\0\x02\0\x03";
        const GIF: &[u8] = b"GIF89a\x03\0\x02\0\0\0\0\x2c\0\0\0\0\x03\0\x02\0\0";
        const WEBP: &[u8] = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0\x9d\x01\x2a\x03\0\x02\0";
        let kept = |url: &str| ImageSource::Data {
            url: url.to_owned(),
            pixels: 6,
            width: 3,
            height: 2,
        };
        for (media_type, bytes) in [
            ("image/png", PNG),
            ("image/jpeg", JPEG),
            ("image/gif", GIF),
            ("image/webp", WEBP),
        ] {
            let url = data(media_type, bytes);
            assert_eq!(blocked(&url), kept(&url));
        }
        let png = data("image/png", PNG);
        let encoded = STANDARD.encode(PNG);
        for raw in [
            png.replace("data:image/png", "DATA:Image/PNG;charset=utf-8"),
            png.replace("base64,", "base64,\r\n "),
            png.trim_end_matches('=').to_owned(),
            format!(
                "data:image/png;base64,{}",
                encoded.replace('=', "%3D").replace('/', "%2F")
            ),
        ] {
            assert_eq!(blocked(&raw), kept(&png), "{raw}");
        }
        assert_eq!(
            blocked(&data("image/jpg", JPEG)),
            kept(&data("image/jpeg", JPEG))
        );
        for refused in [
            data("image/svg+xml", b"<svg onload=alert(1)>"),
            data("image/png", b"<svg onload=alert(1)>"),
            data("image/webp", b"RIFF\0\0"),
            data("image/png", b"\x89PNG\r\n\x1a\n\0"),
            data("image/png", GIF),
            data("image/bmp", PNG),
            data("text/html", PNG),
            data("", PNG),
            "data:image/png,abc".to_owned(),
            "data:image/png;base64".to_owned(),
            "data:image/png;base64,***".to_owned(),
            "data:image/png;base64,%FF".to_owned(),
            "data:".to_owned(),
        ] {
            assert_eq!(blocked(&refused), ImageSource::Refused, "{refused}");
        }
    }

    #[test]
    fn a_large_data_url_is_refused() {
        let mut policy = Policy::default();
        policy.limits.max_data_image_bytes = PNG.len();
        let mut bytes = PNG.to_vec();
        assert!(matches!(
            image_source(&data("image/png", &bytes), &policy),
            ImageSource::Data { .. }
        ));
        bytes.push(0);
        assert_eq!(
            image_source(&data("image/png", &bytes), &policy),
            ImageSource::Refused
        );
        bytes.resize(1000, 0);
        assert_eq!(
            image_source(&data("image/png", &bytes), &policy),
            ImageSource::Refused
        );
    }

    #[test]
    fn whoever_fetches_a_picture_is_told_the_same() {
        let fetched = |url: &str| remote_picture_url(url).map(String::from);
        assert_eq!(
            fetched("http://example.com/a.png").as_deref(),
            Some("https://example.com/a.png")
        );
        for refused in [
            "https://127.0.0.1/",
            "https://router.lan/",
            "https://user@example.com/",
            "ftp://example.com/",
            "file:///etc/hostname",
            "a.png",
        ] {
            assert_eq!(fetched(refused), None, "{refused}");
        }
        for (address, public) in [
            ("93.184.215.14", true),
            ("10.0.0.1", false),
            ("::ffff:10.0.0.1", false),
            ("2606:4700::1", true),
            ("fe80::1", false),
        ] {
            assert_eq!(is_public_address(address.parse().unwrap()), public);
        }
    }

    #[test]
    fn remote_addresses_are_recognised_for_counting() {
        for remote in [
            "https://example.com/",
            " HTTP://a/",
            "//example.com/x",
            "ftp://example.com/",
        ] {
            assert!(is_remote(remote), "{remote}");
        }
        for local in [
            "cid:a",
            "data:image/png;base64,",
            "a.css",
            "",
            "javascript:1",
        ] {
            assert!(!is_remote(local), "{local}");
        }
    }

    #[test]
    fn the_first_candidate_of_a_srcset_is_found() {
        assert_eq!(first_candidate("a.png 1x, b.png 2x"), "a.png");
        assert_eq!(first_candidate(" ,, a.png, b.png"), "a.png");
        assert_eq!(first_candidate("a.png"), "a.png");
        assert_eq!(first_candidate("a,b.png\t2x"), "a,b.png");
        assert_eq!(first_candidate(" , "), "");
        assert_eq!(first_candidate(""), "");
    }
}
