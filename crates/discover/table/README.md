# The table of providers

`thunderbird.rs` holds the mail servers of the providers in
[Thunderbird's autoconfiguration database](https://github.com/thunderbird/autoconfig) ("ISPDB",
created by Ben Bucksch), at the commit in `COMMIT`. my-mail looks an address's domain up here first,
so for most people nobody is asked about their mail settings.

**Licence.** The database is under the Mozilla Public License 2.0, and so is `thunderbird.rs`, which is
made from it; the licence is in `LICENSE-MPL-2.0.txt`. The rest of the crate is GPL-3.0-or-later. The MPL
allows the two together (its section 3.3, "Secondary Licenses"). The original files are at the address
above.

**What was changed.** Of each file only this is kept: the domains, a name, one IMAP and one SMTP server,
the template of the user name, and the page about turning access for mail apps on. TLS from the first
byte is preferred over `STARTTLS`. Left out are POP3, servers without encryption or without a password
sign-in, and files with nothing left. Our own additions and corrections are not in this file: they are
in `src/provider.rs` and in `Entry::settings` (`src/table.rs`).

**Making it again.** `update.sh` fetches the pinned commit and writes the file; `update.sh --check` compares.
A test holds the file against the digest in its heading, so an edit by hand is noticed offline.
The files are read by the same reader as any stranger's settings file (`src/autoconfig.rs`).
