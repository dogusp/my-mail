//! The pictures of a message (ARCHITECTURE §7.2).
//!
//! A picture is bytes from a stranger, whether it came with the message or from the web. This
//! crate recognises it by its bytes ([`Picture::read`]), refuses what is no raster picture or would
//! take too much memory when it is decoded, alone or with the message's others ([`PictureRoom`]), and fetches the remote ones the user allowed
//! ([`Fetcher`]): over HTTPS only, never from the user's own network, without cookies, a referrer
//! or anything that names my-mail or the user. [`PictureLoader`] does so on a thread of its own for
//! the message view, whose engine has no way to the network itself.
//!
//! It does not decode anything: that happens in the view's sandboxed process.

mod fetch;
mod loader;

pub use fetch::{FetchError, Fetcher, MAX_PICTURE_BYTES};
pub use loader::{LoaderError, Pending, PictureLoader};
// The sanitiser holds the pictures inside the HTML to the same rules.
pub use my_mail_sanitize::{
    Format, MAX_MESSAGE_PIXELS, MAX_PIXELS, MAX_SIDE, Picture, PictureProblem, PictureRoom,
};
