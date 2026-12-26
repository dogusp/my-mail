# Licence texts Cargo does not know

`build.rs` lists every package linked into my-mail with the licence files it ships. These are the texts of
what is not a package, or ships none:

| File | For | From |
| --- | --- | --- |
| `LGPL-3.0-only.txt` | Qt, Qt WebEngine | Qt's sources |
| `LGPL-2.1-or-later.txt` | Blink, in Qt WebEngine | Qt's sources |
| `Chromium.txt` | Chromium, in Qt WebEngine | Qt WebEngine's sources |
| `OpenSSL.txt` | OpenSSL, in `my-mail-seal` (`packaging/openssl`) | `LICENSE.txt` of OpenSSL's sources |
| `Rust.txt` | Rust's standard library | `licenses/MIT.txt` and `COPYRIGHT` of Rust |
| `SQLite.txt` | SQLite | <https://sqlite.org/copyright.html>, in our words |
| `CLDR.txt` | The names of time zones (`crates/mail-model/src/zone_names/table.rs`) | <https://github.com/unicode-org/cldr> |
| `cxx-qt.txt` | `cxx-qt`, `cxx-qt-lib` | The MIT licence, with the copyright of their source files |
| `objc2.txt` | `objc2`, `block2`, `dispatch2` and the packages for Apple's frameworks, on macOS | `LICENSE-MIT.txt` of <https://github.com/madsmtm/objc2> |

The licence of Thunderbird's list of mail servers and of Mozilla's roots stands beside them (`crates/discover/table`, `crates/trust/roots`). The fonts' is `app/resources/fonts/LICENCE.txt`, my-mail's own `LICENSE`.
