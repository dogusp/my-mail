//! `my-mail-seal`: started by my-mail for one piece of work with signed or encrypted mail, and of no use to anybody
//! else.

use std::process::ExitCode;

fn main() -> ExitCode {
    let worker = my_mail_seal_helper::prepare();
    my_mail_confine::helper::run(|_| worker)
}
