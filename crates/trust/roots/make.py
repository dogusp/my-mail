#!/usr/bin/env python3
"""Makes mozilla.pem from Mozilla's certdata.txt: every root that is trusted for e-mail, and nothing else.

    make.py <certdata.txt> <name of the version>

It stops at whatever it does not know, rather than leave a root out or in by mistake.
"""

import base64
import hashlib
import sys

# Whom Mozilla trusts and my-mail does not. Only for a reason that somebody else can check at its source.
LEFT_OUT = [
    {
        "name": "Comodo AAA Services root",
        "sha256": "d7a7a0fb5d7e2731d771e9484ebcdef71d5f0c3e0a2948782bc83ee0ea699ef4",
        # my-mail asks nobody whether a certificate was taken back unless the person wants it, so it cannot count on
        # hearing of those. What Sectigo issues today has roots of its own here.
        "reason": "compromise of intermediates signed by this root",
        "source": "Fedora, rpms/ca-certificates, commit c1ced1e of 2026-10-21",
    },
]

HEAD = """\
# Who is trusted for signed and encrypted mail: Mozilla's list for e-mail, as of {version},
# without those make.py leaves out. Made by update.sh, never by hand. {count} roots.
#
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of the MPL was not
# distributed with this file, You can obtain one at http://mozilla.org/MPL/2.0/.
"""


def objects(lines):
    """Every object of the file, as a dictionary of its attributes."""
    found, rows = [], iter(lines)
    for row in rows:
        row = row.rstrip("\n")
        if not row.startswith("CKA_"):
            continue
        name, kind, *value = row.split(" ", 2)
        if name == "CKA_CLASS":
            found.append({})
        if kind == "MULTILINE_OCTAL":
            octal = ""
            while (row := next(rows).rstrip("\n")) != "END":
                octal += row
            digits = octal.split("\\")
            if digits[0] or any(len(one) != 3 for one in digits[1:]):
                sys.exit(f"{name} is not written in octal")
            found[-1][name] = bytes(int(one, 8) for one in digits[1:])
        else:
            found[-1][name] = value[0] if value else ""
    return found


def label(root):
    return root["CKA_LABEL"].strip('"')


def main(path, version):
    with open(path, encoding="utf-8") as file:
        everything = objects(file)

    def those(kind):
        named = {}
        for one in everything:
            if one["CKA_CLASS"] == kind:
                key = (one["CKA_ISSUER"], one["CKA_SERIAL_NUMBER"])
                if key in named:
                    sys.exit("two of one kind for one certificate")
                named[key] = one
        return named

    certificates, words = those("CKO_CERTIFICATE"), those("CKO_NSS_TRUST")
    roots = []
    for key, word in words.items():
        match word["CKA_TRUST_EMAIL_PROTECTION"]:
            case "CKT_NSS_TRUSTED_DELEGATOR":
                roots.append(certificates[key])
            case "CKT_NSS_MUST_VERIFY_TRUST" | "CKT_NSS_NOT_TRUSTED":
                pass
            case other:
                sys.exit(f"unknown trust: {other}")
    for one in LEFT_OUT:
        found = [root for root in roots if hashlib.sha256(root["CKA_VALUE"]).hexdigest() == one["sha256"]]
        if not found:
            sys.exit(f"Mozilla no longer trusts {one['name']} either: take it out of LEFT_OUT")
        if label(found[0]) != one["name"]:
            sys.exit(f"{one['name']} is called {label(found[0])}: LEFT_OUT has a wrong name or a wrong hash")
        roots.remove(found[0])
    if len(roots) < 40:
        sys.exit(f"only {len(roots)} roots: the file has another form than before")

    out = [HEAD.format(version=version, count=len(roots))]
    for root in roots:
        out.append(f"\n# {label(root)}\n")
        # NSS takes a root without this line for one without a date.
        until = root.get("CKA_NSS_EMAIL_DISTRUST_AFTER", "CK_FALSE")
        if until != "CK_FALSE":
            text = until.decode("ascii") if isinstance(until, bytes) else ""
            if len(text) != 13 or not text[:12].isdigit() or text[12] != "Z":
                sys.exit("a date in another form than before")
            # What it made after that does not count.
            out.append(f"# until: 20{text}\n")
        body = base64.b64encode(root["CKA_VALUE"]).decode("ascii")
        out.append("-----BEGIN CERTIFICATE-----\n")
        out.extend(f"{body[at:at + 64]}\n" for at in range(0, len(body), 64))
        out.append("-----END CERTIFICATE-----\n")
    sys.stdout.write("".join(out))


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(*sys.argv[1:])
