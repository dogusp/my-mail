---
name: graph-mail
description: Microsoft Graph for mail in my-mail: sign-in, scopes, folders and messages delta, sending, attachments, batching, throttling, errors. Read before writing or changing any Graph call.
---

# Microsoft Graph: mail

The contract is Microsoft's documentation (https://learn.microsoft.com/graph/api/resources/mail-api-overview);
ARCHITECTURE §5 has the design. Check the documentation page of every endpoint you use.

## Sign-in
Authority `https://login.microsoftonline.com/common/oauth2/v2.0/`, authorisation code + PKCE,
public client, loopback redirect. Scopes: `offline_access User.Read Mail.ReadWrite Mail.Send
MailboxSettings.ReadWrite`. Handle `AADSTS65001` (consent needed) and the admin-approval answer with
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
- `Prefer: outlook.body-content-type="html"` (or `"text"`) picks the body type.

## Writing
- Changes: `PATCH /me/messages/{id}` (isRead, flag, categories), `POST .../move`, delete = move to
  `deleteditems` unless already there.
- Group up to 20 requests in `POST /$batch`.
- Drafts: `POST /me/messages` then `PATCH`; send with `POST /me/messages/{id}/send`.
- Attachments under 3 MB inline; larger through `.../attachments/createUploadSession`.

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
