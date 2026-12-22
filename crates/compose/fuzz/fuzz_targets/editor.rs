//! Any HTML, as the editor's, pasted or in a draft, gives a text that sanitising does not change.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_compose::{Fragment, PictureSource};

fuzz_target!(|html: &str| {
    let picture = |src: &str| Some(PictureSource::Inline(format!("{}@x", src.len())));
    let fragments = [
        Fragment::from_editor(html, picture).map(|converted| converted.fragment),
        Ok(Fragment::from_mail(html).fragment),
        Ok(Fragment::from_paste(html).fragment),
        Ok(Fragment::from_text(html)),
    ];
    for fragment in fragments.into_iter().flatten() {
        assert_eq!(
            Fragment::from_mail(fragment.html()).fragment.html(),
            fragment.html()
        );
        let _ = fragment.for_editor(PictureSource::url);
    }
});
