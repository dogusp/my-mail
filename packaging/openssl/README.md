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

Tried on 2026-12-23, x86-64, building without network and running the tests of `crates/openssl-cms`: Rocky Linux 9 (`.deb`,
AppImage) and Fedora 45 (`.rpm`). In the Flatpak's SDK the library was built, and in its runtime the tests were run. The lines below are **not in the packages yet**: no program that ships
links OpenSSL before `my-mail-seal` is there. They go in with it, and with
`helper.sh`; the program belongs into the same folder as `my-mail`.

**`.deb` and AppImage**, `bundle/Containerfile`: `perl-interpreter perl-lib perl-FindBin perl-IPC-Cmd perl-Time-Piece
perl-File-Compare perl-File-Copy`. `bundle/build.sh`, before `cargo build`:

```bash
archive=$(/packaging/openssl/fetch.sh /build/openssl)
rm -rf /build/openssl/built
/packaging/openssl/build.sh "$archive" /build/openssl/built
export OPENSSL_DIR=/build/openssl/built OPENSSL_STATIC=1 OPENSSL_NO_VENDOR=1
install -Dm644 /build/openssl/built/LICENSE.txt "$licences/OpenSSL.txt"   # where the other licences are laid out
```

**`.rpm`**: the same Perl packages in `rpm/Containerfile`; the same lines in `rpm/build.sh` before `rpmbuild`, as `%build`
has no network. The licence goes into `%files` with `%license`.

**Flatpak**, before the module `my-mail`; the SDK has all of the Perl:

```yaml
  - name: openssl
    buildsystem: simple
    build-commands:
      - bash openssl/build.sh openssl-3.5.10.tar.gz ${FLATPAK_DEST}/openssl
    # Linked into the helper: nothing of it is needed at run time.
    cleanup: ['*']
    sources:
      - type: file
        url: https://github.com/openssl/openssl/releases/download/openssl-3.5.10/openssl-3.5.10.tar.gz
        sha256: 809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03
      - {type: file, path: ../openssl/build.sh, dest: openssl}
      - {type: file, path: ../openssl/source.txt, dest: openssl}
```

and in the module `my-mail`, `env`: `OPENSSL_DIR: /app/openssl`, `OPENSSL_STATIC: '1'`, `OPENSSL_NO_VENDOR: '1'`, with a command
that installs `/app/openssl/LICENSE.txt` beside the other licences. The module itself was not run by `flatpak-builder` yet.

**Everywhere**: the line of `source.txt` also goes into `packaging/sources.txt` (what is linked in is part of the program's source,
GPL-3.0 section 6), and `check-release-binary.sh` should ask that the helper contains `OpenSSL 3.5.10` and my-mail does not.

**Windows and macOS** are not written: they need the same archive with their own compiler and have not been tried. On
Windows the target has to be `VC-WIN64A-ONECORE`: it is `VC-WIN64A` without the window system, which a helper is not
allowed to use.
