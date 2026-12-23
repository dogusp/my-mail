//! Certificates in files: as they are (DER), or as text (PEM), one or many.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

/// The largest file that is read. The largest lists of a whole system have half a megabyte.
pub(crate) const FILE: usize = 4 * 1024 * 1024;

const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const END: &str = "-----END CERTIFICATE-----";

/// One certificate of a text, and the lines before it.
pub(crate) struct Block<'a> {
    pub(crate) before: Vec<&'a str>,
    pub(crate) der: Vec<u8>,
}

/// Every certificate of a text. What is not whole, and everything that is not one, is left out.
pub(crate) fn blocks(text: &str) -> Vec<Block<'_>> {
    let (mut found, mut before) = (Vec::new(), Vec::new());
    let mut lines = text.lines().map(str::trim);
    while let Some(line) = lines.next() {
        if line != BEGIN {
            before.push(line);
            continue;
        }
        let mut body = String::new();
        let is_whole = lines.by_ref().take_while(|line| *line != END).all(|line| {
            body.push_str(line);
            !line.starts_with('-')
        });
        if is_whole && let Ok(der) = STANDARD.decode(&body) {
            let before = std::mem::take(&mut before);
            found.push(Block { before, der });
        }
        before.clear();
    }
    found
}

/// Every certificate of a file, in either form (DER). None if there is none.
///
/// For the file of "Trust your company's certificate" too. Nothing about them is judged here.
#[must_use]
pub fn certificates(file: &[u8]) -> Vec<Vec<u8>> {
    if file.len() > FILE {
        return Vec::new();
    }
    // A certificate begins with a sequence of more than 127 bytes, which is no text.
    let all = match file {
        [0x30, length, ..] if *length >= 0x80 => vec![file.to_vec()],
        _ => {
            let text = String::from_utf8_lossy(file);
            blocks(&text).into_iter().map(|one| one.der).collect()
        }
    };
    let is_one = |der: &Vec<u8>| my_mail_cms_envelope::Identity::of_certificate(der).is_ok();
    all.into_iter().filter(is_one).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;

    use super::*;

    fn some() -> &'static str {
        // The first two of the real ones.
        let text = include_str!("../roots/mozilla.pem");
        let end = text.match_indices(END).nth(1).unwrap().0 + END.len();
        &text[..end]
    }

    #[test]
    fn a_file_holds_one_or_many() {
        let two = certificates(some().as_bytes());
        assert_eq!(two.len(), 2);
        assert_eq!(certificates(&two[0]), [two[0].clone()]);
        let windows = some().replace('\n', "\r\n");
        assert_eq!(certificates(windows.as_bytes()), two);
    }

    #[test]
    fn what_is_no_certificate_is_left_out() {
        let two = certificates(some().as_bytes());
        // The first is cut off, and the second is not lost with it.
        let end = some().find(END).unwrap();
        let cut = format!("{}\n-----\n{}", &some()[..end - 100], &some()[end..]);
        assert_eq!(certificates(cut.as_bytes()), two[1..]);
        let key = some().replace("CERTIFICATE", "PRIVATE KEY");
        for nothing in [key.as_bytes(), b"", &two[0][..100], &[0x30, 0x82]] {
            assert_eq!(certificates(nothing).len(), 0);
        }
        let mut large = some().as_bytes().to_vec();
        large.resize(FILE + 1, b'\n');
        assert_eq!(certificates(&large).len(), 0);
    }

    proptest! {
        #[test]
        fn nothing_breaks_it(file: Vec<u8>, inner in "[A-Za-z0-9+/=\n-]{0,80}") {
            let _ = certificates(&file);
            let _ = certificates(format!("{BEGIN}\n{inner}\n{END}").as_bytes());
        }
    }
}
