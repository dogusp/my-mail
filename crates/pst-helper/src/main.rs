//! `my-mail-pst`: reads one Outlook data file for my-mail, in a process without rights. It is started by my-mail and
//! by nobody else.

use std::process::ExitCode;

fn main() -> ExitCode {
    my_mail_pst_helper::run()
}
