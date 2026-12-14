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
- Folders: `GET /me/mailFolders/delta`; well-known names (`inbox`, `drafts`, `sentitems`,
  `deleteditems`, `junkemail`, `archive`) to find system folders, never display names.
- Messages: `GET /me/mailFolders/{id}/messages/delta` with `$select` of the list fields; follow
  `@odata.nextLink` to the end, keep `@odata.deltaLink`. An expired or invalid delta link means a
  full resync of that folder, done without losing local state.
- Bodies on demand (`GET /me/messages/{id}?$select=body,...`), raw MIME at `/messages/{id}/$value`.
- `Prefer: outlook.body-content-type="html"` (or `"text"`) picks the body type.

## Writing
- Changes: `PATCH /me/messages/{id}` (isRead, flag, categories), `POST .../move`, delete = move to
  `deleteditems` unless already there.
- Group up to 20 requests in `POST /$batch`.
- Drafts: `POST /me/messages` then `PATCH`; send with `POST /me/messages/{id}/send`.
- Attachments under 3 MB inline; larger through `.../attachments/createUploadSession`.

## Limits and errors
- `429`/`503`: wait `Retry-After`, retry with backoff and jitter; keep at most 4 requests in
  flight per mailbox.
- `401`: refresh the token once, then ask the user to sign in again.
- Map Graph error codes to typed errors in the client crate; never show raw JSON to the user.
