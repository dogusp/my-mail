---
name: graph-mail
description: Microsoft Graph for mail in my-mail: sign-in, scopes, folders and messages delta, sending, attachments, batching, throttling, errors. Read before writing or changing any Graph call.
---

# Microsoft Graph: mail

The contract is Microsoft's documentation (https://learn.microsoft.com/graph/api/resources/mail-api-overview);
ARCHITECTURE §5 has the design. Check the documentation page of every endpoint you use.

## Sign-in
Authority `https://login.microsoftonline.com/common/oauth2/v2.0/`, authorisation code + PKCE,
public client, loopback redirect. Scopes: `openid profile offline_access User.Read Mail.ReadWrite
Mail.Send MailboxSettings.ReadWrite Calendars.ReadWrite`. Handle `AADSTS65001` (consent needed) and the admin-approval answer with
clear words for the user.

## Reading
`crates/graph` (`my-mail-graph`) does all of this; ARCHITECTURE §5 "How the Graph client is built"
has the reasons and the documentation pages behind them. `crates/sync` (`my-mail-sync`) decides what
to ask and when; "The sync engine" there has the intervals, the order and what each failure leads to.
- Folders: `GET /me/mailFolders/delta`, which covers the whole mailbox flattened (build the tree
  from `parentFolderId`; the top level's parent is `msgfolderroot`). Listing `/me/mailFolders`
  returns only the root's children. Well-known names (`msgfolderroot`, `inbox`, `drafts`,
  `sentitems`, `deleteditems`, `junkemail`, `archive`, … 17 in all) find system folders, never
  display names; a `404` means the mailbox has no such folder.
- Messages: `GET /me/mailFolders/{id}/messages/delta` with `$select` of the list fields and
  `$orderby=receivedDateTime desc` (the only order delta supports); follow `@odata.nextLink` to the
  end, even after an empty page, keep `@odata.deltaLink`. The first round is the whole folder; the
  only filter is `receivedDateTime ge|gt`, and with it delta returns **at most 5,000 messages**.
  `meetingMessageType` is not selectable on a message collection; `@odata.type`
  (`eventMessageRequest`) tells an invitation in the list.
- Send `Prefer: IdType="ImmutableId"` on message requests: ids then survive moves between folders.
  Folder ids never change anyway.
- An updated item comes "with at least the updated properties": never overwrite a stored field the
  answer left out. `@removed` (`reason` `deleted` or `changed`) is a removal from that folder.
- An expired or invalid delta link (`410 Gone`, `syncStateNotFound`, `resyncRequired`,
  `ErrorInvalidSyncStateData`) means a full resync of that folder, done without losing local
  state.
- Follow a `nextLink`/`deltaLink` only when it is under the Graph base address: the bearer token
  must never leave Microsoft Graph.
- Bodies on demand (`GET /me/messages/{id}?$select=body,...`), raw MIME at `/messages/{id}/$value`.
- `Prefer: outlook.body-content-type="text"` gives the body as text; without it Graph gives HTML, also
  of a plain-text mail (its `Content-Type` in `internetMessageHeaders`, only with `$select`, tells).
- Attachments: `GET /me/messages/{id}/attachments`, **always with `$select`** (else every file comes in
  base64); `contentId` as `microsoft.graph.fileAttachment/contentId`. Content at `.../{id}/$value`,
  streamed; `405` for a `referenceAttachment`, whose address v1.0 does not give. `hasAttachments` is
  `false` when all are inline. Save only under `Attachment::file_name()`.

## Meetings
- An invitation: `GET /me/messages/{id}?$expand=microsoft.graph.eventMessage/event`, no `$select`. Its
  `event` is the truth and what is answered; it is missing when the meeting left the calendar.
- `meetingMessageType` is spelled `meetingTenativelyAccepted` by Graph. `isOutOfDate`: a newer
  invitation replaced this one.
- Answer: `POST /me/events/{id}/accept|tentativelyAccept|decline` (`202`), `{comment, sendResponse,
  proposedNewTime}`; a proposed time only with the last two, only when `allowNewTimeProposals`, and only
  with `sendResponse: true` (else `400`). Never repeat one in doubt: it sends a mail.
- `DELETE /me/events/{id}` on a meeting the user organises sends everybody a cancellation:
  `remove_event` takes the event and refuses it.
- `GET /me/calendarView?startDateTime=…&endDateTime=…`: occurrences are already worked out; the page
  is 10 unless `$top` says more; times are UTC unless `Prefer: outlook.timezone`; `createdDateTime` and
  `lastModifiedDateTime` cannot be selected. An all-day event is midnight to midnight: dates.

## Writing
ARCHITECTURE §5 "How the Graph client writes" has the reasons.
- **Every `POST` says whether it may be repeated** (`Repeat::Harmless` or `Repeat::Never`). `Never`
  (send, copy, create, a file in one request): only `429`, `509` and `401` are sent again; a lost
  answer, `408` or any other `5xx` is `OutcomeUnknown`, and the caller looks (`settle_send`, `find_draft`,
  `attachments`) before doing it again.
- Changes: `PATCH /me/messages/{id}` (isRead, flag, categories, importance,
  inferenceClassification); a due date needs a start date too. Delete = `POST .../move` to
  `deleteditems`; for good = `delete_message_forever` and `delete_folder_forever`, one at a time, only right
  after a look, through the folders it was seen in: `permanentDelete` for a message, a plain `DELETE` for an empty
  folder, so late mail stays recoverable (`deletion.rs`). Junk and not
  junk are moves to `junkemail` and `inbox`: never `reportMessage`, which tells Microsoft.
- Many messages: `act`, 20 per `POST /$batch`. The outer `200` says nothing: every part has its own
  status and `Retry-After`. There is no "mark all as read" call: list the unread and `PATCH`.
- Drafts: `POST /me/messages` (with our key property) then `PATCH`; answers from `createReply`,
  `createReplyAll`, `createForward`; send with `POST /me/messages/{id}/send` (`202`, empty body,
  `Content-Length: 0`). The immutable id stays: `isDraft` tells whether it was sent.
- Attachments under 3 MB in one `POST`; to 150 MB through `.../attachments/createUploadSession`.
  Its `uploadUrl` is a secret on another server: never send our token there, log it or store it.

## Limits and errors
- `429`/`503`: wait `Retry-After` (never less), retry with backoff and jitter; keep at most 4
  requests in flight per mailbox (Outlook's documented limit), and pause the whole mailbox while
  one answer says to wait. A wait longer than a minute is reported (`ErrorKind::Throttled` with the
  wait), not sat through.
- `401`: reject the token, refresh once, send once more; a second `401` asks the user to sign in
  again.
- Map Graph error codes to typed errors in the client crate, codes before statuses; never show raw
  JSON or Microsoft's `message` (it can quote an address), only the codes, the request id and the
  date.
