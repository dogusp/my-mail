# my-mail: user guide

my-mail is a mail program for Linux. It works with Microsoft 365 accounts (work or school) and with
personal Microsoft accounts (Outlook.com, Hotmail, Live).

> **my-mail is not released yet.** It has not been tried with real Microsoft accounts so far. Do not
> use it for mail you cannot afford to lose. This guide says what the program is built to do.

## Contents

1. [Installing](#installing)
2. [Adding an account](#adding-an-account)
3. [The window](#the-window)
4. [Reading](#reading)
5. [Doing things with messages](#doing-things-with-messages)
6. [Folders](#folders)
7. [Search](#search)
8. [Writing](#writing)
9. [Sending, undo and the Outbox](#sending-undo-and-the-outbox)
10. [Automatic replies](#automatic-replies)
11. [Agenda and meetings](#agenda-and-meetings)
12. [Notifications](#notifications)
13. [Settings](#settings)
14. [Keyboard shortcuts](#keyboard-shortcuts)
15. [Privacy](#privacy)
16. [When something fails](#when-something-fails)
17. [What my-mail does not do yet](#what-my-mail-does-not-do-yet)

## Installing

There is no ready package yet. When my-mail is released, its packages will be on the project's GitHub release page. Until then
you can build it yourself: see [the README](../README.md#building-it).

my-mail needs a **keyring**: the program that keeps your sign-ins safe. GNOME Keyring, KWallet and
KeePassXC (with Secret Service turned on) all work. Most desktops already have one.

## Adding an account

1. Press **Add a Microsoft account**. Later accounts are added in Settings → Accounts.
2. Your browser opens Microsoft's sign-in page. Sign in there. my-mail never sees your password.
3. When the page says that you can close it, go back to my-mail.

You can add several accounts. **All inboxes** shows their Inboxes together.

The first time, my-mail gets the list of all your mail. In a large mailbox this takes a while. You can
read what is already there meanwhile.

### When your organisation has to approve my-mail

Some organisations let only an administrator allow a new app. my-mail then says "Your organisation needs
to approve my-mail first". Nothing is wrong with your account.

- Press **Copy message** and send the text to your IT team. It has the app's ID, which they need.
- When they have approved it, press **Try again**.
- If your IT team has registered an app of its own, enter its client ID and tenant ID on the same page
  and press **Sign in with these**.

For the IT team: my-mail signs in as the user, with *delegated* permissions of Microsoft Graph. It has no
client secret. It asks for these:

| Permission | What it is for |
| --- | --- |
| `Mail.ReadWrite` | Read, change, move and delete the user's mail |
| `Mail.Send` | Send mail as the user |
| `MailboxSettings.ReadWrite` | Automatic replies and categories |
| `Calendars.ReadWrite` | Show the agenda and answer invitations |
| `User.Read` | The user's name and addresses |
| `offline_access`, `openid`, `profile` | Stay signed in |

"Your organisation's rules don't allow signing in from here" is something else. It is a rule about devices
or networks. Only your IT team can change it; the code on the page helps them.

### Removing an account

Settings → Accounts → the menu of the account → **Remove from my-mail**, or press `Delete` on it.

This removes the account from this computer only. Your mail stays at Microsoft. **Undo** is there as long as
the message at the bottom shows. my-mail asks first when something would be lost, such as mail that was
not sent yet.

## The window

- **Left:** your folders. Favourites are on top. The Mail and Calendar buttons are at the
  bottom.
- **Middle:** the list of messages.
- **Right:** the message you read.
- **Top:** the search box. At its right are the button for the reading pane and the main menu (the three
  lines, `F10`): sync now, the command palette, automatic replies, Settings, the keyboard shortcuts and
  what my-mail is.
- **Bottom:** the status bar. It says whether your mail is up to date.

Drag the lines between the parts to make them wider or narrower. `Ctrl+B` hides and shows the folders.

**Without the reading pane.** `Ctrl+Shift+B`, or its button at the top, hides the part at the right, and the
list has all the room. The arrows then only choose a message: nothing is opened, and nothing counts as read.
A click or `Enter` opens it in the list's place. The arrow at the top left of the message, `Esc` or
`Alt+Left` goes back to the list. A double click opens it in its own window and leaves the list where it is.

**In a narrow window** (less than 740 pixels wide; 500 is the least) there is one part at a time: the list, or the message
you opened. The folders open over the list with `Ctrl+B`. The settings show the list of their pages first, and then the page.
`Esc`, `Alt+Left` or the arrow at the top go one step back, to where you came from. With large text the search is a magnifier.

my-mail ends when you close its last window. It does not go on in the background, so there are no
notifications while it is closed.

### The list

- **Conversations:** a message and its answers are one row. Press `Right` to open it, `Left` to close it.
- **Focused and Other:** Microsoft sorts what it thinks is important into Focused. The rest is one
  press away, in Other. You can turn this off for each account in Settings → Mail.
- **Filters** over the list: All, Unread, Flagged, To me, Has files.
- **Sort and view:** sort by date, sender or subject. Turn conversations and previews on or off. Choose
  between Comfortable and Compact rows.

## Reading

Click a message, or go to it with the arrow keys. A double click or `Ctrl+O` opens it in its own window.

A message counts as read when you open it. Settings → Mail can change this to "After 3 seconds" or
"Only when I mark it".

**Long conversations.** From ten messages on, my-mail shows the unread ones and the last ones. The others
are behind one line, for example "Show 29 more messages". **Oldest first** turns the order round.

**Pictures.** Pictures from the internet are blocked, because loading one tells the sender that you read the
message, and when. The bar over the message has two choices:

- **Show once** shows them this time.
- **Always for…** always shows those of this sender. Settings → Mail → Allowed senders has the list.

**Links.** Point at a link to see its real address in the status bar. When the words of a link name another
place than the one it goes to, my-mail says so and does not open it until you press **Open anyway**.

**A name that does not match.** "This name doesn't match the sender's address" is a warning: somebody may be
pretending to be someone else.

**Attachments.** Click one to open it in its usual program. The button on it saves it. With more than three
there is **Save all**. my-mail never opens programs and scripts; it only saves them. Changes you make in an
opened attachment are not kept: save the file first.

**Without a connection** you can read what is on this computer. my-mail keeps the text and files of the last
3 months, and you can change that in Settings → Mail. It fetches them bit by bit. The list always has all
messages. The text of an older one comes from Microsoft when you open it.

## Doing things with messages

Use the buttons over the message, the right mouse button, the keyboard, or the **command palette**
(`Ctrl+K`). In the palette you type what you want: "archive", "dark", or the name of a folder.

To select several messages, hold `Shift` or `Ctrl` while you click, or press **Select messages** over the list.
`Ctrl+A` selects all.

| Action | What happens |
| --- | --- |
| Archive | The message goes to the Archive folder. |
| Delete | It goes to Deleted Items. |
| Delete permanently | It is gone for good. my-mail asks first. This cannot be undone. |
| Move | It goes to a folder you choose. You can also drag it there. |
| Flag | It is marked, with a date if you want. **Flagged** under Favourites has all of them. |
| Categories | It gets a coloured label. Outlook shows the same labels. |
| Snooze | It goes away and comes back later. See below. |
| Mark as junk | It goes to Junk Email. Links and pictures are off there. |
| Move to Focused, Move to Other | It changes the tab. **Always for this sender** does the same with new mail. |

**Undo.** `Ctrl+Z` takes back the last action. Press it again for the one before, up to 20. Only permanent
deletion cannot be taken back. An account can be brought back only while its message shows.

What you do shows at once and goes to Microsoft right after. Without a connection it waits and goes later.

### Snooze

Snooze (`Ctrl+H`) takes a message out of the Inbox until a time you choose. Then it comes back on top, as
unread.

- **my-mail has to be running** to bring it back. If it is closed at that time, the message comes back the
  next time my-mail starts.
- Until then the message is in a folder called **Snoozed**. You see it in Outlook too.
- Only the computer where you snoozed it knows the time. my-mail on another computer does not bring it
  back.
- **Unsnooze** brings it back now.

## Folders

Right-click a folder to make a new one inside it, rename it, delete it, mark everything in it as read, empty
it, or add it to Favourites. Folders that every mailbox has, such as Inbox, keep their names and cannot be
deleted.

## Search

Press `Ctrl+E` and type. Results come while you type, from all accounts and folders.

my-mail searches the mail on this computer first. The end of the list says how far back that goes.
**Search on the server** also asks Microsoft, which knows all your mail.

The buttons over the results narrow them down: From, Date, Folder, Unread, Flagged, Has files. `Esc` closes the
search.

You can also type the filters:

| Type | To find |
| --- | --- |
| `budget` | "budget", and words that begin with it, such as "budgets" |
| `"site plan"` | exactly these words, in this order |
| `-draft` | messages without this word. A `-` works before a filter too. |
| `from:mara` | mail from Mara. An address works too. |
| `to:sam`, `cc:sam` | mail to Sam |
| `subject:offer` | the word in the subject |
| `has:attachment` | mail with files |
| `attachment:plan` | mail with a file of this name |
| `is:unread`, `is:read`, `is:flagged` | what the names say |
| `in:projects` | mail in this folder |
| `account:sam@example.com` | mail in this account |
| `category:travel` | mail with this category |
| `before:2026-12-01`, `after:2026-12-01`, `on:2026-12-01` | mail from before, after or on this day |
| `larger:5mb`, `smaller:100kb` | mail by its size |

Dates can be words too: `on:yesterday`, `after:last week`, `on:last 7 days`, `before:7d`, `on:december`.

Everything you type has to be true: `from:mara budget is:unread` finds unread mail from Mara about the budget.
Capital letters and accents do not matter.

## Writing

- **New mail** (`Ctrl+N`) and **Forward** open a window of their own.
- **Reply** and **Reply all** open over the message you answer. **Open in its own window** moves the answer
  out.

**People.** Type a name or an address. my-mail suggests people from the mail on this computer.

**Text.** You can use bold, italic, underline, lists, quotes, links, pictures and ten colours. Pasted text
keeps its form but loses its fonts and colours. `Ctrl+Shift+V` pastes only the words.

**Files.** Press **Attach**, or drop files on the window. One file can be at most 150 MB. Your mailbox may
allow less.

**Spelling.** Words that my-mail does not know get a wavy line. Right-click one for suggestions, or to add it to
the dictionary. The dictionaries are those installed on your computer (their packages are usually called
"hunspell"). Settings → Writing has the languages. Your text is not sent anywhere for this.

**Drafts.** my-mail saves while you write, on this computer and at Microsoft. You can go on in Outlook on
another device. Closing the window keeps the draft. **Discard draft** throws it away, and has Undo.
A draft marked **On this computer**, in Drafts or among search results, has not reached Microsoft yet, for example
because you are offline. You can open it and delete it like the others.

If the draft was changed on another device too, a bar says so. You choose which one to keep.

**Signatures** are in Settings → Writing. For each account you choose one for new messages and one for replies
and forwards. In a new mail you can change it beside your address. Signatures stay on this computer; those
you made in Outlook are not taken over.

## Sending, undo and the Outbox

Press **Send** or `Ctrl+Enter`.

my-mail asks first when the subject is empty, or when your text speaks of a file and there is none.

**Undo send.** After Send, the message waits 10 seconds. Press **Undo** or `Ctrl+Z` in that time and it
opens again. Settings → Writing changes the time: off, 5, 10, 20 or 30 seconds. If you close my-mail in that time,
the message is sent right away.

**The Outbox** is under Favourites while a message waits there.

- **Goes by itself:** messages that wait for the connection or for a file. You need to do nothing. They wait
  through a restart too, but they go only while my-mail runs.
- **Needs you:** messages that could not be sent. Open one to see why, and what you can do.

"my-mail isn't sure this was sent" means that the connection broke while Microsoft was taking the message.
Look in Sent Items first. my-mail never sends such a message a second time by itself.

## Automatic replies

Settings → Automatic replies. They answer for you while you are away. Microsoft sends them, so they
work while my-mail is closed.

1. Choose **On**, or **Between two dates**.
2. Write the text. A work account has one for your organisation and one for everyone else.
3. Choose who else gets a reply: anyone, only your contacts, or nobody.
4. Press **Turn on**.

This page has a button to save, because other people read what you write there. A bar over the message list
reminds you while the replies are on. You need a connection to change them.

## Agenda and meetings

`Ctrl+2` shows your agenda: today and the next 7 days, from all your accounts. `Ctrl+1` goes back to
your mail.

You can only look at it. New meetings are made in Outlook; **Open in Outlook on the web** takes you there.

The card under the folders shows your **next meeting**. **Join** appears 15 minutes before the start. It is there
for Microsoft Teams, Zoom, Google Meet, Webex and GoTo Meeting. For others, use the link in the invitation.

**Invitations.** A message with an invitation has Accept, Maybe and Decline, and says whether you are free
then. Your answer goes out after 10 seconds, so you can undo it.

**Propose a new time** asks the organiser for another one. Choose a day and a time: my-mail says whether you are
free then, and the meeting stays as long as it is. It goes with a Maybe, which keeps the meeting in your
calendar, or with a Decline, which takes it out. You can add a note. The button is not there when the organiser does not
allow it, for meetings that repeat or last whole days, and for personal accounts, as in Outlook.

When somebody proposes another time for your own meeting, the message shows it. To take it, move the meeting in
Outlook.

## Notifications

my-mail tells you about new mail in the Inbox, and about mail that could not be sent. With Focused and
Other on, only Focused mail is told of. You see nothing for the list you are looking at.

Where your desktop shows buttons, you can archive a message or mark it as read from the notification.

Settings → Notifications turns them off, or shows less: only the sender, or only that there is new mail.

## Settings

Open them with `Ctrl+,`. Changes apply at once.

| Page | What is there |
| --- | --- |
| Accounts | Add, order, sign in again, remove |
| Appearance | Light or dark, accent colour, density, text size (90 to 150 %), motion, the desktop's title bar |
| Mail | Conversations, previews, when a message is read, what opens next, Focused and Other, allowed senders, how long text and files are kept, free up space, mail links |
| Writing | Signatures, undo send, spelling |
| Automatic replies | See above |
| Notifications | New mail, what is shown, the next meeting card |
| Keyboard | All shortcuts. They cannot be changed. |
| About | Version, details for a report, licences |

**Mail links.** A click on a mail address on a web page can open my-mail. Your desktop decides that.
Settings → Mail → **Show me how** has the steps.

## Keyboard shortcuts

`?` shows them in my-mail. Every command, also those without a key, is in the command palette (`Ctrl+K`).

<!-- The tables between the two marks are checked against the code by crates/core/tests/guide.rs. -->
<!-- shortcuts: start -->

**Messages**

| Action | Keys |
| --- | --- |
| Archive | `Backspace` |
| Delete | `Delete` |
| Delete permanently… | `Shift+Delete` |
| Move to… | `Ctrl+Shift+V` |
| Snooze… | `Ctrl+H` |
| Flag | `Insert` |
| Mark as read | `Ctrl+Q` |
| Mark as unread | `Ctrl+U` |
| Undo | `Ctrl+Z` |
| Open in its own window | `Ctrl+O` |

**Writing**

| Action | Keys |
| --- | --- |
| New mail | `Ctrl+N`, `Ctrl+Shift+M` |
| Reply | `Ctrl+R` |
| Reply all | `Ctrl+Shift+R` |
| Forward | `Ctrl+F` |

**Go to**

| Action | Keys |
| --- | --- |
| Search | `Ctrl+E`, `F3` |
| Go to Inbox | `Ctrl+Shift+I` |
| Go to folder… | `Ctrl+Y` |
| Next message | `Ctrl+.` |
| Previous message | `Ctrl+Shift+.` |
| Focused or Other | `Ctrl+Tab` |
| Other or Focused | `Ctrl+Shift+Tab` |
| Next pane | `F6` |
| Previous pane | `Shift+F6` |
| Mail | `Ctrl+1` |
| Calendar | `Ctrl+2` |

**Folders**

| Action | Keys |
| --- | --- |
| New folder | `Ctrl+Shift+E` |
| Rename folder | `F2` |

**Window**

| Action | Keys |
| --- | --- |
| Command palette | `Ctrl+K`, `Ctrl+Shift+P` |
| Folder list | `Ctrl+B` |
| Reading pane | `Ctrl+Shift+B` |
| Main menu | `F10` |
| Sync now | `F9`, `F5` |
| Zoom in | `Ctrl++`, `Ctrl+=` |
| Zoom out | `Ctrl+-` |
| Actual size | `Ctrl+0` |
| Settings | `Ctrl+,` |
| Keyboard shortcuts | `?`, `Ctrl+?`, `F1` |

<!-- shortcuts: end -->

**In the message list**

| Action | Keys |
| --- | --- |
| Move | `Up`, `Down`, `Page Up`, `Page Down`, `Home`, `End` |
| Select more | `Shift+Up`, `Shift+Down` |
| Select or leave out this one | `Ctrl+Space` |
| Select all | `Ctrl+A` |
| Open or close a conversation | `Right`, `Left` |
| Go to the message | `Enter` |
| Scroll the message | `Space`, `Shift+Space` |
| Menu | `Menu`, `Shift+F10` |

**In the folder list**

| Action | Keys |
| --- | --- |
| Open the folder | `Enter` |
| Delete the folder | `Delete` |
| Move an account or a favourite | `Alt+Up`, `Alt+Down` |

**While writing**

| Action | Keys |
| --- | --- |
| Send | `Ctrl+Enter`, `Alt+S` |
| Save the draft now | `Ctrl+S` |
| Close and keep the draft | `Ctrl+W` |
| Discard the draft | `Ctrl+Shift+D` |
| Attach a file | `Ctrl+Shift+A` |
| Show Cc, show Bcc | `Ctrl+Shift+C`, `Ctrl+Shift+B` |
| Bold, italic, underline | `Ctrl+B`, `Ctrl+I`, `Ctrl+U` |
| Link | `Ctrl+K` |
| Bulleted list | `Ctrl+Shift+L`, `Ctrl+Shift+8` |
| Numbered list | `Ctrl+Shift+7` |
| Quote | `Ctrl+Shift+9` |
| Clear formatting | `Ctrl+\` |
| Paste without formatting | `Ctrl+Shift+V` |
| Undo, redo | `Ctrl+Z`; `Ctrl+Shift+Z`, `Ctrl+Y` |
| Command palette | `Ctrl+Shift+P` |

A message in its own window closes with `Ctrl+W` or `Esc`.

## Privacy

There is no server of ours. my-mail sends no statistics and no crash reports, and has no ads.

**What goes over the network**

| To | What |
| --- | --- |
| Microsoft | Your sign-in, and everything about your mail, calendar and automatic replies |
| The server of a picture | A request for the picture, only when you allowed it. That server sees your internet address and the time. |

A link you click opens in your browser, not in my-mail.

**What is on this computer**

| What | Where | In the Flatpak, under `~/.var/app/io.github.dogusp.my-mail/` |
| --- | --- | --- |
| Mail, drafts, signatures, agenda, recent searches, words you added | `~/.local/share/my-mail/` | `data/my-mail/` |
| Settings | `~/.config/my-mail/` | `config/my-mail/` |
| Attachments you opened, for at most a day or until the next start | `~/.cache/my-mail/` | `cache/my-mail/` |
| Whether my-mail ended well, and which drafts were open | `~/.local/state/my-mail/` | `.local/state/my-mail/` |
| Your sign-in | your keyring | your keyring |

The mail on this computer is **not encrypted** by my-mail. Other users of the computer cannot read it, but
somebody who takes the disk can. If that matters to you, encrypt your disk.

**What a message can do.** Very little. my-mail cleans every message before it shows it. Scripts never run.
Nothing is loaded and no file is opened by itself.

## When something fails

| What you see | What to do |
| --- | --- |
| "Offline" | Nothing. Your changes are kept and go out when you are connected again. |
| "… needs you to sign in again" | Press **Sign in**. This happens after a new password, for example. |
| "Unlock your system's keyring…" | Unlock it in the window your desktop shows. |
| "my-mail needs a keyring" | Install or start GNOME Keyring, KWallet or KeePassXC, then try again. |
| "Microsoft is slow to answer" | Wait. my-mail tries again by itself. |
| "Couldn't open your browser" | Copy the link and open it in a browser on this computer. |
| "Couldn't load this message" | Press **Try again**. **Details** has the technical words. |
| "Couldn't save mail on this computer: the disk may be full" | Make room. Settings → Mail → **Free up space** removes texts and files that Microsoft also has. |
| A message stays in the Outbox | Open it. It says why, and what you can do. |
| my-mail stopped by itself | Start it again. Drafts that were open come back. |

**Reporting a problem.** Settings → About → **Copy details** copies the version, the desktop and the last crash;
nothing about your mail. Then press **Open** beside "Report a problem". Reports are public: do not write
names, addresses or texts from your mail in them.

## What my-mail does not do yet

- Gmail, IMAP and other accounts.
- Making or changing meetings, and contacts.
- Encrypted or signed mail, rules, and importing mail.
- Shared mailboxes.
- Printing.
