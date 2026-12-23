# Who is trusted for mail

`mozilla.pem` holds every root certificate that Mozilla trusts for e-mail, from
[NSS](https://github.com/nss-dev/nss) at the version in `SOURCE`. Thunderbird decides by the same list. It is not the
list for web sites: many of those roots may say nothing about people.

**Licence.** Mozilla's file (`lib/ckfw/builtins/certdata.txt`) is under the Mozilla Public License 2.0, and so is
`mozilla.pem`, which is made from it; the licence is in `LICENSE-MPL-2.0.txt`. The rest of the crate is GPL-3.0-or-later,
which the MPL allows (its section 3.3).

**What was changed.** Only the certificates trusted for e-mail are kept, with their names. A line `# until:` stands where
Mozilla no longer believes what a root made after that day; `src/roots.rs` reads it. In this version Mozilla has such dates
for web sites only, and those say nothing about mail.

**Who is left out.** `LEFT_OUT` in `make.py` has an entry for each root that Mozilla trusts and my-mail does not: its name, its
hash, the reason and where that can be checked. It is one, "Comodo AAA Services root", which Fedora took out because
intermediates under it were compromised. `make.py` stops when an entry no longer fits Mozilla's list. Whoever needs such a
root can trust it himself in my-mail.

**Keeping it new.** `update.sh --newer` runs in the weekly CI: it fails when Mozilla has released another list. Then
put the tag and commit it names into `SOURCE`, run `update.sh`, and read the diff. `update.sh --check` compares the
file with what the commit gives. Both need git, Python 3 and the network.
