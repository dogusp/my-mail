//! Any HTML, as the editor's, pasted or in a draft, gives a text that sanitising does not change.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_compose::{Fragment, PictureSource};

fuzz_target!(|html: &str| {
    let picture = |src: &str| Some(PictureSource::Inline(format!("{}@x", src.len())));
    // The editor's colours are the user's own. Opened as a mail, words in the colour of their ground are given one that is seen, once.
    let edited = Fragment::from_editor(html, picture).ok().map(|converted| {
        let opened = Fragment::from_mail(converted.fragment.html()).fragment;
        assert_eq!(opened.text(), converted.fragment.text());
        opened
    });
    let fragments = [
        edited,
        Some(Fragment::from_mail(html).fragment),
        Some(Fragment::from_paste(html).fragment),
        Some(Fragment::from_text(html)),
    ];
    for fragment in fragments.into_iter().flatten() {
        assert_eq!(
            Fragment::from_mail(fragment.html()).fragment.html(),
            fragment.html()
        );
        let _ = fragment.for_editor(PictureSource::url);
    }
});
