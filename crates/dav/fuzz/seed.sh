#!/usr/bin/env bash
# Writes the first files of the corpus: one of each kind, made up.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p corpus/answer
seed() { printf '%s' "$2" > "corpus/answer/$1"; }
seed calendars 'l<multistatus xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><response><href>/dav/work/</href><propstat><prop><displayname>Work</displayname><resourcetype><collection/><C:calendar/></resourcetype><current-user-privilege-set><privilege><all/></privilege></current-user-privilege-set><sync-token>x</sync-token><calendar-color xmlns="http://apple.com/ns/ical/">#FF2968FF</calendar-color></prop><status>HTTP/1.1 200 OK</status></propstat></response></multistatus>'
seed books 'l<d:multistatus xmlns:d="DAV:" xmlns:a="urn:ietf:params:xml:ns:carddav"><d:response><d:href>/dav/people/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/><a:addressbook/></d:resourcetype><a:supported-address-data><a:address-data-type content-type="text/vcard" version="4.0"/></a:supported-address-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>'
seed events 'l<multistatus xmlns="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><response><href>https://dav.example.org/dav/work/a%40b.ics</href><propstat><prop><getetag>"1"</getetag><C:calendar-data><![CDATA[BEGIN:VCALENDAR]]></C:calendar-data></prop><status>HTTP/1.1 200 OK</status></propstat></response><response><href>/dav/work/gone.ics</href><status>HTTP/1.1 404 Not Found</status></response><sync-token>y</sync-token></multistatus>'
seed refusal 'r<error xmlns="DAV:"><need-privileges><resource><href>/dav/</href></resource></need-privileges></error>'
seed conflict 'c<error xmlns="DAV:"><C:no-uid-conflict xmlns:C="urn:ietf:params:xml:ns:caldav"><href>/other.ics</href></C:no-uid-conflict></error>'
seed busy 'b<C:schedule-response xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:D="DAV:"><C:response><C:recipient><D:href>mailto:ben@example.com</D:href></C:recipient><C:request-status>2.0;Success</C:request-status><C:calendar-data>BEGIN:VCALENDAR&#13;
BEGIN:VFREEBUSY&#13;
FREEBUSY:20261215T090000Z/PT1H&#13;
END:VFREEBUSY&#13;
END:VCALENDAR</C:calendar-data></C:response></C:schedule-response>'
seed basic 'wBasic realm="a, b", Digest realm="x", nonce="1", qop="auth", algorithm=MD5'
seed digest 'wDigest realm="x\"y", nonce="1", opaque="o", qop="auth-int, auth", algorithm=SHA-256-sess, userhash=true'
