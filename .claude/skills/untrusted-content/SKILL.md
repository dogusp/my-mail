---
name: untrusted-content
description: How my-mail handles mail content safely: parsing, HTML sanitising, the locked-down WebEngine view, remote content, links and attachments. Read before touching parsing, display or attachments.
---

# Untrusted content

Every message is written by a stranger who may be an attacker.

- **Parse in Rust** (our own `crates/mime` for MIME, without `unsafe`), with size limits; never in QML or C++.
- **Sanitise HTML in Rust** (`crates/sanitize`, ARCHITECTURE §7.1): our own writer with allow-lists,
  `ammonia` as a second opinion. No scripts, event handlers, forms, iframes/objects/embeds or
  `javascript:` URLs; CSS limited to presentation. A message may carry its own `data:` pictures
  (PNG, JPEG, GIF, WebP), checked by their bytes and size.
- **Every picture has a limit in pixels**, and all of a message together (`Picture::read`,
  `PictureRoom`), wherever it comes from: small files can take gigabytes once decoded.
- **Show it locked down:** a dedicated Qt WebEngine profile with JavaScript off, plugins off, local
  file access off, a strict Content-Security-Policy, and a request interceptor (C++ shim) that asks
  Rust about every request. The engine has no network at all (ARCHITECTURE §7.2).
- **Our own scripts** run only beside a page, in the isolated world (the marks of a search,
  `app/src/bridge/mail_marks.rs`): constant text plus numbers and colours, nothing from a message or
  from the user, and no change to the page's elements.
- **Remote content** is off by default; allowing it is per message or per sender, remembered. Only
  pictures are ever loaded, and Rust fetches them (`crates/pictures`): HTTPS, public addresses, no
  cookies or referrer. The engine never does.
- **Links** show their real target (ASCII, `xn--`) and open in the system browser; one whose words name
  another place is asked about first. Never compare or show an address by Qt's text (`toString()`): it
  writes look-alike letters for `xn--`. Use `toEncoded()` and `ChosenLink::find`.
- **Attachments** are never opened automatically; saving checks the file name (no path parts, no
  reserved names) and opening hands the file to the system.
- **No core dumps** (`app/src/core_dumps.rs`): they would hold open mail and tokens.
- Every rule here has a test: hostile messages in `crates/sanitize/tests/corpus/` and
  `app/tests/mail_view_hostile.txt`, which `app/tests/mail_view.rs` also shows in the real engine.
