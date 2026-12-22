# Licence texts Cargo does not know

`build.rs` lists every package linked into my-mail with the licence files it ships. These are the texts of
what is not a package, or ships none:

| File | For | From |
| --- | --- | --- |
| `LGPL-3.0-only.txt` | Qt, Qt WebEngine | Qt's sources |
| `LGPL-2.1-or-later.txt` | Blink, in Qt WebEngine | Qt's sources |
| `Chromium.txt` | Chromium, in Qt WebEngine | Qt WebEngine's sources |
| `SQLite.txt` | SQLite | <https://sqlite.org/copyright.html>, in our words |
| `CLDR.txt` | The names of time zones (`src/replies/windows_zones.rs`) | <https://github.com/unicode-org/cldr> |
| `cxx-qt.txt` | `cxx-qt`, `cxx-qt-lib` | The MIT licence, with the copyright of their source files |

The fonts' is `app/resources/fonts/LICENCE.txt`, my-mail's own `LICENSE`.
