#!/usr/bin/env python3
"""Writes charsets.txt: the letters of the bytes 80 to FF in every ISO-8859 and Windows page, as Python knows them.

    python3 crates/ical/tests/oracle/charsets.py > crates/ical/tests/oracle/charsets.txt

A byte a page has no letter for is "-", and so are the control characters (80 to 9F of ISO-8859): what stands there
in a real file is a letter of the Windows page. KOI8-U is left out: the web's standard, which my-mail follows, reads two of
its box signs as the Belarusian letter.
"""

PAGES = [f"ISO-8859-{number}" for number in range(1, 17) if number != 12]
PAGES += [f"windows-{number}" for number in range(1250, 1259)] + ["windows-874", "KOI8-R"]

for page in PAGES:
    codec = page.replace("windows-", "cp")
    letters = []
    for byte in range(0x80, 0x100):
        try:
            letter = bytes([byte]).decode(codec)
        except UnicodeDecodeError:
            letter = ""
        letters.append("-" if not letter or ord(letter) < 0xA0 else f"{ord(letter):04X}")
    print(page, *letters)
