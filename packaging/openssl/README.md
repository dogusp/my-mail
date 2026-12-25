# Our own OpenSSL

S/MIME and OpenPGP compute with OpenSSL. It is linked into **one program only**, the helper without rights that opens and
signs encrypted mail (`my-mail-seal`), never into my-mail itself. Every package carries this one, built here:

- Debian 12 and Ubuntu 24.04 have OpenSSL 3.0, which is too old; Fedora 45 has 4.0. One version for all of them is one to
  test, and one to update on the day a fault becomes known.
- A system's library reads settings from the disk and may forbid what others allow. Fedora's refuses SHA-1 in signatures, so
  a good old signature looks like a wrong one there.

**It is ours to update.** `check.sh` in the weekly CI says when. OpenSSL announces faults on <https://openssl-library.org/news/vulnerabilities/>. 3.5 is a series with long
support (until April 2030). A new version: change `source.txt` (compare the sum with the one beside the archive and check its
signature with OpenSSL's key), run the tests of `crates/openssl-cms` against it, and release.

| File | |
| --- | --- |
| `source.txt` | The archive's address and SHA-256 |
| `fetch.sh <folder>` | Downloads it. The only step with network |
| `check.sh` | Fails when a newer version of our series is out, or the series nears its end. Needs git and the network; its own test is `test-check.sh` |
| `helper.sh <folder>\|system <cargo command>` | Runs cargo for `my-mail-seal` with everything its build needs |
| `build.sh <archive> <folder>` | Checks it again and builds `libcrypto.a` and `libssl.a`, without network. Same compiler, same bytes |

Left out are the ciphers no mail uses, Blowfish and binary curves among them. CAST5 and IDEA stay for one thing only: reading
old OpenPGP mail. S/MIME reads neither.

`helper.sh <folder> build --release` builds the helper with them, and `helper.sh system test` tests it with the system's OpenSSL. It needs
libclang (`clang-libs` on Fedora and Rocky Linux; the Flatpak's SDK has it), which reads OpenSSL's headers for Sequoia.

## In the packages

`my-mail-seal` is in every package, in the same folder as `my-mail`, which looks for it there. The archive is fetched beforehand and the
builds have no network.

| Package | Where it is built | Its licence |
| --- | --- | --- |
| `.deb`, AppImage | `bundle/build.sh` | `licences/OpenSSL.txt` |
| `.rpm` | `rpm/build.sh`, before `rpmbuild`; the package says `bundled(openssl)` | `OPENSSL-LICENCE.txt`, with the others |
| Flatpak | the module `openssl` of the manifest, of which nothing is left in the package | `OPENSSL-LICENCE.txt`, with the others |

A new version is changed in three places: `source.txt`, `packaging/sources.txt` (what is linked in is part of the program's source,
GPL-3.0 section 6) and the Flatpak's manifest. `packaging/tests/openssl.sh` says when they differ. `check-release-binary.sh`
refuses a `my-mail-seal` without this version and any other program with OpenSSL in it.

**Windows and macOS** use the same archive. For macOS it is `build.sh` twice, once for each processor
(`OPENSSL_TARGET=darwin64-arm64` and `darwin64-x86_64`); for Windows `build-windows.sh`, with Microsoft's compiler. There
the target is `VC-WIN64A-ONECORE`: it is `VC-WIN64A` without the window system, which a helper is not allowed to use. It is also told
that Windows is version 10 (`_WIN32_WINNT`), or it takes its random numbers from CryptoAPI, out of a helper's reach. In both
packages the licence is `licences/OpenSSL.txt`.
