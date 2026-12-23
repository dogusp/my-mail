#!/bin/sh
# Fills the corpus with a few answers of each kind; every address and text is made up.
set -eu
cd "$(dirname "$0")"
mkdir -p corpus/response corpus/session corpus/bodystructure corpus/mutf7 corpus/list_name
printf '* OK [CAPABILITY IMAP4rev1 IDLE] hi\r\n* LIST (\\HasNoChildren) "/" {5}\r\nIn\r\nb\r\nA1 OK done\r\n' > corpus/response/list
printf '* 1 FETCH (UID 1 FLAGS (\\Seen) MODSEQ (5) RFC822.SIZE 9 BODY[HEADER.FIELDS (DATE)] {2}\r\n\r\n BODYSTRUCTURE ("TEXT" "PLAIN" ("CHARSET" "utf-8") NIL NIL "7BIT" 18 1 NIL NIL NIL NIL))\r\n' > corpus/response/fetch
printf '* ESEARCH (TAG "A1") UID ALL 1:3,9\r\n* VANISHED (EARLIER) 1:4\r\n* OK [COPYUID 7 1:2 3:4] x\r\n* STATUS "a" (MESSAGES 1)\r\n' > corpus/response/numbers
for name in list fetch numbers; do
    cp "corpus/response/$name" "corpus/session/$name"
done
printf '(("TEXT" "PLAIN" NIL NIL NIL "7BIT" 1 1)("MESSAGE" "RFC822" NIL NIL NIL "7BIT" 9 (NIL NIL NIL NIL NIL NIL NIL NIL NIL NIL) ("TEXT" "HTML" NIL NIL NIL "BASE64" 4 1) 2) "MIXED" ("BOUNDARY" "b") NIL NIL)' > corpus/bodystructure/mixed
printf 'Entw&APw-rfe &- &2D3cSA-' > corpus/mutf7/names
printf 'Entw&APw-rfe' > corpus/list_name/drafts
