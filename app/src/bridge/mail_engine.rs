//! The engine that shows HTML (Qt `WebEngine`), from the C++ shim (`app/shims/mail_view.cpp`), and
//! the questions it asks: each is answered by [`mail_page`](super::mail_page).

use std::cell::OnceCell;

use my_mail_pictures::{FetchError, Fetcher, Picture, PictureLoader};

use super::mail_page::{self, Answer, Purpose, Verdict};
use crate::web_engine;

#[cxx_qt::bridge]
pub mod ffi {
    /// What the engine wants to load.
    #[namespace = "mymail"]
    enum MailPurpose {
        Page,
        Picture,
        Other,
    }

    /// What becomes of a request.
    #[namespace = "mymail"]
    struct MailVerdict {
        /// It goes on as it is.
        pass: bool,
        /// Not empty: it goes on to this address.
        redirect: String,
    }

    /// How a request is answered.
    #[namespace = "mymail"]
    enum MailAnswerKind {
        Refuse,
        Page,
        Picture,
        Later,
    }

    /// The answer to a request.
    #[namespace = "mymail"]
    struct MailAnswer {
        kind: MailAnswerKind,
        media_type: String,
        policy: String,
        body: Vec<u8>,
    }

    #[namespace = "mymail"]
    extern "Rust" {
        #[cxx_name = "judgeMailRequest"]
        fn judge_mail_request(url: &str, purpose: MailPurpose, initiator: &str) -> MailVerdict;

        #[cxx_name = "answerMailRequest"]
        fn answer_mail_request(url: &str, initiator: &str, request: u64) -> MailAnswer;

        #[cxx_name = "mailRequestOver"]
        fn mail_request_over(request: u64);
    }

    unsafe extern "C++" {
        include!(<QtCore/QObject>);
        /// Qt's base object.
        type QObject = cxx_qt::QObject;
    }

    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/mail_view.h");

        /// What the engine needs before the application object exists. Starts nothing.
        #[cxx_name = "prepareMailEngine"]
        fn prepare_mail_engine();

        /// Whether the engine's page process can be put in a sandbox here.
        #[cxx_name = "mailEngineSandboxWorks"]
        fn mail_engine_sandbox_works() -> bool;

        /// The profile messages are shown with; starts the engine. Null when it cannot be locked
        /// down.
        #[cxx_name = "mailEngineProfile"]
        fn mail_engine_profile() -> *mut QObject;

        /// Ends the engine, if it was started: when the last view is gone and before the
        /// application object is.
        #[cxx_name = "closeMailEngine"]
        fn close_mail_engine();

        /// See `app/shims/mail_view.h`.
        ///
        /// # Safety
        ///
        /// `view` is null or a living object, on Qt's thread.
        #[cxx_name = "lockMailView"]
        unsafe fn lock_mail_view(view: *mut QObject) -> bool;

        /// See `app/shims/mail_view.h`.
        ///
        /// # Safety
        ///
        /// As [`lock_mail_view`].
        #[cxx_name = "lookAtMailView"]
        unsafe fn look_at_mail_view(view: *mut QObject);

        /// See `app/shims/mail_view.h`.
        ///
        /// # Safety
        ///
        /// As [`lock_mail_view`].
        #[cxx_name = "scrollMailView"]
        unsafe fn scroll_mail_view(view: *mut QObject, x: f64, y: f64);

        /// Answers a request that waits for a remote picture.
        #[cxx_name = "giveMailPicture"]
        fn give_mail_picture(request: u64, media_type: &str, bytes: &[u8]);

        /// The same, when there is none.
        #[cxx_name = "refuseMailPicture"]
        fn refuse_mail_picture(request: u64);
    }
}

thread_local! {
    /// Fetches the remote pictures the reader allowed; made with the first one.
    static LOADER: OnceCell<Option<PictureLoader>> = const { OnceCell::new() };
}

fn judge_mail_request(url: &str, purpose: ffi::MailPurpose, initiator: &str) -> ffi::MailVerdict {
    let purpose = match purpose {
        ffi::MailPurpose::Page => Purpose::Page,
        ffi::MailPurpose::Picture => Purpose::Picture,
        _ => Purpose::Other,
    };
    let (pass, redirect) = match mail_page::judge(url, purpose, initiator) {
        Verdict::Pass => (true, String::new()),
        Verdict::Redirect(address) => (true, address),
        Verdict::Refuse => {
            // Not where to: that is the message's.
            tracing::debug!(?purpose, "the message view was refused a request");
            (false, String::new())
        }
    };
    ffi::MailVerdict { pass, redirect }
}

fn answer_mail_request(url: &str, initiator: &str, request: u64) -> ffi::MailAnswer {
    let answer = LOADER.with(|loader| {
        let loader = || loader.get_or_init(make_loader).as_ref();
        mail_page::answer(url, initiator, request, loader)
    });
    let mut reply = ffi::MailAnswer {
        kind: ffi::MailAnswerKind::Refuse,
        media_type: String::new(),
        policy: String::new(),
        body: Vec::new(),
    };
    match answer {
        Answer::Refuse => {}
        Answer::Page { html, policy } => {
            reply.kind = ffi::MailAnswerKind::Page;
            reply.policy = policy;
            reply.body = html.into_bytes();
        }
        Answer::Part(picture) => {
            reply.kind = ffi::MailAnswerKind::Picture;
            picture
                .format()
                .media_type()
                .clone_into(&mut reply.media_type);
            reply.body = picture.bytes().to_vec();
        }
        Answer::Later => reply.kind = ffi::MailAnswerKind::Later,
    }
    reply
}

fn mail_request_over(request: u64) {
    mail_page::over(request);
}

fn make_loader() -> Option<PictureLoader> {
    match Fetcher::new() {
        Ok(fetcher) => Some(PictureLoader::new(fetcher)),
        Err(error) => {
            tracing::error!(%error, "remote pictures cannot be fetched");
            None
        }
    }
}

/// Fetches remote pictures with `fetcher`, the tests' own. Only before the first one is asked for.
#[cfg(feature = "test-endpoints")]
pub(crate) fn fetch_with(fetcher: Fetcher) -> bool {
    LOADER.with(|loader| loader.set(Some(PictureLoader::new(fetcher))).is_ok())
}

/// Hands the engine a remote picture it waits for, or tells it that there is none. On Qt's thread.
pub(crate) fn deliver(request: u64, result: &Result<Picture, FetchError>) {
    mail_page::over(request);
    match result {
        Ok(picture) => {
            ffi::give_mail_picture(request, picture.format().media_type(), picture.bytes());
        }
        Err(_) => ffi::refuse_mail_picture(request),
    }
}

/// Why no message can be shown as HTML in this process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EngineProblem {
    /// The environment the engine reads is not the one `main` set (`web_engine`).
    Environment,
    /// The system gives the engine no sandbox.
    Sandbox,
    /// The engine cannot be locked down.
    Profile,
}

/// The profile messages are shown with; the first call starts the engine.
///
/// The engine is never started without its sandbox or with other flags than ours: hostile HTML is
/// its daily bread, and what a hole in it gives away depends on both.
pub(crate) fn profile() -> Result<*mut ffi::QObject, EngineProblem> {
    if !web_engine::is_locked_down() {
        return Err(EngineProblem::Environment);
    }
    if !ffi::mail_engine_sandbox_works() {
        return Err(EngineProblem::Sandbox);
    }
    let profile = ffi::mail_engine_profile();
    if profile.is_null() {
        return Err(EngineProblem::Profile);
    }
    Ok(profile)
}
