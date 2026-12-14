---
name: untrusted-content
description: How my-mail handles mail content safely: parsing, HTML sanitising, the locked-down WebEngine view, remote content, links and attachments. Read before touching parsing, display or attachments.
---

# Untrusted content

Every message is written by a stranger who may be an attacker.

- **Parse in Rust** (`mail-parser` for MIME), with size limits; never in QML or C++.
- **Sanitise HTML in Rust** with `ammonia` and our allow-list: no scripts, no event handlers, no
  forms, no iframes/objects/embeds, no `javascript:` or `data:` URLs except inline images we put
  there ourselves; CSS limited to presentation.
- **Show it locked down:** a dedicated Qt WebEngine profile with JavaScript off, plugins off, local
  file access off, a strict Content-Security-Policy, and the request interceptor (C++ shim) that blocks
  every request unless the user allowed remote content for this message or sender.
- **Remote content** is off by default; allowing it is per message or per sender, remembered.
- **Links** show their real target before opening and open in the system browser.
- **Attachments** are never opened automatically; saving checks the file name (no path parts, no
  reserved names) and opening hands the file to the system.
- Every rule here has a test: a corpus of hostile messages in `tests/corpus/` (scripts, tracking
  pixels, CSS tricks, malformed MIME) that must render safely.
