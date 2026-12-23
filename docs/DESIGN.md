# Design

How my-mail looks and behaves. The owner approved **design D** on 2026-12-15: the main screen (dark
and light), the writing window, and first start with sign-in (including the admin-consent case and the
organisation's own app registration). This file turns those drawings into rules that `qml-ui` builds
from. Every value here belongs in `app/qml/Theme.qml` and nowhere else.

**The owner's rule for the look (2026-12-15):** a screen is drawn on the design canvas and approved by
the owner before any interface code is written for it. Anything below marked **(to be drawn)** is
decided in words only. It gets drawn and approved before it is built. The approved drawings can be
built now, except for the small changes listed in §3.1 ("Changes to the approved drawing").

The visual language comes from the owner's my-kde theme: a graphite palette, Ubuntu Sans, Ubuntu's
accent colours and thin stroke icons. my-mail shares no code with my-kde. The values it uses are
restated here, and the few places where it differs are called out.

---

## 1. Principles

1. **Linux only, the same on every desktop.** The app draws everything: controls, the title bar and
   the window buttons. Fonts and icons are bundled. The only things taken from the desktop come
   through freedesktop portals: the light/dark preference, the accent colour (when the user picks
   "System"), reduced motion and higher contrast.
2. **Familiar to people leaving Outlook.** Three panes (folders, list, reading). Outlook's words
   (Inbox, Focused, Other, Archive, Junk Email) and Outlook's shortcuts (`Ctrl+E` search,
   `Ctrl+R` reply, `Ctrl+Shift+R` reply all, `Ctrl+F` forward, `Ctrl+Enter` send, `Backspace` archive,
   `Insert` flag, `Ctrl+Q`/`Ctrl+U` read/unread). Where Outlook and the Linux convention collide, the
   choice is written in §4.
3. **Keyboard first.** Every action can be reached from the keyboard. The frequent ones have direct
   keys and everything else is in the command palette. Focus is always visible.
4. **Fewest steps, nothing lost.** Actions take effect at once and offer **Undo** instead of
   asking first. Confirmation dialogs are only for things that cannot be undone (deleting
   permanently, removing an account with unsent mail). Drafts are saved all the time, and closing a
   window never loses anything.
5. **Calm and flat.** Surfaces are separated by tone and 1 px borders. No gradients, no decorative
   shadows, no looping animations, one accent colour. Colour carries state (unread, selected,
   flagged), never decoration.
6. **Mail is untrusted.** Nothing in a message loads or runs on its own. The interface always says
   what was blocked and gives a one-click way to allow it.

---

## 2. Tokens

Everything below is a `Theme` property. Views never write a colour, size, radius, font or duration
inline.

### 2.1 Colours by role

Hex values for the default accent (blue). The neutral colours are my-kde's graphite palette (dark
`colors`, light `variants.light.colors`). The accent-derived rows are computed by the rule in §2.3.

| Token | Dark | Light | Used for |
| --- | --- | --- | --- |
| `window` | `#14171c` | `#e1e4ea` | the window: header, folder pane, reading pane, status bar, writing window (my-kde `bg1`) |
| `pane` | `#1a1e24` | `#e9ecf0` | message list, cards, search field, invitation card (my-kde `bg2`) |
| `raised` | `#232830` | `#e9ecf0` | menus, popups, tooltips, toasts, the command palette (dark `bg3`, light `bg2`: a raised surface is never darker than what is under it) |
| `border` | `#2c323b` | `#c5ccd6` | separators, outlines of cards, chips, fields and secondary buttons |
| `borderStrong` | `#4a5361` | `#a3adba` | outline of everything that floats: menus, popups, toasts, and dialogs (which are `pane` filled, §3.9); field outlines in higher contrast mode |
| `text` | `#e6e9ef` | `#232831` | primary text, titles, sender and subject |
| `textSoft` | `#c9cfd8` | `#3a414c` | body text, toolbar labels, secondary text **on a selected row** |
| `muted` | `#9aa3b2` | `#565d6a` | metadata: times, previews, counts, labels, placeholders, idle icons |
| `faint` | `#6b7381` | `#7d8592` | **disabled** text and icons, and purely decorative marks (the drag grip in Settings → Accounts). It never carries information (fails 4.5:1) |
| `accent` | `#62a9ef` | `#005db9` | primary buttons, unread dot and counts, links, focus ring, progress, active tab underline |
| `accentOn` | `#0d0f12` | `#ffffff` | text and icons on `accent` (my-kde dark `bg0` / white) |
| `accentHover` | `#89bef3` | `#004990` | links and text buttons under the pointer (links also get an underline); the **fill** of a primary button under the pointer (as drawn) |
| `link` | = `accent` | = `accent` | links in our own interface and in message bodies |
| `selection` | `#203f5f` | `#bfd2e6` | the selected row, folder, chip and switch segment; the invitation's month strip |
| `selectionInactive` | `#262e3a` | `#d6dce4` | selection while the window is not active; recipient chips; the remote-pictures bar; progress track |
| `avatar` | `#262e3a` | `#d9dfe7` | the circle behind initials (light differs from my-kde's `selection_inactive`, see §2.2) |
| `paper` | `#ffffff` | `#ffffff` | the sheet under a message that brings its own colours (M3) |
| `paperText` | `#232831` | `#232831` | the text on `paper` that has no colour of its own: the light theme's `text`, in both themes |
| `paperLink` | `#005db9` | `#005db9` | the same for links: the light theme's `link` |
| `paperSelection` | `#bfd2e6` | `#bfd2e6` | the bands of the words that were searched for (§3.16) on `paper`: the light theme's `selection` |
| `hover` | `rgba(230,233,239,0.07)` | `rgba(35,40,49,0.06)` | overlay under the pointer: `text` at 7 % (dark) and 6 % (light), as drawn |
| `press` | `rgba(230,233,239,0.11)` | `rgba(35,40,49,0.10)` | overlay while pressed or while the control's menu is open |
| `focusRing` | = `accent` | = `accent` | 2 px keyboard focus ring |
| `positive` | `#36c888` | `#146c43` | "You are free then", the synced dot, the lock on first start (light differs from my-kde, see §2.2) |
| `warning` | `#feca6e` | `#84550b` | flag, conflict, offline dot, sign-in warning and lock circles; as **text** only for the account warning line in Settings → Accounts (dark is my-kde `neutral`; light is `neutral` `#8f5c0c` darkened 8 % toward black so it reads as text, §2.2) |
| `negative` | `#f15e5f` | `#a11620` | errors, high importance, failed sending, invalid recipient, destructive menu items ("Remove from my-mail") |
| `negativeHover` | `#f47b7c` | `#a11620` | a destructive menu item under the pointer (dark: `mix(negative, white, 0.18)`, §2.2; light: unchanged) |
| `scrimTint` | `window` at 0.45 | `window` at 0.45 | first scrim layer behind a modal dialog: it dims the window toward its own ground (the drawing shows the window at 55 %) |
| `scrim` | `rgba(0,0,0,0.40)` | `rgba(35,40,49,0.20)` | second scrim layer, over `scrimTint` |

**State overlays.** For hover and press, the state colour is drawn over whatever is underneath. A
selected row shows no hover overlay. Three exceptions, as drawn on 2026-12-15:
- a **primary button** under the pointer changes its fill to `accentHover`. Pressed, it gets
  `accentOn` at `pressOpacity` over `accentHover`;
- a **text button** (`tx`) under the pointer gets the `hover` overlay and its text turns
  `accentHover`;
- a **destructive menu item** under the pointer gets the overlay and its text turns `negativeHover`.

**Text on a selected row** (active or inactive selection): `text` stays `text`. `muted` becomes
`textSoft`. `accent` text (unread counts) becomes `text`. Icons keep their colours (they pass 3:1).
This rule exists because `muted` and `accent` fail 4.5:1 on `selection` (§2.2).

**Disabled controls.** Disabled controls are drawn with tokens, never by fading the whole control
with opacity. A fade mixes the control with whatever is behind it, so its colours change with the
ground and cannot be checked against this file. It also turns the primary button into a pale accent
that still looks clickable. Rules for every disabled control:
- no hover or press overlay, and the pointer stays an arrow;
- it is skipped by `Tab` (Qt's default for disabled items);
- `Accessible` reports it as disabled.

Before disabling a control, prefer leaving it enabled and explaining on activation (Send with no
recipient, §3.2).

| Control | Fill | Border | Text and icon |
| --- | --- | --- | --- |
| Primary button (New mail, Send, Accept, sign-in) | `selectionInactive` (the accent is dropped) | none | `faint` |
| Secondary button (outlined) | none | 1 px `border` (unchanged) | `faint` |
| Text button, toolbar button, icon button | none | none | `faint` |
| Chip, not selected | none | 1 px `border` (unchanged) | `faint` |
| Chip or switch segment, selected | `selectionInactive` | none (the accent outline is dropped) | `faint` |
| Text field | none (`pane` is dropped, so the field sits flush on its ground) | 1 px `border` (unchanged) | value and placeholder `faint` |
| Check box, switch | off: none, on: `faint` | 1 px `border` | mark or knob in `window` |
| Menu item, palette row | none | none | name and shortcut `faint` |

A **read-only** field is not disabled. It keeps the normal look and its text stays selectable.
Disabled controls are exempt from WCAG's contrast minimums. As a check, `faint` on
`selectionInactive` is about 2.9:1 in dark and 2.7:1 in light (hand-computed), so a disabled primary
button is still legible.

### 2.2 Contrast

WCAG 2.x relative luminance, computed from the hex values above. Body text needs 4.5:1. Large text
(≥ 18.66 px bold, ≥ 24 px regular), icons, focus rings and other UI parts need 3:1. The
`theme_contrast` test (`app/tests/qml.rs`) reads both tables below and measures every pair on
Theme's own colours with the default accent, blue: each pair meets its minimum (by its row: text
4.5:1, icons and the focus ring 3:1, disabled exempt), a pair marked ✗ still fails and its
replacement passes, and every value here is the measured one rounded to the decimals it is written
with. An overlay is measured the way Qt Quick draws it, 8 bits a channel (an alpha of 0.06 is
15/255). Values marked "measured" come from that test (2026-12-15). The others were computed by
hand and agree with it. Wherever the test and this table disagree, the test is right and the table
gets corrected. All ten accents are in §2.3.

**Dark**

| Foreground | on `window` | on `pane` | on `raised` | on `selection` | on `selectionInactive` / `avatar` | on `hover` over `pane` |
| --- | --- | --- | --- | --- | --- | --- |
| `text` | 14.8 | 13.8 | 12.2 | 8.9 | 11.3 | 11.5 |
| `textSoft` | 11.5 | 10.7 | – | 6.9 | 8.7 | – |
| `muted` | 7.1 | 6.6 | 5.8 | **4.3 ✗** → `textSoft` | 5.4 | 5.5 |
| `accent` | 7.2 | 6.7 | 6.0 | **4.4 ✗** → `text` | 5.5 | 5.6 (6.1 over `window`) |
| `accentHover` | 9.2 | – | – | – | – | – |
| `positive` | 8.4 | 7.8 | – | – | – | – |
| `negative` | 5.6 | 5.2 | 4.6 | – | – | – |
| `warning` | 11.9 | 11.1 | 9.8 | 7.2 | 9.1 | 9.2 (measured) |
| `faint` (disabled) | 3.8 | 3.5 | – | – | – | – |
| `accentOn` on `accent` | 7.7 (hover on `accentHover` 9.8, press 7.9) | | | | | |
| `focusRing` | 7.2 | 6.7 | 6.0 | 4.4 | 5.5 | – |

**Light**

| Foreground | on `window` | on `pane` / `raised` | on `selection` | on `selectionInactive` | on `avatar` | on `hover` over `window` / `pane` |
| --- | --- | --- | --- | --- | --- | --- |
| `text` | 11.6 | 12.5 | 9.6 | 10.7 | – | – |
| `textSoft` | 8.1 | 8.7 | 6.7 | 7.5 | 7.7 | – |
| `muted` | 5.2 | 5.6 | **4.3 ✗** → `textSoft` | 4.8 | 4.9 | 4.7 / 5.0 |
| `accent` | 5.05 (measured) | 5.4 | **4.2 ✗** → `text` | – | 4.8 | 4.54 (measured) / 4.9 |
| `accentHover` | 7.0 | – | – | – | – | – |
| `positive` | 5.1 | 5.4 | – | – | – | – |
| `negative` | 6.2 | 6.7 | – | – | – | – |
| `warning` | 5.0 | 5.4 | – | 4.6 | 4.8 | 4.5 / 4.8 |
| `faint` (disabled) | 2.9 | 3.1 | – | – | – | – |
| `accentOn` on `accent` | 6.4 (hover on `accentHover` 8.9, press 6.9) | | | | | |
| `focusRing` | 5.05 (measured) | 5.4 | 4.2 | – | – | – |

**Failures found in the drawings and how they are fixed**

| Pair (as drawn) | Ratio | Fix |
| --- | --- | --- |
| `muted` on `selection` (preview, time, count on the selected row), both themes | 4.3 / 4.3 | secondary text on a selected row uses `textSoft` (6.9 / 6.7) |
| `accent` on `selection` (the selected folder's unread count), both themes | 4.4 / 4.0 | accent text on a selected row uses `text` (8.9 / 9.6) |
| light `positive` `#20905c` as text ("You are free then") | 3.4 on `pane`, 3.2 on `window` | light `positive` is `#146c43` (5.4 / 5.1). Dark is unchanged |
| light `accent` `#005fbf` on a hovered folder row (unread count) | 4.4 | the accent rule's guard (§2.3) takes blue one step darker, to `#005db9` (4.54). The selection follows: `#bfd3e7` becomes `#bfd2e6`. Neither change is visible to the eye |
| light `accent` on my-kde `selection_inactive` `#d6dce4` (avatar initials of unread mail) | 4.5 for blue, below 4.5 for some accents | light `avatar` is its own token, `#d9dfe7`, so that any accent the rule produces reads at 4.5:1 or more |
| **state** of selected rows, folders, chips and the Mail/Calendar switch: `selection` against its ground (WCAG 1.4.11) | 1.5 dark, 1.3 light | the fill stays, and a second cue is added: a 3 px `accent` bar at the leading edge of a selected row or folder, and a 1 px `accent` outline on a selected chip or switch segment. Drawn and approved by the owner on 2026-12-15. |
| dark `negative` on a menu row under the pointer ("Remove from my-mail", Settings → Accounts drawing) | 3.8 on `hover` over `raised` | under the pointer a destructive label turns `negativeHover` `#f47b7c` (4.6). Light `negative` passes (6.0) and stays |
| light `warning` `#8f5c0c` as text (the account warning line) on a hovered row | 4.3 on `hover` over `pane` | light `warning` is `#84550b` (4.8 there, 5.4 on `pane`). It is still `warning`, only darker |
| the primary button under the pointer is drawn with an `accentHover` fill, not the old `accentOn` overlay (sign-in and Settings drawings) | 9.8 dark / 8.9 light | none needed. This replaces the measured overlay values (5.71 / 5.23 light) of the M0 review, and `theme_contrast` measures the new rule |

`faint` stays below 4.5:1 on purpose and is only allowed for disabled things and decorative marks,
which WCAG exempts. `warning` never sits on `selection`: on a selected row only the flag icon uses
it, and it measures 4.1:1 there in light (3:1 is enough for an icon).
`border` (1.4:1 dark) is decorative. Every bordered control is identified by its label, icon or
placeholder, and its focus ring is ≥ 3:1. When the portal asks for higher contrast (§2.10), borders
become `borderStrong` and `muted` becomes `textSoft`.

### 2.3 Accent colours

The accent is a setting: **System** (the portal's `accent-color`), or one of Ubuntu's ten accents.
Blue is the default.

| Name | Base | Name | Base |
| --- | --- | --- | --- |
| Orange | `#e95420` | Purple | `#7764d8` |
| **Blue** (default) | `#0073e5` | Red | `#da3450` |
| Magenta | `#b34cb3` | Sage | `#657b69` |
| Olive | `#4b8501` | Warty Brown | `#b39169` |
| Prussian Green | `#308280` | Yellow | `#c88800` |

**How a base colour becomes tokens.** This is my-kde's `derive` (Yaru's optimize-contrast) plus one
guard. It is written in Rust, because it is logic, and exposed to `Theme`.
`mix(a, b, t)` blends each 8-bit sRGB channel, `a + (b − a)·t`, and rounds half to even.

1. **strong** = `mix(base, white, t)` in dark, `mix(base, black, t)` in light, for the smallest
   `t` in 0.00, 0.01 … 1.00 with contrast ≥ 4.8 against both `window` and `pane`
   (my-kde `derive.target`).
2. **Guard (my-mail's addition):** keep raising `t` until `accent` (step 3) also reads at ≥ 4.5:1
   on `raised`, on `avatar`, and on `hover` over `window` and over `pane`. Without this a folder's
   unread count fails when the pointer is over it (§2.2).
3. **accent** = `mix(strong, white, 0.25)` in dark (my-kde `accent_soft`, what the dark drawing uses)
   and `strong` in light.
4. **selection** = `mix(pane, strong, 0.30)` in dark, `mix(pane, strong, 0.18)` in light
   (my-kde `derive.selection`).
5. **accentHover** = `mix(accent, white, 0.25)` in dark, `mix(accent, black, 0.22)` in light.
6. **accentOn** = `#0d0f12` in dark, `#ffffff` in light. Step 1 already guarantees ≥ 5.5:1 and
   ≥ 6.1:1 for every possible accent.

**The ten, by this rule.** `accent` · `accentHover` · `selection`. The lowest contrast is that of `accent` as text on every
ground it may stand on, then that of `accentOn` on it. A test in `crates/core/src/accent.rs` keeps the table true.

| Name | Dark | Lowest | Light | Lowest |
| --- | --- | --- | --- | --- |
| Orange | `#ef845e` · `#f3a386` · `#583026` | 5.3, 7.4 | `#a53c17` · `#812f12` · `#ddccc9` | 4.6, 6.4 |
| Blue | `#62a9ef` · `#89bef3` · `#203f5f` | 5.5, 7.7 | `#005db9` · `#004990` · `#bfd2e6` | 4.5, 6.4 |
| Purple | `#aa9ee6` · `#bfb6ec` · `#3c3a5c` | 5.7, 8.0 | `#6051af` · `#4b3f88` · `#d0d0e4` | 4.5, 6.4 |
| Red | `#e98798` · `#eea5b2` · `#56323c` | 5.5, 7.7 | `#b12a41` · `#8a2133` · `#dfc9d0` | 4.5, 6.4 |
| Magenta | `#d08fd0` · `#dcabdc` · `#4c3553` | 5.6, 7.8 | `#8f3d8f` · `#703070` · `#d9ccdf` | 4.6, 6.5 |
| Sage | `#9daba0` · `#b6c0b8` · `#374040` | 5.7, 8.0 | `#516254` · `#3f4c42` · `#ced3d4` | 4.6, 6.5 |
| Olive | `#8eb25f` · `#aac587` · `#314326` | 5.7, 7.9 | `#3c6a01` · `#2f5301` · `#cad5c5` | 4.6, 6.5 |
| Warty Brown | `#c6ac8e` · `#d4c1aa` · `#484039` | 6.3, 8.9 | `#715b42` · `#584733` · `#d3d2d1` | 4.5, 6.4 |
| Prussian Green | `#7bb0ae` · `#9cc4c2` · `#2a4245` | 5.6, 7.9 | `#266866` · `#1e5150` · `#c6d4d7` | 4.6, 6.5 |
| Yellow | `#d6a640` · `#e0bc70` · `#4e3e19` | 6.1, 8.6 | `#805700` · `#644400` · `#d6d1c5` | 4.5, 6.4 |

For blue this gives: dark strong `#2e8cea` (t = 0.18), accent `#62a9ef`, selection `#203f5f`, which
are exactly the drawn values. Light strong = accent `#005db9` (t = 0.19; the 4.8 target alone stops
at 0.17 with `#005fbe`, the guard needs 0.19), selection `#bfd2e6`. The drawing has `#005fbf` /
`#bfd3e7`. The difference is at most 6/255 in one channel and cannot be seen.
`selectionInactive`, `avatar` and every other neutral are fixed per theme and do not follow the
accent.

### 2.4 Type

**Ubuntu Sans** (variable, weights 400/500/600 used, with italic) and **Ubuntu Sans Mono**, bundled
in `app/resources/fonts` with their Ubuntu Font Licence. Sizes are Qt `font.pixelSize`. Line
heights are fixed, so every row measures the same everywhere.

| Token | Size / line | Weights | Used for |
| --- | --- | --- | --- |
| `textXs` | 11 / 14 | 500 (400 provider label) | `kbd` hints, conversation count, invitation month/weekday, account provider label |
| `textSm` | 12 / 16 | 400, 500 labels | times, folder counts, chips, section labels ("Favourites", date groups), status bar, field labels, sizes |
| `textMd` | 13 / 18 | 400, 500 buttons, 600 unread subject | buttons, toolbar labels, list subject and preview, search, header metadata, bars, attachment names |
| `textBase` | 14 / 20 | 400, 500, 600 | folder names, sender in the list, "New mail", recipient input, sign-in buttons, toast message, menu rows, Settings navigation and account names |
| `paragraph` | 14 / 21 | 400 (500 for an inline name) | multi-line explanations in `textSoft`: sign-in state paragraphs, the consent explanation (14 at line height 1.5, as drawn) |
| `note` | 13 / 19.5 | 400 | secondary explanations in `muted`: sign-in notes, the notes in Settings → Accounts (13 at line height 1.5, as drawn) |
| `textHeading` | 16 / 20 | 600 | dialog header titles ("Settings") |
| `textLg` | 15 / 24 | 400 body, 600 titles | message body (1.6), invitation title, writing subject, first-start paragraph and its 44 px button |
| `textXl` | 18 / 24 | 600 | dialog titles, empty-state headlines, the command palette input |
| `title` | 20 / 26 | 600 | list title ("Inbox"), sign-in state titles, Settings section titles, invitation day number |
| `titleLg` | 22 / 28 | 600 | message subject in the reading pane |
| `display` | 26 / 32 | 600 | first-start headline |
| `mono` | 13 / 18 | 400 | client and tenant IDs, message source, plain-text tables when the sender used fixed width |

Unread is shown by **weight** (600) as well as by the dot. Weight is a cue that does not rely on
colour.

### 2.5 Spacing

A 2 px base. The tokens are named by their size (`space2` … `space48`) so they never need a lookup.

| Token | px | Typical use |
| --- | --- | --- |
| `space2` | 2 | gap between icon buttons (a row's text lines are 1 px apart: `rowLineGap`, §2.7) |
| `space4` | 4 | sidebar bottom bar gap, chip close inset |
| `space6` | 6 | chip gap, row horizontal inset (`margin 0 6`), header right padding |
| `space8` | 8 | header gap, sidebar side padding, button groups |
| `space10` | 10 | **gutter**: folder row padding, row avatar gap, chip padding (my-kde `space.gutter`) |
| `space12` | 12 | row padding, pane top padding, status bar padding, toolbar padding |
| `space14` | 14 | reading pane block gap, invitation card padding (vertical) |
| `space16` | 16 | invitation card padding (horizontal), writing field left inset |
| `space18` | 18 | list content left inset (title, chips, group headers) |
| `space20` | 20 | reading pane top padding, dialog header left padding |
| `space22` | 22 | Settings content top and bottom padding (as drawn) |
| `space24` | 24 | writing body side padding, sign-in outer padding |
| `space28` | 28 | reading pane side padding |
| `space32` | 32 | consent card side padding, sign-in state card top and bottom padding |
| `space36` | 36 | sign-in state card side padding (as drawn) |
| `space40` | 40 | first-start card padding |
| `space48` | 48 | sign-in page side padding |

### 2.6 Radii

| Token | px | Used for |
| --- | --- | --- |
| `radiusSmall` | 4 | `kbd` hints, items inside a control, check boxes |
| `radiusControl` | 6 | buttons, icon buttons, fields, folder and message rows, bars, attachment cards, date tile |
| `radiusCard` | 8 | the window, cards (next meeting, invitation, consent message), menus, popups, toasts, palette |
| `radiusLarge` | 12 | sign-in cards, dialogs |
| `radiusPill` | 13 | chips and recipient chips (both `controlSm`, 26 tall: half the height) |
| `radiusBadge` | 8 | conversation count badge (as drawn) |
| `radiusRemove` | 10 | recipient-chip remove button (`controlXs` / 2) |
| `radiusProgress` | 2 | upload and download progress bars (3 px tall, as drawn) |
| `radiusTile` | 14 | the 56 px app mark on first start (25 % of its size) |
| round | 50 % | avatars, the unread dot, the status dot, switches (a property of the shape, not a token) |

The rule behind `radiusPill`, `radiusRemove` and the switch is "half the height". A control with a
new pill height gets its own token here, rather than computing it in QML.

### 2.7 Sizes

| Token | px | |
| --- | --- | --- |
| `controlXs` | 20 | recipient-chip remove button (its pointer target is 24) |
| `controlSm` | 26 | chips, recipient chips, "Show quoted text" |
| `controlMd` | 30 | search field, folder rows (comfortable) |
| `control` | 32 | buttons, icon buttons, toolbar buttons, Mail/Calendar |
| `controlLg` | 36 | "New mail", Send, sign-in buttons and fields |
| `controlXl` | 44 | first-start primary button |
| `headerHeight` | 44 | window header; writing window field rows and formatting bar |
| `toolbarHeight` | 48 | reading pane toolbar |
| `actionBarHeight` | 52 | writing window action bar |
| `statusBarHeight` | 28 | status bar |
| `iconSm` / `icon` / `iconLg` | 12 / 16 / 18 | window glyphs and chevrons / everything / file icons and status-circle glyphs |
| `iconInline` | 13 | the warning icon inside a 12 px text line (Settings → Accounts) |
| `iconBack` | 14 | the Back chevron in sign-in |
| `iconDismiss` | 10 | the × in the toast's dismiss button |
| `iconRow` | 14 | the marks in a message row, the search icon, and the warning icon of the needs-sign-in bar and of an account |
| `iconEmpty` | 32 | the picture of an empty list |
| `avatarCard` | 28 | the sender in an open conversation card (M3) |
| `avatarSm` / `avatarMd` / `avatarLg` | 32 / 36 / 38 | list and "already here" box / Settings account rows and sign-in status circles / reading header |
| `buttonCompact` | 30 tall, padding 0 12, 13/500 | the Copy and Copy details buttons inside a copy box |
| `buttonSmall` | 32 tall, padding 0 12, 13/500 | "Sign in again" in an account row |
| `textButtonPadding` | 8 | horizontal padding of a text button (`tx`, 32 tall) |
| `buttonPadding` | 16 | horizontal padding of 36 px buttons |
| `tabHeight` / `tabUnderline` | 30 / 2 | the Focused and Other tabs and the line under the current one |
| `selectionActionHeight` / `selectionActionsWidth` | 40 / 420 | the buttons shown while several messages are selected, and the width they wrap in (M4) |
| `controlToastClose` | 28 | the toast's dismiss button |
| `spinnerSize` / `spinnerStroke` | 16 / 2 | the sign-in spinner |
| `gripWidth` / `gripHeight` | 12 / 16 | drag grip (six dots, radius 1.2) |
| `signInCardWidth` / `signInCardMinHeight` | 540 / 480 | sign-in card |
| `settingsWidth` / `settingsHeight` | 880 / 600 | the Settings dialog |
| `dialogMargin` | 24 | the smallest gap between a dialog and the window edge |
| `dialogHeaderHeight` | 52 | dialog header |
| `settingsNavWidth` | 200 | Settings navigation |
| `menuWidth` | 230 | menus (the account menu as drawn; longer labels may widen a menu, never narrow it) |
| `menuPadding` / `menuRowHeight` / `menuSeparatorMargin` | 6 / 32 / 4 | menus |
| `unreadDot` / `statusDot` | 7 / 6 | |
| `rowLineGap` | 1 | between the text lines of a message row (comfortable) |
| `focusRingWidth` | 2 | drawn 1 px outside the control (inside for list rows) |
| `selectionBar` | 3 | leading accent bar on a selected row or folder |

**Panes and windows**

| Token | px | |
| --- | --- | --- |
| `folderPaneWidth` / `folderPaneMin` / `folderPaneMax` | 240 / 200 / 360 | folder pane |
| `listPaneWidth` / `listPaneMin` / `listPaneMax` | 384 / 320 / 560 | message list |
| `readingPaneMin` | 420 | the reading pane takes the rest |
| `folderPaneAutoHide` | 1044 | below this window width (`folderPaneWidth` + `listPaneWidth` + `readingPaneMin`) the folder pane hides itself |
| `windowWidth` / `windowHeight` | 1280 / 800 | main window at first start |
| `windowMinWidth` / `windowMinHeight` | 800 / 560 | |
| `composeWidth` / `composeHeight` | 1000 / 760 | writing window, when opened |
| `composeMinWidth` / `composeMinHeight` | 640 / 480 | |
| `splitterLine` | 1 | visible splitter (a `border` line) |
| `splitterZone` | 6 | invisible drag zone, centred on the line |
| `splitterStep` | 10 | one press of an arrow key on a focused splitter |
| `scrollBarWidth` / `scrollBarHandle` / `scrollBarMinHandle` | 10 / 6 / 32 | the scroll bar's strip, its handle's thickness, and the handle's least length |
| `folderIndent` / `folderChevronIndent` / `folderIndentStep` | 32 / 16 / 22 | where a folder's name starts; where its chevron starts when it has subfolders; one level further in |
| `accountGap` | 8 | above each account in the folder pane |
| `placeholderRowHeight` | 67 | a row of the first load (comfortable; compact uses `messageRowHeight`) |
| `placeholderBar` / `placeholderBarSmall` / `placeholderBarBody` | 10 / 9 / 12 | the bars where a name, a line of a row and a line of a body will be |
| `emptyStateLift` | 60 | how much of the list's foot is left out when an empty state is centred |
| `bodyNoticeWidth` | 480 | the longest line of a message in place of a body (M3) |
| `detailsLabelWidth` | 44 | "From", "To", "Cc", "Date" in the sender's details (M3) |
| `resizeBand` | 6 | window resize band inside the frame (§3.1) |
| `resizeCorner` | 16 | diagonal resize zone, along each edge from a corner |

Pane widths are remembered. Below `folderPaneAutoHide` the folder toggle shows the folder pane over
the list, and it closes after a choice or `Esc`.

**Density** (a setting, both from `Theme`; both drawn, compact approved on 2026-12-22)

| Token | Comfortable (default, as drawn) | Compact |
| --- | --- | --- |
| `messageRowHeight` | 78 | 50 |
| `messageRowPadding` (vertical; horizontal is always 12) | 10 | 6 |
| `messageRowLines` | 3 (sender 20, subject 18, preview 18, `rowLineGap` 1 apart) | 2 (sender 20, subject 18, no gap) |
| `messageRowAvatar` | 32 (`avatarSm`) | 0 (hidden) |
| `messageRowShortHeight` (a message inside a conversation; a row while previews are off) | 59 | 50 |
| `folderRowHeight` | 30 | 26 |
| `groupHeaderHeight` | 28 | 28 |
| `groupHeaderGap` (above every heading but the first) | 4 | 4 |

Toolbars, the header and the writing window do not change with density.

**Text size** (§2.10)

| Token | Value | |
| --- | --- | --- |
| `textScale` | 1.0 | default |
| `textScaleMin` / `textScaleMax` | 0.9 / 1.5 | |
| `textScaleStep` | 0.1 | the setting moves in these steps |

`textScale` multiplies every type token's size and line height and every row and control height,
rounded to whole pixels. Spacing, radii, borders and icons stay as they are.

### 2.8 Motion

| Token | Value | Used for |
| --- | --- | --- |
| `durationFast` | 100 ms | hover and press colour changes, check marks |
| `durationNormal` | 150 ms | menus, popups, tooltips, the palette, toasts in and out |
| `durationSlow` | 200 ms | folder pane show and hide, conversation expand, Focused/Other switch |
| `easeIn` | `Easing.OutCubic` | anything appearing or growing |
| `easeOut` | `Easing.InCubic` | anything leaving or shrinking |

What closes lets go of the keyboard as it begins to fade, not at the end: the focus goes back at once, and the next key is heard (2026-12-23). It goes straight
to what had it, never through the window or what is behind an open dialog (`PopupFocus.leave()`: the focus first, then the closing).

Nothing loops. Sync is shown as a status dot and text, never a spinner. The only spinner is in the
sign-in wait (16 px ring, 1 s per turn, linear).
**Reduced motion** (the app's own setting, which defaults to the portal's `reduced-motion`
preference where the portal offers it): every movement and size change becomes instant, fades stay
at `durationFast`, and the spinner becomes a static "…" in the text.

### 2.9 Elevation

Surfaces in the window are told apart by tone (`window` < `pane` < `raised` in dark; `window` <
`pane` = `raised` in light) and by 1 px borders. They have no shadows. Only things that float above
the window cast a shadow, because the shadow says "this is on top and will go away", which is
information, not decoration. That covers menus, popups, tooltips, toasts, the palette and dialogs
(as drawn and approved on 2026-12-15).
- **Menus, popups, tooltips, toasts, the palette**: `raised` fill, 1 px `borderStrong`, `shadowPopup`.
- **Dialogs**: `pane` fill, 1 px `borderStrong`, `shadowDialog`, on `scrimTint` + `scrim`.
- **The window** casts no shadow of its own (§3.1).

| Token | Dark | Light | |
| --- | --- | --- | --- |
| `shadowPopup` | offset 0 8, blur 24, `rgba(0,0,0,0.40)` | offset 0 8, blur 24, `rgba(0,0,0,0.15)` | menus, popups, tooltips, toasts, the palette |
| `shadowDialog` | offset 0 16, blur 48, `rgba(0,0,0,0.45)` | offset 0 16, blur 48, `rgba(0,0,0,0.17)` | dialogs |

The dark values are as drawn. Only dark was drawn, so the light alphas are derived: the dark alpha
times my-kde's light-to-dark shadow ratio (0.16 / 0.42), because a dark shadow on a light ground
reads far heavier. "Blur" is the CSS blur radius. Qt Quick's `MultiEffect` takes
`shadowBlur` = blur / 64 (blurMax 64) and `shadowVerticalOffset` = the y offset.

### 2.10 Theme selection and system preferences

- **Appearance:** System (default, the portal's `color-scheme`, which Qt reads as
  `Qt.styleHints.colorScheme`), Light or Dark.
- **Accent:** System or one of the ten (§2.3). With System, the portal's `accent-color` goes through
  the same rule.
- **Higher contrast:** when the portal's `contrast` preference asks for it, `border` uses
  `borderStrong` and `muted` uses `textSoft`.
- **Text size:** 90 % to 150 %, default 100 % (`textScale`, §2.7). It scales the type tokens and
  row and control heights together. The desktop's own display scaling applies on top, as usual.
- All of these change live, with no restart.

### 2.11 Icons

Our own SVG set in `app/resources/icons`, tinted from `Theme` (never multi-colour, except the
text-colour swatch). Drawn on a **16 px grid**, **1.4 px stroke**, **round caps and round joins**, no
fills except small dots. 12 px glyphs (window buttons, chevrons) use the same stroke at their size.
File icons are 18 px with a 1.3 px stroke. Idle icons are `muted`. Under the pointer they turn
`text`. On `accent` they are `accentOn`. The flag is `warning`, high importance is `negative`.

The three pictures of the empty states (`empty-inbox`, `empty-folder`, `empty-filter`) are 16 px
drawings shown at 32 px with a 0.9 px stroke, so their lines are 1.8 px there.

Set (from the drawings and the planned additions): pencil (new mail), sidebar, search, minimise,
maximise, restore, close, chevron down/right, mail, calendar, settings, select, sort, reply, reply
all, forward, archive, delete, move, flag, mark unread, mark read, more, invitation, attachment,
file, archive file, save, pictures blocked, check, warning, lock, send, bold, italic, underline,
bulleted list, numbered list, quote, link, text colour, clear formatting, remove, snooze (clock),
undo, error, offline, high importance, conversation, picture, open in a window, people.

### 2.12 Other fixed values

These values appear in §3 but belong in `Theme` too, so the 1:1 test covers them.

| Token | Value | |
| --- | --- | --- |
| `hoverOpacity` | 0.07 dark / 0.06 light | the `hover` overlay's alpha (of `text`). Primary buttons use an `accentHover` fill instead (§2.1) |
| `pressOpacity` | 0.11 dark / 0.10 light | the `press` overlay's alpha (of `text`, or of `accentOn` over a pressed primary button) |
| `scrimTintOpacity` | 0.45 | `scrimTint`'s alpha of `window` |
| `headerTitleWidth` | 190 | the "my-mail" zone in the header |
| `searchWidth` / `searchMinWidth` | 460 / 240 | header search field |
| `windowButtonsZone` | 236 | right header zone, keeps search centred |
| `paletteWidth` / `paletteTop` / `paletteRows` / `paletteRowHeight` | 560 / 72 / 8 / 36 | command palette |
| `toastMinWidth` / `toastMaxWidth` / `toastBottom` | 320 / 720 / 24 | toast; `toastBottom` is the gap from the window's bottom edge. Its height follows its content: padding 10, the 32 px text button, so 52 plus borders on one line |
| `toastPadding` / `toastGap` | 10 10 10 16 / 16 | toast insets and the gap between message, action and dismiss |
| `attachmentCardWidth` | 280 | reading pane |
| `composeAttachmentMinWidth` / `composeAttachmentMaxWidth` | 240 / 300 | writing window tray |
| `dateTileWidth` | 46 | invitation date tile |
| `appMarkSize` | 56 | first-start app mark |
| `bodyMaxWidth` | 600 | plain-text body line length |
| `toolbarLabelsMinWidth` | 560 | below this reading pane width, Reply/Reply all/Forward lose their labels |
| `quoteBarWidth` | 2 | quoted-text bar in plain-text bodies |
| `progressHeight` | 3 | progress bars |
| `tooltipDelay` | 600 ms | |
| `toastDuration` / `toastInfoDuration` | 10000 ms / 4000 ms | with an action / without one; both × `textScale` when it is above 1; paused while hovered, focused or the window is inactive; errors stay until dismissed (§3.8) |
| `copiedFeedback` | 2000 ms | "Copied" on Copy and Copy message |
| `copyBoxPadding` | 10 10 10 14 | sign-in copy boxes (12 14 when holding an account) |
| `accountRowPadding` | 12 10 12 8 | Settings → Accounts rows |
| `settingsContentPadding` | 22 28 | Settings content |
| `dialogHeaderPadding` | 0 10 0 20 | dialog header |
| `paperPadding` | 20 24 20 24 | the white area of a message with its own colours (M3) |
| `placeholderSender` / `placeholderSubject` / `placeholderPreview` | 0.55 / 0.80 / 0.68 | the first load's bars, as parts of the text's width |
| `placeholderFolderFirst` / `placeholderFolderSecond` / `placeholderFolderThird` | 0.52 / 0.40 / 0.60 | the bars of an account whose folders are not here yet |
| `placeholderBodyFirst` / `placeholderBodySecond` / `placeholderBodyThird` / `placeholderBodyFourth` | 0.92 / 0.85 / 0.88 / 0.60 | the four bars of a body on its way (M3) |
| `scrollBarHideDelay` | 800 ms | from the last scroll until the scroll bar fades |
| `searchDebounce` | 150 ms | |
| `bodyPlaceholderDelay` | 300 ms | |
| `draftSaveDelay` | 2000 ms | after typing stops |
| `undoSendDelay` | 10 s (choices 0, 5, 10, 20, 30) | setting, default |
| `undoDepth` | 20 | `Ctrl+Z` history |
| `composeLabelWidth` / `composeLabelInline` | 64 / 24 | the labels before the fields of a mail being written, in its window and in the reading pane (M5) |
| `composeLabelsMinWidth` | 656 | below this width of the writing window, Attach is its icon, the key hint goes and the save state is short (M5) |
| `composeRecipientLines` | 3 | lines of recipients while writing elsewhere (M5) |
| `composeInputMin` | 80 | the least room for typing a recipient beside the others (M5) |
| `composeQuoteIndent` | 16 | from the bar of a quote to its text in the editor, the bar included (M5) |
| `composeSignatureGap` | 18 | above the signature (M5) |
| `suggestionsWidth` / `accountMenuWidth` / `linkPanelWidth` | 380 / 330 / 360 | who to write to, whom to write as, and a new link (M5) |
| `toolbarSeparator` | 18 | the lines between groups of buttons in the writing bars (M5) |
| `formatSwatchWidth` / `formatSwatchHeight` / `formatSwatchRadius` | 14 / 3 / 1 | the current text colour under its “A” (M5) |
| `colourDot` | 18 | a colour to choose, in a 36 × 32 cell (M5) |
| `pictureHandle` / `pictureOutline` | 9 / 2 | the corners and the frame of a chosen picture (M5) |
| `dropOutline` / `dropDash` | 2 / 6 | the frame of a place to drop a file, and its dashes (M5) |
| `titleButtonsZone` | 100 | either side of the writing window's title, so it is centred (M5) |
| `confirmWidth` | 440 | a dialog with one question (M5) |
| `outboxRowHeight` / `outboxPadding` | 78 / 28 | a message in the Outbox, and the sides of the one shown (M5) |
| `signatureListWidth` / `signatureBoxHeight` / `signatureChoiceWidth` / `signatureChoiceHeight` | 176 / 178 / 176 / 42 | Settings → Writing (M5) |
| `inkBrown` / `inkGrey` / `inkRed` / `inkOrange` / `inkYellow` / `inkGreen` / `inkTeal` / `inkBlue` / `inkPurple` / `inkMagenta` | `#96632f` / `#7d8592` / `#c7162b` / `#c4441a` / `#a87400` / `#2c7a3f` / `#308280` / `#1d6fd0` / `#7764d8` / `#b34cb3` | the ten colours of text in a mail; the same in both themes, because they are part of the message (M5) |
| `bodyZoomMin` / `bodyZoomMax` | 0.5 / 2.0 | `Ctrl` `+`/`−` |

### 2.13 Actions, pickers and the palette (M4)

The 25 colours of Outlook's categories, in a shade for each theme. They are only ever a dot beside the
category's name, never text and never the only sign. The ratios are the lowest against `window`, `pane` and
`raised`, dark / light: every dot has at least 3:1 there (WCAG 1.4.11). On `selection` and under the pointer
some have less (down to 2.2:1); the name beside the dot says the same.

| Token | Dark | Light | Used for |
| --- | --- | --- | --- |
| `categoryRed` | `#e97276` | `#e0393e` | Red: 5.0:1 / 3.4:1 |
| `categoryOrange` | `#ef7b1c` | `#c66617` | Orange: 5.3:1 / 3.1:1 |
| `categoryBrown` | `#be8c5c` | `#a67648` | Brown: 5.0:1 / 3.1:1 |
| `categoryYellow` | `#e8c400` | `#947d00` | Yellow: 8.7:1 / 3.2:1 |
| `categoryGreen` | `#45ab4b` | `#36903b` | Green: 5.1:1 / 3.2:1 |
| `categoryTeal` | `#1ca89d` | `#168e85` | Teal: 5.0:1 / 3.1:1 |
| `categoryOlive` | `#909e37` | `#798629` | Olive: 5.0:1 / 3.1:1 |
| `categoryBlue` | `#5999e6` | `#2f7fe0` | Blue: 5.0:1 / 3.2:1 |
| `categoryPurple` | `#a886e1` | `#8a5bd6` | Purple: 5.1:1 / 3.6:1 |
| `categoryCranberry` | `#df74a6` | `#d23b82` | Cranberry: 5.1:1 / 3.5:1 |
| `categorySteel` | `#8598b1` | `#708198` | Steel: 5.0:1 / 3.1:1 |
| `categoryGrey` | `#969696` | `#808080` | Grey: 5.0:1 / 3.1:1 |
| `categoryBlack` | `#727272` | `#4e4e4e` | Black: 3.1:1 / 6.5:1 |
| `categoryDarkRed` | `#d3363a` | `#922528` | Dark red: 3.1:1 / 6.5:1 |
| `categoryDarkOrange` | `#b15b15` | `#773d0e` | Dark orange: 3.1:1 / 6.7:1 |
| `categoryDarkBrown` | `#946940` | `#66482c` | Dark brown: 3.1:1 / 6.5:1 |
| `categoryDarkYellow` | `#877200` | `#5a4c00` | Dark yellow: 3.1:1 / 6.7:1 |
| `categoryDarkGreen` | `#318336` | `#215925` | Dark green: 3.1:1 / 6.5:1 |
| `categoryDarkTeal` | `#147f77` | `#0e5751` | Dark teal: 3.1:1 / 6.6:1 |
| `categoryDarkOlive` | `#6c7825` | `#4a5219` | Dark olive: 3.1:1 / 6.6:1 |
| `categoryDarkBlue` | `#2a72ca` | `#1d4d89` | Dark blue: 3.1:1 / 6.7:1 |
| `categoryDarkPurple` | `#8759d2` | `#5c3d8f` | Dark purple: 3.1:1 / 6.5:1 |
| `categoryDarkCranberry` | `#ca397d` | `#8b2756` | Dark cranberry: 3.1:1 / 6.5:1 |
| `categoryDarkSteel` | `#637387` | `#454f5d` | Dark steel: 3.1:1 / 6.5:1 |
| `categoryDarkGrey` | `#727272` | `#4d4d4d` | Dark grey: 3.1:1 / 6.6:1 |

| Token | px | |
| --- | --- | --- |
| `pickerWidth` | 340 | the folder and category pickers |
| `pickerRows` | 12 | the most rows before a picker scrolls |
| `messageMenuWidth` | 240 | the menu of one message (others: `menuWidth`) |
| `severalMenuWidth` | 256 | the menu of several messages |
| `flagMenuWidth` | 260 | when to flag for |
| `snoozeMenuWidth` | 280 | when to snooze to |
| `datePickerWidth` | 300 | the month, for a flag |
| `dateTimePickerWidth` | 324 | the month and a time, for a snooze |
| `swatchesWidth` | 326 | the 25 colours with their padding |
| `categoriesWidth` | 520 | the categories of an account |
| `shortcutsWidth` | 880 | the shortcut sheet |
| `shortcutsHeight` | 600 |  |
| `shortcutsFieldWidth` | 240 | its search field, and the least width of a column |
| `shortcutsColumnGap` | 36 |  |
| `shortcutRowHeight` | 28 |  |
| `categoryRowHeight` | 44 |  |
| `paletteInputHeight` | 52 |  |
| `paletteFooterHeight` | 34 |  |
| `checkBoxSize` | 16 |  |
| `checkBoxLine` | 1.4 | the outline of an empty box |
| `swatch` | 18 | a colour, in a 32 px cell |
| `swatchColumns` | 9 |  |
| `categoryDot` | 12 | in a picker |
| `categoryDotSmall` | 10 | in a message's header |
| `categoryDotRow` | 8 | in a row of the list |
| `categoryDotButton` | 14 | in the management dialog |
| `categoryDotGap` | 5 | dot to name in a row of the list |
| `iconRemove` | 9 | the × of a category chip |
| `rowAction` | 28 | a quick action |
| `weekdayHeight` | 24 |  |
| `timeFieldWidth` | 62 |  |
| `dragLabelOffset` | 14 | from the pointer to the label of a drag |
| `draggedOpacity` | 0.45 | the rows being dragged |

### 2.14 The agenda, search and notifications (D1, M6)

| Token | Value | |
| --- | --- | --- |
| `agendaTimeWidth` | 40 | the column of the times; wider where the clock has "10:00 AM" or the text is large |
| `agendaRowPadding` | 9 | above and below a meeting |
| `agendaRowGap` | 12 | from the times to the title, and to Join |
| `agendaMarkGap` | 5 | from the mark of a place or an overlap to its words |
| `nowLineHeight` / `nowLinePadding` | 2 / 3 | the line at the present time |
| `nowLinePlace` | 0.33 | how far down the agenda that line is when it opens |
| `emptyDayTop` / `emptyDayBottom` | 34 / 30 | around "Nothing today" |
| `personRowHeight` | 52 | a person above the messages found |
| `recentRemove` | 24 | the × of a recent search |
| `iconChip` | 11 | the chevron of a search filter (its × is `iconRemove`) |
| `radioSize` / `radioDot` | 16 / 6 | a round choice in Settings, and its dot |

### 2.15 Settings, windows and long conversations (M7)

| Token | Value | |
| --- | --- | --- |
| `settingsNavText` | 177 | the longest section name at 100 %; the navigation grows with it, to a third of the dialog |
| `switchWidth` / `switchHeight` / `switchKnob` | 36 / 20 / 12 | a switch |
| `settingWordsLeast` | 220 | narrower than this beside its control, a setting has the control below |
| `settingChoiceWidth` / `settingMenuWide` | 220 / 260 | a drop-down in Settings, and its menu when the choices are longer |
| `settingMarkTime` | 2000 | ms: how long the setting that was looked for is marked |
| `stepperValueWidth` | 56 | the value between − and + |
| `themeCardWidth` / `themeCardHeight` | 132 / 54 | the picture of a theme |
| `previewBarShort` / `previewBarMiddle` / `previewBarLast` / `previewBarLong` | 26 / 36 / 30 / 44 | the bars in it, as widths |
| `previewBarTop` / `previewBar` / `previewBarSecond` / `previewBarThird` | 6 / 5 / 25 / 36 | the first bar from the top, its height, and where the others start |
| `previewDarkWindow` / `previewDarkAccent` / `previewDarkText` / `previewDarkLine` | `#14171c` / `#62a9ef` / `#9aa3b2` / `#4a5361` | the dark theme in its picture, whichever theme is on |
| `previewLightWindow` / `previewLightAccent` / `previewLightText` / `previewLightLine` | `#e1e4ea` / `#005db9` / `#565d6a` / `#a3adba` | the light theme in its picture |
| `wheelFirst` / `wheelSecond` / `wheelThird` / `wheelFourth` | `#e95420` / `#0073e5` / `#4b8501` / `#b34cb3` | the desktop's accent, as a wheel of four |
| `menuRowTall` | 44 | a choice with a line of explanation |
| `replyLabelWidth` / `replyDateWidth` / `replyTimeWidth` | 40 / 190 / 76 | "From" and "Until", a date, a time |
| `replyTimesWidth` / `replyTimesRows` | 130 / 7 | the list of times: its width, and the rows it shows |
| `zonePickerWidth` | 340 | the time zones |
| `replyEditorHeight` / `replyEditorTall` | 188 / 200 | the text; the second without tabs over it |
| `replyAudienceWidth` / `audienceMenuWidth` | 176 / 300 | "Who gets it" and its menu |
| `typingRest` | 400 | ms: how long typing or resizing rests before the core hears of it |
| `licenceListWidth` | 250 | the list beside a licence |
| `mailLinkWidth` / `stepNumber` | 520 / 20 | "Show me how", and the circle of a step |
| `noticeWordsLeast` | 120 | narrower than this beside its buttons, a bar has them below |
| `conversationMoreHeight` / `foldedRowDash` | 36 / 4 | the folded messages of a long conversation, and the dashes around them |
| `messageWindowWidth` / `messageWindowHeight` | 900 / 680 | a message's own window, the first time |
| `messageWindowMinWidth` / `messageWindowMinHeight` | 480 / 360 | and the smallest |
| `firstDaysWidth` | 360 | the keys of the first days |

---

## 3. Screens

**Disabled controls on these screens** look as in §2.1 ("Disabled controls"). They are disabled only
where pressing them could not possibly work:
- reading-toolbar actions (Reply, Archive…) while no message is selected;
- Calendar while no account has finished its first sync;
- menu items that don't apply to the selection.

Send, Sign in with these, Try again and Copy message are never disabled. They explain the problem
when pressed. State toggles are never disabled either: Mark as read on a read message becomes Mark
as unread (§3.1).

### 3.1 The main window

```
┌ header 44 ───────────────────────────────────────────────────────────────────────┐
│ [≡] my-mail          [ 🔍 Search mail and people            Ctrl E ]     [–][□][×] │
├ folders 240 ─────┬ list 384 (pane) ─────────┬ reading (rest) ─────────────────────┤
│ [ ✎ New mail   ] │ Inbox  Work      [☑][≡]  │ Reply  Reply all  Forward │ ▣ 🗑 ↦ ⚑ ✉ … │
│ Favourites       │ (Focused  Other)          ├─────────────────────────────────────┤
│  All inboxes  10 │ [All][Unread][Flagged]…   │ Subject                              │
│  Flagged       4 │ Today                     │ (PR) Priya Raman                     │
│  Drafts        2 │ (PR) • Priya Raman  09:58 │ [invitation card]                    │
│ ▾ Work   M365    │      Invitation: Q1 … 📅📎│ [pictures blocked bar]               │
│    Inbox       7 │      Thu 17 Dec, 14:00…   │ [attachment]                         │
│    …             │ …                         │ body                                 │
│ ▸ Personal     3 │ Yesterday                 │                                      │
│ [next meeting]   │ …                         │                                      │
│ [Mail][Calendar]⚙│                           │                                      │
├ status bar 28 ───┴───────────────────────────┴──────────────────────────────────────┤
│ ● Synced just now   Inbox · 214 messages, 7 unread         Press ? for keyboard shortcuts │
└───────────────────────────────────────────────────────────────────────────────────┘
```

Surfaces: header, folder pane, reading pane and status bar are `window`. The message list is
`pane`, with 1 px `border` on both sides. 1 px `border` lines sit under the header, above the status
bar and under the reading toolbar.

**Changes to the first drawing.** Drawn and approved by the owner on 2026-12-15, so they are built
with this screen: the selection cue (a 3 px accent bar on selected rows and folders, a 1 px accent
outline on the selected chip and switch segment, §2.2) and the sender's address next to the name
in the reading header (below). The toast is drawn too (§3.8). Drawn and approved on 2026-12-22: the
list's states, Focused and Other (§3.6), compact density (§3.7), expanded conversations, the folder
pane's account states, the status bar's six states, and the reading pane's states with its
conversations, and with them the palette (§3.4), snooze (§3.5) and undo send (§3.8).

**What is drawn before it works.** The window is built milestone by milestone (ROADMAP). A control of
a later milestone that has its place in the approved drawing (New mail, Search, Calendar, Select
messages) is there from the start, **disabled** (§2.1), until the core offers its command; nothing
pretends to work. What is only in a menu or on a hover (the row's context menu, the check box in
place of the avatar, dragging) is not there until it works. The next-meeting card comes with the
calendar.

#### Header (44)

| Part | Behaviour |
| --- | --- |
| Folder toggle (32 icon button, left) | Hides or shows the folder pane (`Ctrl+B`). Its name follows its state: "Hide the folder list" / "Show the folder list". |
| "my-mail" (13 `muted`, 190 wide) | App name. The area is also a drag handle. |
| Search field (460 × 30, centred, `pane` fill, `border`, radius 6) | Search icon, placeholder "Search mail and people" (`muted`), and a `kbd` hint "Ctrl E" that hides once there is text. It shrinks down to 240 px. `Ctrl+E` or `F3` focuses it. Results update as you type (150 ms after the last key) and replace the list (§3.1 List, "Search"). `Esc` clears it and returns to the folder and the message that was open. All of it is in §3.16. |
| Window buttons (three 32 px icon buttons, right, gap 2; the zone is 236 wide to keep search centred) | Minimise, Maximise/Restore, Close. Hover uses the ordinary `hover` overlay. No red close: calm, and the same everywhere. |

**Window decorations.** my-mail draws its own title bar (client-side decorations) **by default on
every desktop, on Wayland and on X11**. That keeps it the same product everywhere.
- Empty header space drags the window (`QWindow::startSystemMove`). Double-click maximises or
  restores. Snapping, tiling and Super-drag stay the compositor's.
- **Resizing** (`startSystemResize`) uses an invisible band **inside** the visible frame:
  `resizeBand` (6 px) along each edge, and `resizeCorner` (16 px) along each edge from every corner
  for diagonal resizing. The window surface is exactly the visible window. A transparent margin
  outside it would make the compositor count that margin as part of the window, because Qt cannot
  declare the xdg window geometry, so snapping, tiling and placement would be off by the margin.
  The band wins over whatever is under it. Interactive parts stay out of it: the header's 6 px
  right padding already keeps the Close button clear, and scroll bars end `resizeBand` from the
  frame. Maximised and full-screen windows have no band.
- Floating windows have `radiusCard` (8 px) corners and a 1 px `border` frame. Maximised and
  full-screen windows have square corners and no frame line where they touch the screen edge.
- **No compositor (X11).** Rounded corners need a transparent window, and without a compositing
  manager the transparent corners render black. When the window system reports no compositing, the
  window is opaque (no alpha channel) and its corners are square at every size. The 1 px frame and
  the inside resize band stay. Rust exposes the compositing state as a flag. The look follows it
  live if a compositor starts or stops. Wayland always composites.
- No window shadow (§2.9). A right-click window menu is not offered, because Qt has no public API
  for it.
- **Setting "Use the desktop's title bar"** (off by default). It is offered on X11 and on Wayland
  compositors that offer server-side decorations (`zxdg_decoration_manager_v1`, e.g. KDE Plasma,
  Sway). It is hidden where the compositor draws none (GNOME). When it is on, the desktop draws
  the frame and buttons. Our header stays as a 44 px toolbar with the folder toggle and search,
  without "my-mail" or the window buttons.

#### Folder pane (240, `window`, padding 12 8 8)

From top to bottom:

1. **New mail** (36, full width minus 4, primary: `accent` fill, `accentOn` 14/600, pencil icon),
   10 px below it. `Ctrl+N`.
2. **Favourites** label (12/500 `muted`), then favourite folders. The default set is All inboxes,
   Flagged, Drafts (across accounts). Any folder can be added or removed from its context menu
   ("Add to Favourites" / "Remove from Favourites").
3. **Accounts**, one block each, `accountGap` (8 px) above each: a header row (12 px chevron,
   account name 14/600 `text`, provider "Microsoft 365" / "Outlook.com" 11 `muted`, or the unread
   total in its place while the account is collapsed), then its folders indented to 32 px. A folder
   with subfolders has its chevron at 16 px, so its name starts at 38; its subfolders start 22 px
   further in than its siblings. Well-known folders come first in Outlook's order (Inbox,
   Drafts, Sent Items, Archive, Deleted Items, Junk Email, Snoozed when it exists), then the user's
   folders alphabetically, with subfolders under chevrons. Folder names are the server's, shown as
   they come.
4. A flexible gap.
5. **Next meeting card** (`pane`, `border`, radius 8, padding 10 12): §3.15.
6. **Bottom bar** (border above, padding 8 2 0): Mail and Calendar (32, icon + label;
   `Ctrl+1`/`Ctrl+2`), with the active one in `selection` and an accent outline (§2.2), then
   Settings (32 icon button, `Ctrl+,`).

**Folder rows** (30, padding 0 10, gap 10, radius 6, 14 `textSoft`). Hover: overlay. Selected:
`selection` + `text` + the accent bar. The count is on the right, 12. Unread counts (Inbox,
Junk Email, user folders) are `accent` 600. Total counts (Drafts, the Flagged favourite) are
`muted` 400. Sent Items, Archive and Deleted Items show none. A collapsed account shows the unread
total of its inboxes. Drop target: dragging messages onto a folder highlights it with `selection`
and moves them on drop (with Undo).

**The menu of a row** (right-click, `Menu`, `Shift+F10`): a folder has Open, Expand or Collapse when it
has subfolders, and "Add to Favourites" or "Remove from Favourites"; an account has Expand or
Collapse, "Sign in again" and "Add an account". The folder's own actions (rename, delete, mark all
as read) join with the milestone that builds them.

**Account states** (drawn and approved on 2026-12-22). Needs sign-in again: a 14 px `warning` icon before the
name and, in place of the provider label, a "Sign in again" link (12/500). The status bar repeats it (below). While an account's
folders are loading for the first time: the account header plus three placeholder rows, each a 10 px
bar at the folders' indent (`placeholderFolder…`, `selectionInactive`, static).

**Calendar** (phase 1): the read-only agenda, today and the next 7 days, in the list and reading
panes, with today's meetings first and Join links: §3.15.

#### Message list (384, `pane`)

**Title row** (padding 12 12 8 18): folder name (20/600), account name (13 `muted`; "All accounts"
for favourites), then two icon buttons: **Select messages** (shows check boxes on every row) and
**Sort and view** (a menu: sort by date, from, subject; newest or oldest first; show as
conversations on/off; density; show previews on/off).

The menu's groups are "Sort by" (Date, From, Subject; not by size: approved on 2026-12-22), the order in words that fit the sort
("Newest first" / "Oldest first", "A to Z" / "Z to A"), "Show as
conversations" and "Show previews", and "Density" (Comfortable, Compact). What is on has a check
mark. "Show as conversations" is disabled in a list that is not by date, and "Show previews" in
compact, because neither can have an effect there.

**Focused / Other** (Inbox folders and All inboxes only): §3.6.

**Filter chips** (padding 0 18 10, gap 6): All, Unread, Flagged, To me, Has files. Exactly one is
active (like Outlook's filter). Chip: 26, pill, 12/500, `muted` text, 1 px `border`. Active chip:
`selection` fill, `text`, 1 px `accent` outline. The filter resets to All when the folder changes.
Chips that do not fit on one line (a narrow list, large text) wrap to the next.

**Date groups** (12/500 `muted`, padding 6 18, 10 above all but the first: `groupHeaderHeight` 28 and
`groupHeaderGap` 4). Today, Yesterday,
weekday names for the rest of this week, Last week, Earlier this month, then month names
("November"), and "November 2025" for other years. The header sticks to the top while its group
scrolls, and the next one pushes it out. A list that is not by date has no groups.

**Row anatomy** (comfortable: margin 0 6, padding 10 12, gap 10, radius 6)

| Part | Rule |
| --- | --- |
| Avatar | 32 circle, `avatar` fill, initials 12/600: `accent` if unread, `muted` if read. Initials come from the display name (address if none). The same treatment for everyone, with no per-person colours (calm). Under the pointer the avatar becomes a check box, as in Outlook. |
| Line 1 | Unread dot (7, `accent`) when unread. Sender 14, 600 unread / 400 read, ellipsised. Sent Items and Drafts show "To: name". Conversations show participants ("Mara, Jonas"). Conversation count: 11 `muted`, pill, 1 px `border`, padding 0 6, only when > 1. Time 12 `muted`. |
| Line 2 | Subject 13 `text`, weight as the sender. Then 14 px `muted` icons in this order: high importance (`negative`), invitation, attachment, snoozed (clock), flag (`warning`). A draft shows "Draft" in `negative` 12/500 before the subject. |
| Line 3 | Preview 13 `muted`, one line, ellipsised (hidden in compact and when previews are off). |
| Inside a conversation | Drawn and approved on 2026-12-22. Indented by 16 px, no avatar and no subject: sender and time, then the preview, also in compact and with previews off (there it is all that tells the messages apart). The user's own messages say "You". 59 tall, 50 in compact. |
| Not read from the cache yet | Three static bars (`selectionInactive`) and the avatar's circle, in a row of the same height, so nothing moves when it arrives. |
| Time format | today: clock time ("09:58"); this week: weekday ("Mon"); this year: date ("12 Dec"); older: "12 Dec 2025". In Snoozed: the wake time ("Tue 08:00"). Format rules in §6. |
| States | hover: overlay. Selected: `selection` + accent bar + the selected-row text rule. Window inactive: `selectionInactive`. Keyboard focus: 2 px ring inside the row. Multi-selected: every selected row has `selection` and a checked box in place of the avatar. |

**Interaction.** Click selects and shows the message. `Ctrl`-click and `Shift`-click select several.
Double-click on a draft opens it in the writing window, on any other message its own window (§3.26). Drag rows to a
folder to move them. Right-click (or `Menu` / `Shift+F10`) opens the context menu: Reply, Reply all,
Forward · Archive, Delete, Move to…, Snooze… · Mark as read/unread, Flag, Categories ▸ · Move to
Other/Focused · Mark as junk / Not junk. A conversation row expands with `Right` or its count badge
to show its messages indented by 16 px, and collapses with `Left`.

After Archive, Delete, Move or Snooze, the selection moves to the next row below (older), or the
one above when there is none.

**The place in the list is kept.** What is selected stays selected, and what is on screen stays where
it is, when mail arrives or goes, a conversation opens, the density or the text size changes. At the
very top, new mail is shown as it arrives.

**The scroll bar** lies over the list's edge: a 6 px `muted` handle in a 10 px strip, shown while the
list scrolls or the pointer is over it, gone 0.8 s later. Dragging with the mouse never scrolls the
list (it will drag messages); touch does.

**States** (drawn and approved on 2026-12-22)

| State | What shows |
| --- | --- |
| First load, nothing cached | 6 placeholder rows, 67 apart (avatar circle, and bars 55, 80 and 68 % wide in `selectionInactive`, static, no shimmer). No tabs yet. Status bar: "Getting your mail…". |
| Folder empty | Centred in the list, 60 px above its foot: a 32 px picture (`muted`; a tray for the inbox, a folder for others), headline 15/500 `text`, one line 13 `muted`. Inbox: "You're all caught up" / "New mail shows up here." Other folders: "Nothing in Archive". |
| Filter empty | A 32 px funnel, "No unread messages" ("No flagged messages", "No messages to you", "No messages with files"), and a "Show all" text button that resets the filter. |
| Focused empty, Other not | "Nothing in Focused", with "3 new in Other" as a 13 px link that opens Other. |
| Search | The results take the list's place: §3.16. |
| Offline | The list works from the cache, and everything stays usable. Only the status bar says so. |
| Account needs sign-in | A bar between the title and the tabs in that account's folders (the remote-pictures bar style, margin 0 12 10, `warning` icon): "Sign in again to keep Work up to date." with a "Sign in" button (`buttonCompact`). A long account name wraps. |

#### Reading pane (`window`)

**Toolbar** (48, padding 0 12, gap 2, `border` below): Reply, Reply all, Forward (32 text buttons
with icons) · separator (1 × 18 `border`, margin 0 8) · Archive, Delete, Move to folder, Snooze
(§3.5), Flag, Mark as unread (32 icon buttons) · spacer · More (…). The flag and read buttons
show their current state in their icon and name ("Flag" / "Clear flag", "Mark as unread" / "Mark as
read"). Every icon button has a tooltip with its name and shortcut ("Archive  Backspace"). Below
560 px pane width, Reply/Reply all/Forward lose their labels. More: Categories ▸, Move to Other
/ Focused, Mark as junk, Block pictures from this sender (when allowed), Save as file (.eml), View
source.

**Header** (content padding 20 28, gap 14): subject 22/600, line height 1.25, wrapping. Sender row:
38 avatar, name 14/600, then **the sender's address in 14 `muted` on the same line** (approved 2026-12-15;
14 as drawn on 2026-12-22: a mail client must not hide the address behind a display name), and "to you, Platform team ·
Today 09:58" (13 `muted`) below. Clicking the sender row expands full details (drawn and approved on 2026-12-22): a box with From, To, Cc and Date (labels 44 wide, `muted`), each address with Copy, and the date in
full ("Tuesday 15 December 2026, 08:05"). If the display name itself contains an address different from the
real sender, the header shows a `warning` icon and "This name doesn't match the sender's address."

**Invitation card** (meeting requests; `pane`, `border`, radius 8, padding 14 16, gap 14):
- date tile (46 wide, radius 6, `border`): month strip "DEC" 11/600 on `selection` with `text`, day
  20/600, weekday 11 `muted`;
- title 15/600, "Thursday 17 December, 14:00–15:00 · Room 4 and online" 13 `textSoft`;
- availability, from the calendar: "You are free then" (`positive`, check icon); "Conflicts with
  Platform stand-up" (`warning` icon, text in `textSoft`); unknown (offline): nothing;
- buttons (32, gap 8, 8 above): **Accept** (primary), **Maybe**, **Decline** (secondary: `border`
  outline, `text` 13/500), then on the right **Propose a new time** (text button), shown only when
  the organiser allows it. Proposing opens a small popup with a date and two times, with the
  user's free/busy for that day beside it. **(to be drawn)**
- after answering, the buttons are replaced by "You accepted" (or "said maybe", "declined") with a
  "Change" text button. The answer waits 10 s in the outbox, like sending (§3.8), so the toast's
  Undo is certain. Cancelled meetings: "This meeting was cancelled" and "Remove from calendar".

**Remote pictures bar** (`role=status`; `selectionInactive`, radius 6, padding 4 4 4 12, gap 10,
13 `textSoft`). Shown only when the sanitiser blocked something: icon, "Pictures blocked to protect
your privacy.", then "Show once" and "Always for Priya" (the sender's first name, or the address).
After "Always for…", the bar goes away. The More menu gets "Block pictures from Priya".

**Attachments** (cards 280 wide, `border`, radius 6, padding 8 8 8 12, gap 10; they wrap with 8 px
gaps): 18 px file icon `muted`, name 13 `text`, size 12 `muted`, and a Save icon button (system file
chooser through the portal). Clicking the card opens the file with the default app through the
portal. That is a request, so it is allowed. Program files (`.desktop`, `.sh`, `.AppImage`, `.exe`,
`.flatpakref`, `.jar`, scripts) are never opened: the card shows only Save, its size line says
"3 KB · my-mail doesn't open programs", and its tooltip "my-mail doesn't open programs. Save it if you
trust it." With more than 3 attachments a "Save all" text button follows them. Downloading
("Downloading… 4.1 of 12 MB") shows a 3 px progress bar in the card. Failure: the size line becomes
"Couldn't download." in `negative`, with a "Try again" button. (Drawn and approved on 2026-12-22.)

**Body**: plain text in 15 `textSoft`, line height 1.6 (24), max width 600, with quoted lines (`> `)
indented behind a 2 px `borderStrong` bar in `muted`. HTML is sanitised in Rust, rendered with
scripts off, as wide as the pane minus padding. **HTML colours:** a message that sets no colours
takes our theme's text and background. A message that sets its own colours or backgrounds is shown
as the sender made it, on a white "paper" area (radius 8, padding 20 24, at most 600 wide) in both
themes, rather than being inverted (drawn and approved on 2026-12-22). So is a message that draws
boxes, frames or bars, or shows a picture that could be one, because on our own ground it could pass for a
part of my-mail (approved on 2026-12-23; what counts is in ARCHITECTURE §7.2). Quotes with a bar beside them,
the line over an answered message, tables without borders, logos and photos of a known size stay on the
theme's ground. Links are `link` and always underlined in bodies. Pointing at one shows its real address
in the status bar. Clicking opens the system browser. `Ctrl` `+`/`−`/`0` zoom the body (50–200 %,
remembered).

**Conversations** (drawn and approved on 2026-12-22): the subject with "3 messages" beside it, then the
conversation's messages, newest on top (Outlook's default), as cards (`border`, radius 8). The newest
and any unread message are open (padding 14 16, 28 px avatar). Older ones are one line (padding
10 12: name 14/500, preview, time) that opens on click.

**States** (drawn and approved on 2026-12-22)

| State | What shows |
| --- | --- |
| Nothing selected | The toolbar disabled, and centred "Select a message to read it" (15/500 `text`) with "214 messages, 7 unread" (13 `muted`) below. |
| Several selected | "3 messages selected" (18/600) and 40 px secondary buttons with icons that wrap in 420 px: Archive, Delete, Move to…, Mark as read, Flag, Snooze. |
| Body loading | The header shows at once from the cache. After 300 ms without the body, four static bars, 12 px high, 92, 85, 88 and 60 % wide. |
| Body not cached and offline | "This message isn't on this computer yet. It will load when you're back online." (15, at most 480 wide) with "Try again". |
| Body error | "Couldn't load this message.", the reason in plain words ("Microsoft didn't answer as expected. Trying again usually helps.") and "Try again". A "Details" disclosure holds the technical error and a "Copy details" button. |
| Message deleted elsewhere | "This message was moved or deleted in another app." The list updates. |

#### Status bar (28, `window`, padding 0 12, gap 16, 12 `muted`, `border` above; drawn and approved on 2026-12-22)

Left: a 6 px status dot and text, then "Inbox · 214 messages, 7 unread". Right: a context hint,
"Press ? for keyboard shortcuts" by default, and a link's real address while one is pointed at.

| Sync state | Dot | Text |
| --- | --- | --- |
| Up to date | `positive` | "Synced just now" / "Synced 5 min ago" |
| Syncing | `accent` | "Syncing…" (no spinner) |
| First load | `accent` | "Getting your mail…", with no counts yet |
| Offline | `warning` | "Offline · changes are kept and sync when you're back" |
| Server slow (throttled or retrying for more than 2 min) | `warning` | "Microsoft is slow to answer · trying again in 1 min" |
| Account needs sign-in | `negative` | "Work needs you to sign in again" with a "Sign in" link |
| Outbox not empty | – | "1 message waiting to send" (a second item; click opens Outbox) |

Too narrow for all of it, the hint goes first, then the counts are cut; what the state says stays.

The status text is a polite live region (screen readers hear changes, at most once per 10 s for
the same state).

### 3.2 The writing window

Drawn and approved on 2026-12-22 (M5). New mail and Forward open a separate top-level window for the
draft: 1000 × 760, at least 640 × 480, `window` surface, the main window's own decorations. **Reply and
Reply all open in the reading pane**, on a card above the mail they answer, with "Open in its own window";
the same editor in both places.

| Area | Spec |
| --- | --- |
| Title bar (44) | Centred: subject (13 `textSoft`), "New message" while it is empty. Minimise, Maximise, and Close, whose name is "Close and keep the draft". |
| Action bar (52, padding 0 12 0 16, gap 8) | **Send** (primary, 36, send icon), `kbd` "Ctrl Enter", a line, **Attach** (toolbar button), spacer, save state (12 `muted`, with an icon when something is wrong), **Discard draft**. Below 656 wide Attach is its icon and the key hint goes; the save state takes its short form where the long one does not fit. |
| From (44 row) | Label 64 wide 13 `muted`. Account button "Work · Microsoft 365" with a chevron; its menu (330) has each account's name and address and a check. With one account it is plain text. At the right "Signature **Work**": the signatures, "No signature", "Edit signatures…". |
| To (44 row, grows) | Recipient chips (26, pill, `selectionInactive`, 13 `text`, remove button 20 with a 24 px target), then the input (14). "Cc" and "Bcc" at the right reveal their rows, each its own. |
| Subject (44 row) | 15/600 input. `Enter` goes to the text. |
| Formatting bar (44, one `Tab` stop) | Bold, Italic, Underline · Bulleted list, Numbered list, Quote · Link, Picture, Text colour ("A" over the colour at the cursor), Clear formatting. On: `selection` fill and accent outline. Where they do not fit (a narrow reading pane), the rarer ones are in "More formatting". |
| Text (padding 18 24; in the reading pane 14 16) | 15/24 `text`. The signature 18 below, 14/21 `muted`, can be changed for this mail; it is sent without a colour. An answer ends with "Show quoted text" (26, outlined), which unfolds the original behind a 2 px bar; it can be edited too. `Up` and `Down` go from one part to the next. |
| Attachment tray (border above, padding 12 16, gap 10, wraps; at most a quarter of the window, then it scrolls) | Cards 240–300 wide with Remove. Uploading: "18.4 MB · uploading, 62%" and a 3 px bar, and the button is "Cancel the upload of …". Too large: "412 MB · the limit is 150 MB" with an error icon. Failed: "Couldn't upload." and Try again. |

**In the reading pane** the card has a 1 px `borderStrong` outline and radius 8, no From and no Subject, and
is as tall as its text until it scrolls inside.

**Recipients.** Typing suggests people from mail on this computer in a 380 wide popup: avatar, name and
address, what matched in 600, the first marked. `Up`/`Down` move the mark, `Enter` and `Tab` take it, `Esc`
closes it. `Enter`, `Tab`, `,`, `;` and leaving the field turn the text into a chip; pasting a list makes one
chip per address. `Backspace` or `Left` at the beginning goes to the last chip; there `Left`/`Right`
move, `Delete` and `Backspace` remove, `Enter` or a double click edits. A chip that isn't a valid address has
a `negative` outline, a warning icon and the tooltip "This isn't a valid address". While it is not being
edited a field takes at most three lines and ends with "14 more"; the fields together leave the text
half of the window.

**The text.** Formats, lists, quotes, links, pictures and ten colours, all with keys (§4.2) and undo.
- *Links*: `Ctrl+K` or the button opens a 360 panel under the button (at the text when a link is changed) with Text and Address; the selected words and a web address
  on the clipboard are filled in. With the cursor in a link a bar under it shows the address (opens it), Edit,
  Copy, Remove link. `Ctrl`+click opens. What is typed after a link is not part of it.
- *Pictures*: a chosen one has a 2 px accent frame and corners that resize it, never wider than the text. Its
  menu (right click, `Menu`): Fit to the text, Small, Original size, Describe the picture…, Send as an
  attachment.
- *Direction*: each paragraph starts at the side its own words do.
- *Text colour*: the ten colours of §2.12 and Automatic. They are part of the message, so they are the same in
  both themes; on the light window Grey reaches 2.9:1 (3.7:1 on white, where mail is read).
- *Pasting* keeps structure (paragraphs, lists, quotes, bold, italic, underline, links) and drops fonts,
  sizes, colours, remote pictures and anything active. `Ctrl+Shift+V` pastes only the words. A picture goes
  into the text, files become attachments. A middle click pastes the selection the same way.
- *Dropping*: files over the window show "Drop to attach 3 files" in a 2 px accent frame. Pictures offer two
  places: "Put it in the text" and "Attach it".
- `Tab` leaves the text, so the keyboard is never caught in it; lists are made with their keys.
- *The menu* (right click, `Menu`, `Shift+F10`): Cut, Copy, Paste, Paste without formatting, a line, Select
  all, with their keys, in the menu style of §3.10; what cannot be done is `faint`. It opens at the pointer, or
  under the cursor from the keyboard. A click outside what is selected moves the cursor there first; one
  inside leaves the selection. A picture keeps its own menu. Every field of plain text has the same menu
  without Paste without formatting. (Approved without a drawing, 2026-12-22.)
- *Spelling* (approved without a drawing, 2026-12-22): a misspelt word in the text or the subject has a wave
  under it, `negative`, 1 px thick and 2 high, 4 from crest to crest. A word gets it only once it is written: never
  while the cursor is at its end after typing. Not checked: the signature, quotes, links, addresses and
  paths, words with a digit, an underscore or a capital inside (names of things and abbreviations, as in Outlook), other
  alphabets, and a paragraph of eight words or more that is mostly unknown, which is in another language. The
  menu on such a word starts with at most five suggestions (600), then a line, Add to dictionary, Ignore (until my-mail
  is closed), and a line. A word the user added has Remove from dictionary there. A suggestion keeps the
  word's format and is one step of undo.

**Saving.** The draft is a server draft, saved 2 s after typing stops and on close. "Saving…", "Draft saved
09:51 · also in Outlook on your phone", "Saved on this computer · syncs when you're back online" (offline
icon), "Couldn't save the draft online · kept on this computer" (`warning`), "Couldn't save" (`negative`).

**Sending** (`Ctrl+Enter`, `Alt+S`, or Send):
- No recipient, or an invalid one: nothing is sent, the field gets the focus and the sentence is under it
  (13 `negative`): "Add at least one recipient.", "Fix or remove “mara@”. It isn't a full address."
- Questions come in a bar above the text (`selectionInactive`, radius 6), never in a dialog:
  "Did you mean to attach a file?" (the text says so and there is none; the word is underlined) with Attach…;
  "This message has no subject." with Add a subject (the focus is in Subject); both in one; each with "Send
  anyway".
- From 20 people in To and Cc an answer says so beforehand: "This goes to 24 people." with "Reply only to Priya".
- Uploads still running: the message waits in the Outbox until they are done.
- A file still being copied from the disk (a slow network drive): the window stays until it is there, and
  can be written in; what is typed goes along. In the place of the save state, with the clock: "Will send when
  photos.zip is attached" (short: "Waiting to send"), or "Will close when …" after Close. It is read out.
- Otherwise the window closes at once and the undo-send toast shows (§3.8).

**Closing** (Close or `Ctrl+W`) keeps the draft, with no question asked. Only when it can be kept nowhere
(the disk is full and the server can't be reached) a dialog asks: "This draft isn't saved", "Close and
lose it" or "Keep writing", which has the focus. **Discard draft** shows "Draft discarded" with Undo.

### 3.3 First start and sign-in

One screen in the `window` surface, with a centred header (44: "my-mail" 13 `muted`, window buttons,
no border). The page shows **one** card, 540 wide, centred, `pane`, `border`, radius 12. The two
cards drawn side by side are two states of this card.

**First start** (padding 40, gap 16):
- 56 px app mark (`accent` fill, `radiusTile`, mail glyph 30 in `accentOn`);
- "Your mail, on your own computer" (26/600);
- "my-mail talks to your mail provider directly. There is no account with us and nothing is
  tracked." (15/1.55 `textSoft`);
- **Add a Microsoft account** (primary, 44, 15/600), with "Work, school or personal: Microsoft 365,
  Outlook.com, Hotmail, Live" below it (13 `muted`);
- privacy note (`window` fill, radius 8, padding 12, 13/1.5 `textSoft`, lock icon in `positive`):
  "Your browser opens Microsoft's sign-in page. my-mail never sees your password; it keeps the
  sign-in in your system's keyring.";
- footer (border above, 13 `muted`): "Gmail, IMAP and other accounts come in a later version."

Where the window is too low for the card and what stands under it (a link that waits, §3.23; large text), the page scrolls: the smallest window
stays 800 × 560, the scroll bar stays in sight, and what gets the focus is brought on screen (2026-12-23).

**Sign-in states** (drawn and approved by the owner on 2026-12-15). The same card, 540 wide,
`signInCardMinHeight` (480) tall or more. The state card has padding 32 36 (`space32` `space36`)
and a 14 px gap (`space14`) between blocks. The buttons sit at the bottom, after a flexible gap.

*Parts every state uses:*
- **Back**: a text button at the card's top left, in `muted`, with a 14 px chevron and a 4 px gap.
  It is pulled 8 px left and 12 px up (and takes 4 px less below) so its text lines up with the
  content edge. It returns to first start and cancels whatever was waiting. Every state has it
  except "Signed in".
- **Title row**: a 36 px status circle (`avatarMd`, `avatar` fill) with an 18 px glyph, 12 px gap,
  then the title (20/600, `title`). States without a status circle show the title alone.

  | Glyph | Colour | States |
  | --- | --- | --- |
  | warning (triangle) | `warning` | browser couldn't be opened, blocked by rules, a different account |
  | lock | `warning` | keyring locked, no keyring |
  | negative (circle with a mark) | `negative` | anything else, couldn't save your sign-in, couldn't save the account |
  | info (circle with an i) | `muted` | cancelled, already here, account removed meanwhile |
  | offline (crossed-out signal) | `muted` | offline (6 and 6b) |
  | ok (check) | `positive` | signed in |
- **Paragraph**: `paragraph` (14 / 21) in `textSoft`. A **note** line is `note` (13 / 19.5) in
  `muted`.
- **Spinner line**: a 16 px spinner (`spinnerSize`; 2 px ring in `border` with an `accent` arc,
  `spinnerStroke`), a 10 px gap, then 14 `textSoft` text.
- **Copy box** (`copyBox`): `window` fill, 1 px `border`, radius 8 (`radiusCard`), padding 10 10 10
  14, gap 10, text in `mono` 13 `textSoft` (ellipsised on one line unless stated). On the right is a
  compact secondary **Copy** button (`buttonCompact`: 30 tall, padding 0 12, 13/500). After copying,
  it shows "Copied" for `copiedFeedback`.
- **Text buttons** (`tx`): 32 tall, padding 0 8, radius 6, 14/500 in `accent`. Under the pointer
  they get the `hover` overlay and turn `accentHover`.
- **Buttons**: 36 tall, padding 0 16, 14/500 (primary 600), gap 8. Primary first.

| # | State | Circle | Title | Content (exact words) | Buttons |
| --- | --- | --- | --- | --- | --- |
| 1 | Waiting for the browser | – | "Finish signing in in your browser" | "Microsoft's sign-in page is open in your browser. When it says you can close it, come back here; my-mail waits as long as you need." Spinner: "Waiting for Microsoft…". At the bottom, two text buttons stacked (gap 2, pulled 8 px left): "Didn't see a page? Open it again", "Copy the link to use another browser". | Cancel (secondary) |
| 2 | The browser couldn't be opened | warning | "Couldn't open your browser" | "Open this link in any browser on this computer and sign in there:" Copy box with the full sign-in link (ellipsised in the middle of the query is fine; Copy takes it whole). Spinner: "Waiting for Microsoft…". | Try the browser again (primary), Cancel |
| 3 | Signed in | ok | "Getting your mail…" | "Signed in as **Alex Morgan** <alex.morgan@example.com>. The main window opens in a moment and fills as mail arrives." (the name in 14/500 `text`). Spinner: "Getting your folders…". No Back. | none |
| 4 | Cancelled in the browser | info | "Sign-in was cancelled" | "Nothing was added. You can start again whenever you like." | Try again (primary) |
| 5 | The account is already here | info | "This account is already in my-mail" | A box (copy-box style, padding 12 14) with the account: 32 px avatar (initials 13/600 `textSoft`), name 14/500 `text`, then "alex.morgan@example.com · Work" 13 `muted`. Then "To add a different account, choose "Use another account" on Microsoft's page." | Go to it (primary), Add another account |
| 6 | Offline, and the system reports the connection (the NetworkMonitor portal is available and the automatic retry is armed) | offline | "You're offline" | "Connect to the internet to add an account. my-mail tries again by itself when the connection is back." | Try again (primary) |
| 6b | Offline, and the system can't report the connection (no NetworkMonitor portal, so there is no automatic retry and none is promised) | offline | "You're offline" | "Connect to the internet, then try again." | Try again (primary) |
| 7 | Blocked by the organisation's rules (conditional access and the like) | warning | "Your organisation's rules don't allow signing in from here" | "This is a rule set by your IT team (for example, sign-in only from managed devices or certain networks). Ask them; this code helps them:" Copy box: "AADSTS53003 · Access blocked by Conditional Access" (the real code and Microsoft's short description). | Try again (primary) |
| 8 | Anything else | negative | "Couldn't sign in" | "Microsoft's sign-in service didn't answer as expected. Trying again usually helps." Then a **Details** disclosure: a text button in `textSoft` with a 12 px chevron (pointing right when closed, down when open), pulled 8 px left, 8 px above its box. Open, it shows a copy box laid out as a column (gap 8, top-aligned) holding the technical lines in `mono` 13, line height 1.5, wrapping (endpoint and HTTP status, OAuth error, AADSTS code and message, trace and correlation ids, UTC time), then **Copy details** (compact). Closed by default. | Try again (primary) |
| 9 | The keyring is locked | lock | "Unlock your keyring to finish" | "my-mail keeps your sign-in only in your system's keyring, and it is locked. Unlock it in the window your system shows, then continue." Note: "You signed in successfully; nothing is lost while you wait." | Continue (primary), Cancel |
| 10 | No keyring on this system | lock | "my-mail needs a keyring" | "my-mail keeps sign-ins only in a keyring that follows the freedesktop Secret Service standard, never in a file. None is running on this computer." Note: "GNOME Keyring, KWallet and KeePassXC (with Secret Service on) all work. Start or install one, then try again." | Try again (primary) |
| 11 | Signed in with a different account (while signing in again to an existing one) | warning | "That was a different account" | "This sign-in is for this account. On Microsoft's page, choose it, or "Use another account" and enter its address." Then the expected account in a box exactly as in state 5: 32 px avatar, name 14/500 `text`, "alex.morgan@example.com · Work" 13 `muted`. Note: "Nothing was changed." | Try again (primary) |
| 12 | The account was removed meanwhile (removed in Settings while its sign-in-again was in the browser) | info | "This account was removed" | "Alex Morgan was removed from my-mail while you were signing in, so the sign-in wasn't kept." (the account's display name, or its address when it has none) | Add it again (primary) |
| 13 | The keyring refused the sign-in | negative | "Couldn't save your sign-in" | "Your keyring didn't accept it, so the account wasn't added. Your Microsoft sign-in itself worked." Then the **Details** disclosure as in state 8, **closed** (chevron pointing right). Open, it shows the keyring's error with Copy details. | Try again (primary) |
| 14 | my-mail couldn't write its data | negative | "Couldn't save the account" | "my-mail couldn't write to its data on this computer; the disk may be full. The account wasn't added." Then the **Details** disclosure, **closed**, as in state 13. Open, it shows the storage error with Copy details. | Try again (primary) |

*Behaviour:*
- **States 1 and 2** wait as long as needed. There is no timeout, and the loopback listener stays
  open until the browser answers, the user cancels, or Back is pressed.
- **Cancel** stops the listener and returns to first start.
- **State 3** lasts until the folders are in, then the main window takes over with the cached
  Inbox filling.
- **State 6** retries by itself when the network comes back. It is shown only when the
  NetworkMonitor portal is available and the retry is armed. Otherwise **state 6b** is shown, which
  promises nothing and waits for Try again.
- **State 11** keeps the existing account and its stored sign-in as they were. The sign-in that came
  back is dropped. Try again reopens Microsoft's page for the expected account.
- **State 12** drops the sign-in that came back. **Add it again** starts a fresh "Add an account"
  sign-in.
- **States 13 and 14** add nothing and keep nothing:
  - the sign-in that came back is dropped;
  - in state 14, anything already written for the account is rolled back, and a sign-in already
    stored in the keyring is removed;
  - Try again starts the sign-in again.
- **State 9** holds the new sign-in in memory only:
  - **Continue** stores it once the keyring is unlocked. If it is still locked, the system's unlock
    prompt is asked for again.
  - **Cancel** drops the sign-in and returns to first start; nothing is written.
  - The sign-in is never written to a file.
- **State 10** keeps nothing, so the user signs in again after starting a keyring.

**When the organisation must approve the app** (`AADSTS65001`, `AADSTS90094` and their kin;
padding 28 32, gap 12):
- 36 px circle (`avatar` fill) with the `warning` sign, and "Your organisation needs to approve
  my-mail first" (20/600, line height 1.3);
- "Only an administrator can allow a new app for this work account. Nothing is wrong with your
  account. Send this to your IT team:" (14/1.5 `textSoft`);
- the message (`window` fill, `border`, radius 8, padding 12 14, 13/1.5 `textSoft`, selectable), as
  drawn, with the real client id in `mono` where the drawing has the placeholder:
  > Hello, I would like to use my-mail, a free and open-source mail client, with my work account. It
  > needs administrator consent in Microsoft Entra ID to sign me in and keep me signed in, read
  > my profile, read and write my mail and my calendar, send mail as me and change my mailbox settings.
  > Application (client) ID: `<client id>`
  > Thank you.
- **Copy message** (primary, 36) shows "Copied" for 2 s. **Try again** (secondary) restarts sign-in;
- below a divider: "Your IT team registered its own app?" (14/500), two fields side by side
  (gap 12): "Application (client) ID" and "Directory (tenant) ID" (labels 12 `muted`; inputs 36,
  `window` fill, `border`, radius 6, `mono` 13, placeholder `xxxxxxxx-xxxx-…` in `muted`), then **Sign in with
  these** (secondary). The client id must be a GUID. The tenant may be a GUID or a domain
  (`contoso.onmicrosoft.com`). Invalid input shows a 12 `negative` line under the field, "This
  doesn't look like an ID: it has the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx", and the button
  stays enabled (pressing it focuses the first wrong field).
- the **Back** text button, as in the states below, returns to first start.

Adding a second account: the palette ("Add an account"), Settings → Accounts ("Add an account"),
or the account context menu. It shows the same card in a dialog over the main window
(the dialog frame of §3.9).

### 3.4 Command palette (`Ctrl+K`; also `Ctrl+Shift+P`) (drawn and approved on 2026-12-22)

- A `raised` panel, 560 wide, `borderStrong`, radius 8, 72 px from the top of the window, horizontally
  centred, with no scrim. A 52 px field (18 px text) with the placeholder "Type a command or a folder…", the
  results (36 px: icon 16, name 14, 12 px `muted` words, then the keys), and a 34 px foot that says what
  `Up / Down`, `Enter` and `Esc` do here.
- **Empty**: "Recent", then "For this message" (or the folder). **Typing** finds names, other words and keys;
  the found letters are 600. A command found by another word says so ("also: trash"). Folders are "Go to
  Projects" and, with messages selected, "Move to Projects", each with its place.
- **What cannot run now** is listed last, in `faint`, with its reason in `muted` ("Select a message first",
  "Inbox keeps its name", "Nothing to undo yet"). The arrows pass over it.
- **Several messages selected**: a chip before the field ("12 messages").
- **A command that needs more** continues here: its name becomes the chip, the placeholder asks ("Until
  when?"), and a Back button appears. `Esc`, or `Backspace` in the empty field, goes back a step.
- **No match**: "No command matches “xyz”", and "Search mail for “xyz”" marked under it.
- `Esc`, `Ctrl+K` or a press outside closes it, and the focus goes back to where it was.
- The core finds, ranks and says what is available, so the palette, the menus and the keys never disagree.
- In the writing window `Ctrl+K` inserts a link (Outlook's and Word's key), so the palette is
  `Ctrl+Shift+P` there.

### 3.5 Snooze (drawn and approved on 2026-12-22)

- Where: the reading toolbar's clock button, the message menu, the palette, and `Ctrl+H`.
- A menu, 280 wide: **Later today**, **Tomorrow**, **This weekend**, **Next week**, each with its exact time
  at the far edge ("Wed 08:00"); a line; **Choose a date and time…** (§3.13). A note at the foot: "my-mail
  brings it back while it is open, or the next time it starts." The core leaves out what does not make sense
  now (Later today in the evening, This weekend on a weekend).
- The message leaves the list at once, with an Undo toast. It lives in the account's **Snoozed** folder (a
  real server folder) and comes back to the Inbox as unread, on top. In its header: "Back in Inbox tomorrow
  at 08:00", with **Change** and **Unsnooze**.

### 3.6 Focused and Other (drawn and approved on 2026-12-22)

In the Inbox folders and All inboxes only: two text tabs between the title row and the chips, 30 tall,
18 px apart, 13 px. The current tab is `text` 600 with a 2 px `accent` underline; the other is `muted`
500. A 1 px `border` line runs under them across the whole list, 10 px above the chips. "Other" carries
its unread count once new mail lands there ("Other · 3").

`Ctrl+Tab` and `Ctrl+Shift+Tab` switch from anywhere; the tabs are one `Tab` stop, where `Left` and `Right`
switch. An empty Focused says so and links to what is new in Other (§3.1). The account setting "Sort
mail into Focused and Other" (on by default when the mailbox classifies mail) hides the tabs when it is
off, and there are none during the first load.

Moving a message (M4): "Move to Other" / "Move to Focused" in the context menu, the More menu and the
palette. The toast then offers "Always for this sender" (a server-side override, so Outlook follows
too) and Undo.

Notifications (D1) are only for Focused mail when the tabs are on. Other shows a count, never a
notification.

### 3.7 Density (drawn and approved on 2026-12-22)

Comfortable or Compact, set in Settings and in the list's Sort and view menu. Values in §2.7. Compact
rows are 50 tall, with the sender and time, then the subject and its marks: no avatar and no preview,
and the unread dot stays on line 1 before the sender. Folder rows are 26. Headings, the tabs, the
chips, toolbars and the header do not change. It changes live, and the selection and scroll position
are kept.

### 3.8 Toasts, undo and undo send

**The toast** (drawn and approved on 2026-12-15, in "an account removed, with undo"):
- **Place**: bottom centre of the main window, `toastBottom` (24 px) from the window's bottom edge.
  It floats over whatever is there (the status bar, an open dialog and its scrim) and sits above
  everything.
- **Look**:
  - `raised` fill, 1 px `borderStrong`, radius 8 (`radiusCard`), `shadowPopup` (§2.9);
  - padding 10 10 10 16, gap 16, content centred vertically;
  - the message in 14 `text` (`textBase`), on one line while it fits;
  - then the action as a text button (`tx`, 32 tall) in `accent` at weight 600 ("Undo", "Try
    again", "Open draft");
  - then a 28 px dismiss icon button (`controlToastClose`) with a 10 px × glyph, named "Dismiss".
- **Width**: as wide as its content, from `toastMinWidth` (320) to `toastMaxWidth` (720). Longer
  text wraps to a second line, and the toast never truncates.
- **Errors** put a 16 px `negative` error icon before the text.
- **One at a time.** A newer toast replaces the one showing.
- **How long it stays** (WCAG 2.2.1, adjustable timing):
  - A toast with an action stays `toastDuration` (10 s). A toast without one stays
    `toastInfoDuration` (4 s). Both are multiplied by `textScale` when text is enlarged.
  - The timer pauses while the pointer is over the toast, while keyboard focus is in it, and while
    the window is not active. When the pointer or focus leaves, it starts again from the full
    duration.
  - A toast never closes on its own while it holds keyboard focus.
  - Errors stay until dismissed.
  - Reduced motion: it appears and goes without sliding (§2.8).
- **Reaching it**: `F6` includes the toast in the pane cycle while it is showing, and `Ctrl+Z` runs
  its Undo from anywhere.
- **Screen readers**: it is a status region (`role=status`, a polite live region). Errors are
  alerts (assertive).

- **Undo** is not tied to the toast. `Ctrl+Z` undoes the last action and keeps going back through
  this session's last 20 (archive, delete, move, flag, read, snooze, categories, Focused/Other).
  The toast is only the visible shortcut. **One exception: removing an account** (§3.10), which can
  be undone only while its toast is showing.
- **Undo send** (drawn and approved on 2026-12-22, M5): Send closes the writing window, and the toast
  reads "Sending “Re: Deploy window moved to…” in 10 s" with **Undo**. The number counts down each second in
  digits of one width and is read out once. Undo (or `Ctrl+Z`) reopens the writing as it was. Then
  "Sending “…”" without Undo when it takes longer than a second, and "Sent" (check) for
  `toastInfoDuration`. The delay is a setting (§3.9). Quitting with a message in its undo time sends it right
  away; offline it stays in the Outbox for the next start.
- **Other ends**: "Will send when you're back online" and "Will send when photos.zip is uploaded" (Undo);
  "Couldn't send “Site plan”: it is too large for Work." (error, Open draft, stays); "my-mail isn't sure
  “Offer for the workshop” was sent." (`warning`, Show); "Draft discarded" (Undo); "Draft kept in Drafts",
  "Draft kept on this computer" (Open).
- In the narrowest toast (320) the action and Dismiss stay at the right edge.

**The Outbox** (M5) is under Favourites only while something is in it, for all accounts together. Its list has
the messages under "Needs you" first, then "Goes by itself"; rows are 78 with whom it is for, the subject
and its state with an icon (13). The message shows a card (`pane`, `border`, radius 8, padding 14 16) with what
is wrong or what it waits for and what can be done, the best first:
- "my-mail isn't sure this was sent": Look in Sent Items again, Send again, It was sent, remove it. my-mail
  never sends twice by itself.
- "Couldn't send this message", with the reason: Edit and send, Try again.
- "Work needs you to sign in again": Sign in again.
- "Waiting for the connection"; "Waiting for photos.zip" with a progress bar and Send without the file.

`Enter`, a double click or Edit makes it a draft again; `Delete` deletes it (Undo).

- **Permanent deletion** (`Shift+Delete`, or Delete inside Deleted Items) asks first, because it
  cannot be undone:
  a dialog in the §3.9 frame (sized to its content, 440 wide) "Delete 3 messages permanently? This
  can't be undone." with **Delete** (`negative` text on a secondary button) and **Cancel** (focused
  by default). For an empty folder: "Delete the folder Plans permanently? Mail that arrives in it at the last
  moment is deleted too. This can't be undone." (The question of §3.12; the
  sentence about late mail is not on its board.)

### 3.9 Settings (drawn and approved on 2026-12-15)

**Opening and closing.**
- **Opens**: `Ctrl+,`, the Settings button in the folder pane, or the palette ("Settings").
- **Closes**: `Esc`, the Close button, or `Ctrl+,` again.
- Changes apply at once. There is no Save and no Cancel (GNOME and KDE convention), and anything
  that can be lost is undoable (§3.10).
- It reopens at the section last shown.

**The dialog frame** (shared with every modal dialog):
- **Window**: modal, inside the main window, on the scrim (§2.1 `scrimTint` + `scrim`).
- **Size**: `settingsWidth` × `settingsHeight` (880 × 600). In a smaller window it shrinks to the
  window size minus `dialogMargin` (24) on every side.
- **Position**: horizontally centred, with its top at (window height − dialog height) / 2 − 10, so
  it sits 10 px above centre (top 90 in an 800 px window).
- **Look**: `pane` fill, 1 px `borderStrong`, radius 12 (`radiusLarge`), `shadowDialog` (§2.9).
- **Header** (`dialogHeaderHeight` 52, padding 0 10 0 20, `border` below): the title "Settings" in
  `textHeading` (16/600), then a 32 px Close icon button with the 12 px × glyph.
- **Navigation** (`settingsNavWidth` 200, padding 12 10, gap 2, `border` on its right): Accounts,
  Appearance, Mail, Writing, Automatic replies, Notifications, Keyboard, About. It is as wide as its longest
  name needs, at most a third of the dialog, and scrolls when it is too low (2026-12-22).
  - Items: 32 tall (`control`), padding 0 10, radius 6, 14 `textSoft`.
  - Pointer: the `hover` overlay.
  - Selected: `selection` fill, `text`, and the 3 px `accent` bar at the leading edge
    (`selectionBar`).
  - The list is one `Tab` stop. `Up`/`Down` move the selection and show the section at once.
- **Content** (padding 22 28: `space22` `space28`; gap 6): the section title in `title` (20/600),
  then the section.

**Writing** (drawn and approved on 2026-12-22, M5):
- **Signatures**: a box (`window`, `border`, radius 8) with the list (176, 32 px rows, "Add a signature" at its
  end) and the one that is edited: its name, Delete, the formatting bar and the text (14/21).
- **Which signature goes where**: a row (42) for each account with a drop-down for new messages and one for
  replies and forwards.
- **Undo send**: Off, 5 s, 10 s (default), 20 s, 30 s.
- **Spelling** (approved without a drawing, 2026-12-22; rows of §3.19): the switch "Check spelling", on at first,
  and "Languages", a drop-down whose rows are ticked on and off: "The languages of my desktop" (the default),
  then every dictionary on this computer by its language, with its region where there are several of one. At
  least one stays on and at most four are. A missing dictionary is a quiet line under the row that says where it
  comes from; a damaged one is a `warning`.
- With no signature there is "No signatures yet" and the button that adds one; the table comes with the first.

**Notifications** (drawn and approved on 2026-12-22, D1): §3.17.

Appearance: §3.18. Mail: §3.19. Keyboard: §3.20. About: §3.21. Automatic replies: §3.22.

### 3.10 Settings → Accounts (drawn and approved on 2026-12-15)

**Top to bottom:**
- the title "Accounts";
- the note (`note`, `muted`): "The order here is the order in the folder list. Drag a row, or press
  Alt+Up and Alt+Down." It has 12 px below it, on top of the 6 px gap;
- **the account list**: a 1 px `border` line above the first row and one under every row;
- **Add an account** (primary, 36), 16 px below the list. It opens the sign-in card (§3.3) in a
  dialog on top of Settings;
- a flexible gap;
- the closing note (`note`, `muted`): "Removing an account deletes only what my-mail keeps on this
  computer: its cached mail and its sign-in in your keyring. Nothing changes on the server."

**Account row** (padding 12 10 12 8, gap 12, items centred; the `hover` overlay over the whole row,
square):

| Part | Spec |
| --- | --- |
| Grip | 12 × 16 (`gripWidth` × `gripHeight`), six 1.2 px-radius dots in `faint`. Decorative: the same reordering is in the row's menu and on `Alt+Up`/`Alt+Down`, so it is hidden from screen readers. Dragging the row (anywhere but its buttons) reorders it, and a 2 px `accent` line shows where it will land. |
| Avatar | 36 (`avatarMd`), `avatar` fill, initials 13/600 in `textSoft`. |
| Line 1 | The display name in 14/500 `text`, a space, then `<address>` in 14/400 `muted`. Ellipsised at the end. An account without a display name shows its address alone, in 14/500 `text`, without the brackets (2026-12-15). |
| Line 2 (2 px below) | 12 `muted`, the kind: "Work · Microsoft 365" or "Personal · Outlook.com". When the account signs in through its organisation's own app registration (§3.3), "· your organisation's own app registration" is added. |
| Line 3, only when the account needs signing in again (2 px more above) | A 13 px warning icon (`iconInline`), gap 6, then 12 `warning`: "Needs you to sign in again: its mail is not updating". |
| Sign in again | Only on rows that need it. A small secondary button (`buttonSmall`: 32 tall, padding 0 12, 13/500). It opens the sign-in card for that account. |
| More | A 32 px icon button with three dots (radius 1.3), named "More for this account". `Menu`, `Shift+F10` or right-click on the row open the same menu. |

**The row's menu** (`menuWidth` 230, padding 6, gap 1, `raised`, 1 px `borderStrong`, radius 8,
`shadowPopup`; it opens under the More button, right edges aligned):
- **Sign in again**: always offered (it renews the sign-in even when nothing is wrong);
- **Move up** with the `kbd` "Alt+Up", and **Move down** with "Alt+Down". They are disabled (§2.1)
  on the first and last row;
- a separator: 1 px `border`, 4 px above and below;
- **Remove from my-mail**, in `negative` (`negativeHover` under the pointer, §2.1), with the `kbd`
  "Delete": `Delete` on the current row removes it the same way (2026-12-15, the key every mail
  and file manager uses; undoable, so it does not ask).

Menu rows are 32 tall (`menuRowHeight`), padding 0 10, radius 6, 14 `text`, with the `kbd` on the
right. This is the menu style for the whole app.

**Removing an account** (undo; a question only when something would be lost):
- **Remove from my-mail** hides the account at once, from this list, the folder pane and
  Favourites. Its sync stops.
- The toast says "Removed sam.lee@example.org from my-mail. Its mail stays on the server." with
  **Undo**. The address is used because two accounts may share a name.
- **Undo** (or `Ctrl+Z` while the toast shows) brings it back exactly where it was.
- The account's cache and its keyring entry are deleted only when the toast goes without Undo:
  timed out, dismissed, replaced by a newer toast, or the app quits.
- If the app ends any other way, the account stays hidden and is deleted at the next start.
- If the account has unsent mail, changes that have not reached the server or snoozed mail, Remove asks first
  (approved without a drawing, 2026-12-22), in the confirmation dialog of §3.12: "Remove
  sam.lee@example.org?", then "2 unsent messages and 1 change that hasn't reached the server
  would be lost. Everything else stays on the server." What is 0 is left out; one is "1 unsent
  message", more are "3 changes that haven't reached the server". Snoozed mail is on the server and only its time
  is lost, so it has its own words, at the end: "Everything else stays on the server, but 4 snoozed messages won't come
  back by themselves." When it is all there is: "Your mail stays on the server, but 1 snoozed message
  won't come back by itself." The buttons are **Remove anyway** (`negative`
  text) and **Cancel** (focused; `Esc` too). After "Remove anyway" the toast with Undo comes as always.
  - Until it is known what would be lost, the account stays in the list and nothing is shown: it takes a
    moment, offline too. `Delete` again, or held down, does nothing more. Going to another section, closing Settings
    or starting a sign-in withdraws the removal: no question appears later.
  - When it cannot be found out, the account stays and the toast says "Couldn't remove
    sam.lee@example.org. It's still in my-mail; try again."
  - An account that disappears meanwhile takes its question with it.
- Removing the last account returns to first start once the toast has gone.

**Reordering** (drag, `Alt+Up`/`Alt+Down`, or the menu) applies at once and updates the folder pane.
Screen readers hear "Moved Sam Lee to position 1 of 3".

### 3.11 Not yet drawn, needed in this scope

- **Main window**: "Propose a new time".
- **Keyring and states**: the keyring locked at start-up (with accounts already added); every empty
  and error state of the writing window described above. Sign-in itself has no undrawn
  states left (§3.3: 1–14 and 6b, plus first start and the consent card).

Each one is drawn and approved before it is built.

### 3.12 Actions (M4, drawn and approved on 2026-12-22)

- **Menus.** A right-click, `Shift+F10` or the Menu key on messages: Reply, Reply all, Forward; Archive,
  Delete, Move to…, Snooze…; Mark as unread, Flag, Flag with a date…, Categories…; Move to Other, Mark as
  junk. Several messages say their number ("Archive 12 messages"). In Archive, Deleted Items and Junk Email the
  menu begins with the way out ("Move to Inbox", "Not junk"), and "Delete permanently…" is `negative`. The core
  gives the lines, so what does not apply, or does not exist yet, is not there: no dead entries. A folder's
  menu: Open, New folder inside, Rename, Delete folder; Mark all as read, Empty folder; Add to Favourites. The
  folders every mailbox has cannot be renamed or deleted.
- **More** in the reading toolbar, its right edge on the button's: Categories…, Flag with a date…; Move to
  Other, Mark as junk; Block pictures from…, Save as file…, View source.
- **View source** (2026-12-23, of approved parts only): the dialog of §3.14 with the text box of the licences (§3.21): plain text that can be
  selected and scrolled with the keys, never markup or links. A long message shows its beginning and says so. **Save as file…** asks for the
  place in the system's file chooser, under the subject and ".eml".
- **Quick actions.** The row under the pointer shows Archive, Delete and Flag (28 px) over its time, and a
  check box in place of the avatar. They act on that row only. They are for the pointer: the keys and the
  menu do the same, so they are no `Tab` stops.
- **Several messages.** `Ctrl`-click, `Shift`-click, the boxes or Select. The bar replaces the chips at the same
  height: a box (a dash while only some are selected), "12 selected", "Select all 214" (left out where large text leaves no room; the box does it too), "Clear". The reading
  pane says "12 messages selected", what they are ("5 unread · all in Inbox"), and has the actions as 40 px
  buttons and "Clear selection" (`Esc`).
- **Renaming** happens in the folder's row: the field over the name with a 2 px ring, the name selected.
  `Enter` or a click elsewhere keeps it, `Esc` does not. A refused name turns the ring `negative`, is explained
  under the field, and the field stays open. A new folder is the same field in a new row.
- **Dragging** messages: their rows at 45 %, a label beside the pointer ("Move to **Projects**"), and the
  folder in `selection` with a 1 px `accent` outline. Folders that cannot take them do not light up.
- **Two questions only**, for what cannot be undone: deleting permanently and emptying Junk Email or Deleted
  Items. 440 wide; the act in `negative` words, then Cancel, which has the focus. Everything else is undone.
- **Toasts** may have a second action before Undo ("Always for this sender"), 4 px from it.
- **Junk Email.** A bar over the message: "This is in Junk Email. Links and pictures are off." with **Not junk**.
- **The status bar** says what waits: "Offline · changes are kept and sync when you're back", "3 changes
  waiting", "Syncing 3 changes…".

### 3.13 Pickers (M4, drawn and approved on 2026-12-22)

- **All of them**: a `raised` panel under the button that opened it, centred on it and inside the window, or
  72 px from the top when that button is not on screen. The focus is in the field and stays there; `Up`, `Down`,
  `Page Up` and `Page Down` move the mark (`selection`), which screen readers hear, and that nothing was found. `Esc` goes back a step,
  then closes, and the focus returns to where it was. `Tab` stays inside.
- **Folders** ("Move to…", "Go to folder…"): the ones used last under "Recent", then the account's tree, and
  "New folder…" always in reach. Typing shows the matches with their place ("in Projects") and offers "Create
  “rep”…", which is marked when nothing matches. **New folder** asks for the name and **Inside**, which opens
  the same list with "Work (top level)" first.
- **Categories**: a box, dot and name for each; a dash and "3 of 12" when only some have it. `Enter` or a click
  turns one on or off and the picker stays open; `Space` does the same until something is typed. **New
  category…** asks for a name and one of the 25 colours, whose name is written above them. **Manage
  categories…** is a dialog: change a colour, delete (undoable), create. Microsoft does not let a category be
  renamed, so nothing offers it.
- On messages, a category is a dot and its name: the first and "+1" before the preview in the list, chips with
  a × under the subject in the reading pane.
- **Flag with a date**: Today, Tomorrow, This week, Next week and "Choose a date…"; "No date", "Clear flag". The
  header says "Flagged · due Friday 18 December" with **Change** and **Clear flag**.
- **The month**: the chosen day filled with `accent`, today's number in `accent`, days gone by in `faint`
  and not to be chosen. One `Tab` stop: arrows a day or a week, `Home` and `End` the ends of the week,
  `Page Up` and `Page Down` a month, `Enter` confirms. For snoozing also a time: three usual ones, and a field
  that takes "8", "0800" or "8:00". What was chosen is written out beside the button.

- **Flagged and Snoozed by date** (board M4Pickers): the soonest first. Flagged is in "Overdue", "Today", "Tomorrow", "This week", "Later" and
  "No date"; Snoozed in "Back today", "Back tomorrow", "Back this week" and "Back later". A week is the calendar's. The sort menu says
  "Soonest first" and "Latest first" there.

### 3.14 Keyboard shortcuts (`?`, `Ctrl+?`, `F1`; M4, drawn and approved on 2026-12-22)

A dialog, 880 × 600: the keys of the core's command list in three columns, "Find a shortcut" in its header (by
name, other word or key), and a line at the foot that points to the palette. In a smaller window, or with
larger text, it has fewer columns and scrolls with `Up`, `Down`, `Page Up` and `Page Down`.

### 3.15 The agenda and the next-meeting card (D1, drawn and approved on 2026-12-22)

Read only until phase 2. The agenda stands in the message list's place, the chosen event in the reading
pane's. Every time and countdown is the core's; the interface has no clock of its own.

**The list** (384, `pane`): "Agenda" (20/600) and the date (13 `muted`), then today and the next 7 days:
- **A day** (12/500 `muted`): "Today", "Tomorrow", "Thursday". Days without anything are left out, but today
  is always there: "Nothing today" and when the next meeting is.
- **All day**: "All day" (12 `muted`) and a 26 px bar (`selectionInactive`, radius 6) for each; more than three
  fold into "2 more", which opens.
- **A meeting**: start (13/500) over end (12 `muted`) in a 40 px column, the title (14/500), its place with a pin,
  or a camera when it is online (12 `muted`), and "Overlaps with Supplier call" with the `warning` triangle. One that is
  over has its title in 400 `muted`. "Join" (primary, 30) is there from 15 minutes before the start to the end.
- **Now**: a 2 px `accent` line with the time (12/600). The agenda opens with it a third from the top.
- Loading, offline before the first load, an error and no calendar are a page: a 32 px picture, a line (15/500),
  one that explains (13 `muted`) and "Try again" where it helps.

**The details**: a 48 px toolbar ("Mail everyone"; "Open in Outlook on the web", the icon alone where it is
narrow), then the title (22/600), when, where and how often (14 `textSoft` with a 16 px icon each), "Join" and "Copy the link",
"Mara Lindqvist invited 4 people" with a 32 px row for each and their answer, and the start of the
description (15/24, at most 600 wide). An answer is an icon and a word: Organiser, Accepted (`positive`), Maybe,
Declined, No answer yet.

**The card** (`pane`, `border`, radius 8, padding 10 12, gap 3), over the bottom bar in every view, for all accounts:
"Next · in 12 min" (12 `muted`) and "Today", the title (14/500), "10:00–10:15 · Online" (12 `muted`) and "Join" (the
same rule). A click opens the agenda at the meeting, "Today" at the present time. States: "Now · ends in 9 min";
further away "Next · 11:30"; "Supplier call overlaps"; "Nothing today" with tomorrow's first meeting; one line for "All day · Release week 2.4" and
"Nothing else today"; "As of 08:30, you're offline"; hidden while nothing is known.

**The status bar** says "Today · 5 meetings, next in 12 min" in place of the folder and its counts while the agenda
is shown.

### 3.16 Search (D1 and M6, drawn and approved on 2026-12-22)

**The box** (§3.1). With nothing typed, `Ctrl+E` shows the recent searches under it: at most eight, kept on this
computer only, each with a × and "Clear recent searches" at the end; the first is marked with `hover`. With
text the hint gives way to a × ("Clear the search").

**The results** replace the list while typing, 150 ms after the last key, over every account and folder: "Results for “budget”"
and the count, "Sort and view" (Newest first, Best match first, Show previews), the filters, then
- **People** whose name or address matches (52 px, avatar, name, address, "Mail from Mara", which becomes the From filter),
  above **Messages**; the two headings are there only when somebody was found;
- **messages** as in the list, with the folder after the time ("9 Dec · Projects"). What matched is 600 in the
  sender, the subject and the preview, which shows the part that matched. In unread mail sender and subject are 600 as a whole;
- at the end what was searched ("Searched the mail on this computer, back to 15 September.") and "Search on the server"
  (secondary, 32). What was found stays while it is searched ("Searching Microsoft…"); the rest comes under
  "On the server · 12". Offline there is no button, and the line says so.

**Filters** (26 px pills like the list's chips, wrapping): From, Date and Folder open their choices, Unread, Flagged
and Has files go on and off. One that is set shows its value ("From Nadia Torres") on `selection` with a ×; a click on it clears it.
They combine. Typed filters (`from:nadia`) set the same ones. Date: Today, Last 7 days, Last 30 days, This year, "Between two
dates…". The last opens §3.13's month with "From" and "To" over it (*not drawn; built from the
approved month*): the first day chosen, it goes on to the last; days to come can't be chosen.

**Nothing found**: "No results for “bugdet”", "Check the spelling, try fewer words, or look further back.", and
"Search on the server".

**In the message** the words have a `selection` band behind them, in the subject and in the text.

### 3.17 Settings → Notifications (D1, drawn and approved on 2026-12-22)

"New mail": the switch "Show notifications", "For new mail, and for a message that couldn't be sent." "Next
meeting": the switch "Show the next meeting", "A small card under the folders. The calendar keeps every meeting
either way." Both are on at first, apply at once and are rows as on the other pages (§3.9). With the first off
the choice below is disabled and keeps its value; with the second off the card is gone and leaves no gap.

"What notifications show", between them, a choice that applies at once: "Sender, subject and first line" (the default),
"Sender only", "Only that there is new mail", each with a line that says when it is good (12 `muted`). A round 16 px
mark: a 1.4 px `muted` ring, `accent` with a 6 px `pane` dot when chosen.

### 3.18 Settings → Appearance (M7, drawn and approved on 2026-12-22)

**A setting** (all pages): its name 14 `text`, a note 12 `muted` under it, its control at the right edge, a `border` line below.
When less than 220 is left for the words, the control goes below them. A group starts with a 14/600 heading and a note.

- **Theme**: three pictures (132 × 54) of the app in it: System (half dark, half light), Light, Dark; the chosen one has a 2 px `accent`
  ring. Under them what System gives now: "Your desktop is dark now, and my-mail follows it."
- **Accent colour**: System (a wheel of four colours) and the ten of §2.3 as circles; the name of the chosen one beside "Accent colour".
- **Density**, **Text size** (− 100 % +, 90 to 150), **Motion** (System, Reduced, Full), **Use the desktop's title bar**.

Everything applies at once, in this dialog too.

### 3.19 Settings → Mail (M7, drawn and approved on 2026-12-22)

- **Reading**: Show as conversations, Show previews (switches), Mark as read ("When I open it", "After 3 seconds", "Only when I mark
  it"), and what opens after archiving, deleting or moving.
- **Focused and Other**: a switch for each account that has them. my-mail does the sorting into tabs itself, so it works offline too.
- **Pictures from the internet**: "Allowed senders" with their number and Show. That page has a way back, a search field once there are many,
  and for each sender the name, the address, the day and Remove (Undo in the toast). Without any it says how to add one.
- **Mail on this computer**: how long text and files are kept (1 month, 3 months, 1 year, everything; first 3 months), and what they take with Free up
  space. When the disk is nearly full a `warning` line says so. After Free up space only later mail is fetched ahead, so the note reads "Mail that came
  after you freed up space opens without a connection." until another time is chosen, or the freed mail is older than the time kept (2026-12-23).
- **Links to mail addresses**: "Show me how" (§3.23).

### 3.20 Settings → Keyboard (M7, drawn and approved on 2026-12-22)

A search field, then every command with a key, in the groups of §3.14 in one column. What is found is bold; when another word of the command
was found the row says it ("also: mark"). The sentence above leads to the palette, which has the commands without a key. The keys cannot be changed.

### 3.21 Settings → About (M7, drawn and approved on 2026-12-22)

The app mark, the version with Copy details; "**Nothing is tracked.** my-mail has no server…"; the licence, the source code, a report, and what it is made
with. "Show their licences" has a list (250) with the text beside it; in a narrow dialog the text is below. The browser is opened by the core only.

### 3.22 Settings → Automatic replies (M7, drawn and approved on 2026-12-22)

- **Accounts** as tabs, with a dot where the replies are on; none with one account.
- **When**: Off, On, Between two dates. The dates open the pickers' month (days before today cannot be chosen), a time the half hours, where any
  other can be typed; the time zone opens a search.
- **What it says**: the writing window's editor without pictures, for "Your organisation" and "Everyone else"; a personal account has one text.
  For everyone else: who gets it (anyone, my contacts, nobody) and "Copy the other text". With nobody a sentence takes the text's place.
- **Foot**: "Turn on" or "Save changes", Discard changes, and a line that says what is true at Microsoft now. This is the only page with a Save: other people
  read the text, and half of a sentence must not go out.
- **States**: getting them; couldn't get them, not allowed by the organisation (a page, never a form that may be wrong); offline (the form as it was,
  resting, with the time); couldn't turn on (the text is kept, Try again); nobody outside gets it; the end is before the start (the focus goes to the
  dates).

### 3.23 Reminders and links to mail addresses (M7, drawn and approved on 2026-12-22)

Bars over the list, where "Sign in again" is (§3.1), in its style, with an `accent` icon and an outlined button. In a narrow list or with large
text the buttons go below the words.

- **"Automatic replies on until Thu 08:00"** with "Turn off", which works at once (Undo in the toast). The words lead to the page. With several
  accounts "Automatic replies are on in Work and Personal." with "Show". It cannot be dismissed: it stays while people get them.
- **"Open mail links from other apps in my-mail?"** with "Show me how" and × ("Don't ask again"): once, after the first day, and never when a link has already come.

**"Show me how"** (520): that the desktop decides, three steps, the command with Copy (whole, it wraps), "Try a mail link" and Done.

**A link opened** fills the writing window. Without an account the first start says "Your message to … opens when an account is added." When the link wanted to
attach a file, a bar over the text says that my-mail doesn't let links do that.

### 3.24 The first days, crashes and the folder pane's menus (M7, drawn and approved on 2026-12-22)

- **Faster with the keyboard**: a card (360) under "Select a message to read it" with five keys, "All shortcuts" and "Got it". It is gone for good after "Got it" or
  when three of the five were used.
- **After a crash**: a draft that was open opens again with "my-mail stopped unexpectedly. This is your text as of 09:51.", which goes when typing goes on.
  Several: a toast that stays, "my-mail stopped unexpectedly. 3 drafts were open." with "Open them". Mail that waits: "1 message is still
  waiting to send" with "Show".
- **Changed on another device too**: a `warning` bar over the text with "Show the other" and "Keep this one", which stays until one is chosen.
- **Menus**: an account (Collapse, Mark all as read, New folder… · Automatic replies…, Sign in again · Move up, Move down · Account settings…), a favourite
  (Open, Mark all as read · Move up, Move down · Show in its account, Remove from Favourites), All inboxes (Open, Mark all as read), the empty space (New
  folder in Work…, Add an account). What cannot be done now rests, so a menu always has the same lines.
- **Sort and view**: by Date, From ("To" in Sent Items and Drafts) or Subject.

### 3.25 Long conversations (M7, drawn and approved on 2026-12-22)

From ten messages on. Under the subject "34 messages · 2 unread · Jonas, Mara, Priya and 5 more" and, at the right, "Oldest first". The unread ones are open; the last
two read ones and the very first are lines; what is between them is one dashed line (36): "Show 29 more messages, 24 November to 13 December".
Offline, a line below says how many aren't on this computer yet. In the list the first five show, then "Show 29 more".

When all are shown, the lines stand under the list's date headings (12/500 `muted`, padding 2 0). The days of this week at the top have none, as drawn: their
lines say "Today 08:55" or "Mon". Up and Down go through the lines, Right opens one, Left folds it again. "Oldest first" turns this conversation round and
becomes "Newest first"; the next one begins with its newest again, because a short conversation has no button to turn it back.

### 3.26 A message in its own window (M7, drawn and approved on 2026-12-22)

Double click, `Ctrl+O` or "Open in its own window". The reading pane under a title bar with the subject; 900 × 680 at first, then as the last one was left; at
least 480 × 360. Several can be open; one that is open already comes to the front. `Ctrl+W` and `Esc` close it. After Archive, Delete or Move here it closes, and the
toast is in the main window (Undo brings back the message, not the window); when that happened elsewhere it stays and says so. Reply opens in it.

Its keys are those of what is done with a message, New mail, Undo and zoom. The palette (`Ctrl+K`) and the list of keys (`?`) open in it too and
have only what works there: the commands and "Move to Projects", not the folders, settings and search of the main window (2026-12-23).

---

## 4. Keyboard

Shortcuts are the core's command list (ARCHITECTURE §9). This table is what it must contain. Where
Outlook and a Linux convention collide, Outlook wins when misfiring it is harmless; otherwise the
Linux convention wins. Single-letter keys are not used, except `?`, so that typing never triggers
actions.

### 4.1 Main window

| Keys | Action | Source / note |
| --- | --- | --- |
| `Ctrl+N`, `Ctrl+Shift+M` | New mail | Outlook |
| `Ctrl+R` | Reply | Outlook |
| `Ctrl+Shift+R` | Reply all | Outlook |
| `Ctrl+F` | Forward | Outlook (find is `Ctrl+E`) |
| `Ctrl+E`, `F3` | Search | Outlook |
| `Delete` | Delete (to Deleted Items, undoable) | Outlook |
| `Shift+Delete` | Delete permanently (asks) | Outlook |
| `Backspace` | Archive | Outlook 2016+ |
| `Ctrl+Shift+V` | Move to folder… | Outlook |
| `Insert` | Flag / clear flag | Outlook |
| `Ctrl+Q` | Mark as read | Outlook. A misfire is harmless, while Linux's "quit" misfiring for an Outlook user would not be. Quit is the window's Close or the palette. |
| `Ctrl+U` | Mark as unread | Outlook |
| `Ctrl+H` | Snooze… | our choice (no Outlook key; "hold") |
| `Ctrl+Z` | Undo the last action (repeatable, 20 deep). It also works in Settings, where it undoes an account removal while that toast shows | universal |
| `Ctrl+K`, `Ctrl+Shift+P` | Command palette | owner-approved; VS Code |
| `Ctrl+1` / `Ctrl+2` | Mail / Calendar | Outlook |
| `Ctrl+Shift+I` | Go to Inbox | Outlook |
| `Ctrl+Y` | Go to folder… | Outlook |
| `Ctrl+Shift+E` | New folder | Outlook ("Create a folder") |
| `Ctrl+O` | Open in its own window | Outlook |
| `Ctrl+W` (in a message's window) | Close it; `Esc` too | every desktop |
| `F2` (on a folder) | Rename it | Outlook, file managers |
| `Delete` (on a folder) | Delete it (to Deleted Items, undoable) | file managers; Outlook has only `Shift+F10`, `D` |
| `Ctrl+B` | Hide / show the folder list | VS Code (no Outlook key; `Alt+F1` is the launcher on Linux desktops) |
| `F6` / `Shift+F6` | Next / previous pane (folders → list → reading → header → the toast while one shows) | Outlook, GNOME |
| `F9`, `F5` | Sync now | Outlook `F9` |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Focused ↔ Other | tab convention |
| `Ctrl+.` / `Ctrl+Shift+.` | Next / previous message, from anywhere | Outlook `Ctrl+.` (its `Ctrl+,` is Settings here) |
| `Ctrl+,` | Settings (open; pressed again in Settings, close) | Linux convention |
| `?`, `Ctrl+?`, `F1` | Keyboard shortcuts | Outlook on the web, GNOME |
| `Ctrl++`, `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom the message body | browsers: `+` is `Shift` with `=` on many keyboards, and works without it |
| `Esc` | Close the open popup; in search, clear it and return to the list; in the reading pane, return to the list | |

**In the list**: `Up`/`Down` move, `Home`/`End`, `Page Up`/`Page Down`, `Shift+arrows` extend the
selection, `Ctrl+Space` toggles a row, `Ctrl+A` selects all, `Enter` moves focus to the reading
pane (or opens a draft), `Right`/`Left` expand/collapse a conversation, `Space`/`Shift+Space`
page the reading pane, `Menu`/`Shift+F10` opens the context menu. `Right` on an open conversation goes to
its first message, `Left` on a message inside goes back to the conversation.

**In the folder pane**: `Up`/`Down`, `Home`/`End` move without opening anything; `Right` expands, then
goes to the first folder inside; `Left` collapses, then goes to the parent; `Enter` opens the folder
and moves focus to the list, `Space` opens it and stays; on an account both expand and collapse;
`Menu`/`Shift+F10` context menu.

**On a splitter**: `Left`/`Right` move it 10 px, `Home`/`End` to the narrowest and widest, `Enter` (or a
double-click) back to the first width.

**In the reading pane**: arrows and `Page Up`/`Page Down`/`Space` scroll, `Tab` walks the header,
invitation buttons, pictures bar, attachments and links. `Esc` returns to the list.

**In the agenda**: `Up`/`Down`, `Page Up`/`Page Down`, `Home`/`End` move between events; `Enter` goes to the
details (and opens "2 more"); `Esc` there returns.

**In search**: from the box `Down` goes to the results (as does `Enter`, once they are there; before that it searches at once),
and `Up` on the first result goes back. `Enter` on a message goes to it, on a person takes "Mail from Mara". `Esc` closes the
search from both. The filters are one `Tab` stop: `Left`/`Right`, `Enter` or `Space` sets or clears, `Delete` clears. In the recent
searches `Up`/`Down` move, `Enter` searches, `Delete` removes one; the focus stays in the box.

**In menus and the palette**: `Up`/`Down`, `Enter`, `Esc`. In menus only: `Home`/`End` go to the ends,
`Tab`/`Shift+Tab` go on and back like the arrows, first letters jump.

**In Settings** (§3.9):
- `Esc` closes it; inside an open menu, the first `Esc` closes the menu.
- The navigation is one `Tab` stop: `Up`/`Down` change the section at once, and `Home`/`End` go to
  the first or last.
- `Tab` and `Shift+Tab` cycle inside the dialog and never leave it.

- On the pages `Tab` goes from setting to setting; arrows choose in a group (theme, accent, density), `Space` or `Enter` turns a switch, `Up`/`Down` and
  `+`/`-` change the text size. A page inside a page (allowed senders, licences) has "Back" as its first stop; `Esc` closes Settings there too.

**In a long conversation**: `Enter`, `Space` or `Right` on the dashed line shows the messages.

**In the account list** (Settings → Accounts):
- The list is one `Tab` stop. `Up`/`Down` move between accounts.
- **`Alt+Up` / `Alt+Down` move the focused account up or down** (the order of the folder pane). The
  same keys are shown in its menu, and focus stays on the moved account.
- `Menu`, `Shift+F10` or `Enter` open the account's menu.
- `Tab` from a row reaches its "Sign in again" button (when shown) and its More button, then
  "Add an account".
- `Ctrl+Z` undoes a removal while its toast shows.

### 4.2 Writing window

| Keys | Action | Source |
| --- | --- | --- |
| `Ctrl+Enter`, `Alt+S` | Send | Outlook |
| `Ctrl+W` | Close and keep the draft | Linux convention (`Esc` only closes popups, never the window) |
| `Ctrl+S` | Save the draft now | universal |
| `Ctrl+Shift+D` | Discard the draft (undoable) | Gmail |
| `Ctrl+Shift+A` | Attach a file… | our choice |
| `Ctrl+Shift+C` / `Ctrl+Shift+B` | Show Cc / Bcc | Gmail |
| `Ctrl+B` / `Ctrl+I` / `Ctrl+U` | Bold / italic / underline | universal |
| `Ctrl+K` | Insert or edit a link | Outlook, Word |
| `Ctrl+Shift+8`, `Ctrl+Shift+L` | Bulleted list | Gmail/Docs, Outlook |
| `Ctrl+Shift+7` | Numbered list | Gmail/Docs |
| `Ctrl+Shift+9` | Quote | Gmail |
| `Ctrl+\` | Clear formatting | Gmail (`Ctrl+Space` is the input-method switch on many Linux setups) |
| `Ctrl+Shift+V` | Paste without formatting | browsers, GNOME |
| `Menu`, `Shift+F10` | The menu of the text, the word or the picture at the cursor | universal |
| `Ctrl+Z` / `Ctrl+Shift+Z`, `Ctrl+Y` | Undo / redo typing | universal |
| `Ctrl+Shift+P` | Command palette | |

### 4.3 Focus order

- **Main window, at start:** the message list, on the selected (or first) row.
- **`Tab` order:** header (folder toggle → search → window buttons) → folder pane (New mail →
  Favourites and folders as one tree, a single tab stop → next-meeting card → Mail → Calendar →
  Settings) → its splitter → list (Select → Sort and view → Sign in, while the bar shows →
  Focused/Other (one tab stop) → chips (one tab stop, arrows move
  between them) → rows (one tab stop, arrows inside)) → its splitter → reading pane (toolbar, one tab stop with
  arrows inside → sender → invitation buttons → pictures bar buttons → attachments → links in the
  body) → status bar links.
- **Search:** box → its × → Sort and view → filters → results → "Search on the server".
- **Agenda:** one tab stop for the list, then the details: toolbar → Join → Copy the link → the text when it scrolls. The
  next-meeting card is three: the card, "Today", "Join".
- **`F6`** jumps between panes and remembers where focus was in each.
- **Writing window:** To (or the text when it is known whom it is for) → Cc → Bcc → Subject → text →
  signature → "Show quoted text" → formatting bar (one tab stop, arrows inside) → attachments → action bar
  (Send → Attach → Discard) → From → Signature. A question before sending takes the focus.
  `Shift+Tab` goes back.
- **Popups and dialogs** take focus when they open and return it to where it was when they close.
  The palette's input has focus. Confirmation dialogs focus the safe button.
- **Settings:** it opens with focus on the selected section in the navigation (Accounts the first
  time). The `Tab` order is navigation → the section's controls in reading order → Close, then
  round again. Focus stays inside while it is open. On closing, focus returns to what opened it
  (the Settings button, or the control that had focus when `Ctrl+,` was pressed). A dialog opened
  from Settings ("Add an account", a confirmation) returns focus to the control in Settings that
  opened it.
- **Toast:** while one shows, `F6` includes it after the last pane. `Tab` inside it goes action →
  Dismiss. When it goes away while focused, focus returns to where it came from.
- **Focus is shown** with a 2 px `focusRing` whenever focus came from the keyboard, and never for
  mouse clicks (`:focus-visible` behaviour).
- **A click on a button does not move the focus** (2026-12-15): text buttons, icon buttons, toolbar
  and window buttons act on click and leave the keyboard focus where it was, as toolbar buttons do
  in the file and mail apps users know and as browsers do for buttons on Linux. `Tab` still
  reaches every enabled button; disabled controls are skipped by `Tab` and reported disabled.
  Fields, lists and the tree take focus on click, because typing and arrows go there next.

---

## 5. Accessibility

- **Roles and names.** Every control sets `Accessible.role` and `Accessible.name`. Icon buttons
  use their tooltip text as the name ("Archive", "Close and keep the draft", "Remove Mara
  Lindqvist"). Toggles report checked state, and their name follows state ("Hide the folder list" /
  "Show the folder list"). The folder pane is a tree, the list is a list, the toolbars are
  toolbars, the status bar is a status bar, the pictures bar and toasts are status regions, error
  toasts are alerts. Menus and small panels have a name of their own (`Menu.name`, `PickerPopup.name`), a
  number that steps is a spin button with its value and its ends, what opens in place says expanded or
  collapsed, and what cannot be chosen now says so.
- **Rows speak in one sentence.** For example: "Unread. Priya Raman. Invitation: Q1 planning. 09:58.
  Meeting invitation, has attachments." The order is state, sender, subject, time, then extras. The
  description is the row's place and the preview: "3 of 159. Let's plan the first quarter." Qt 6.12 can
  not give a screen reader the size of a list of which only the rows on screen exist (Orca counts those,
  "8 items", when the list is entered), so the row says it. While the keys are on a row its place stays as
  it was read; new mail would have it read out again. Conversations and folders say expanded or collapsed.
- **Nothing hidden in a row has words.** Orca puts a tree's row together from everything in it, seen or
  not: what is hidden there is ignored (`Accessible.ignored`), not only invisible.
- **Announcements** (`Accessible.announce`, Qt 6.8+): toasts (polite; errors assertive), sync state
  changes (polite, de-duplicated), search result counts. The undo-send countdown is announced
  once: "Sending in 10 seconds. Press Control Z to undo."
- **Not by colour alone.** Unread: weight and dot. Selected: fill and accent bar/outline. Flagged, importance and errors: icon plus text. Focus: ring. Links in bodies: underlined.
- **Contrast** as in §2.2, checked by `theme_contrast` for both themes (default accent; every accent
  once the accent setting exists). Higher
  contrast follows the portal.
- **Targets**: every pointer target is at least 24 × 24 (WCAG 2.2 AA 2.5.8). Ours are 32 or more,
  except the recipient-chip remove button, which is drawn at 20 and has a 24 px hit area.
- **Keyboard**: everything in §4. No keyboard trap: the HTML body view hands `Tab` back to the app
  after its last link.
- **Tooltips** appear after 600 ms on hover and on keyboard focus, stay while pointed at, and close
  with `Esc` (WCAG 1.4.13). They include the shortcut.
- **Dialogs** (Settings and every modal dialog) have `Accessible.role` Dialog, with the header
  title as their name.
  - **Focus**: they trap focus (`Tab` cycles inside; the window behind is inert to the pointer and
    the keyboard), set focus on open (§4.3), return it on close, and close with `Esc`.
  - **Settings navigation**: it is a page-tab list (`Accessible.PageTabList`, items
    `Accessible.PageTab` with "selected" state), and the content is the page of the selected tab. A
    section change is announced with the section title.
  - **Account rows** speak as "Alex Morgan, alex.morgan@example.com, Work, Microsoft 365", adding
    ", needs you to sign in again" when it applies. Reordering announces the new position.
  - **The grip** is hidden from screen readers (decorative; §3.10).
- **Time**: every timed thing can be extended or reversed. Undo send is a setting up to 30 s or
  off. Toasts last 10 s (4 s without an action), longer with larger text. They pause while hovered,
  focused or while the window is inactive, never close while they hold focus, and `F6` reaches them.
  `Ctrl+Z` works after a toast has gone, except for an account removal, which is final once its
  toast has gone.
- **Motion and size**: reduced motion (§2.8). Text size 90–150 % (§2.10), and the layout reflows
  with no clipped text (rows grow with the type).
- **Checked with Orca** on GNOME and on KDE Plasma (Wayland), keyboard only, in light and dark,
  before a screen is called done.

---

## 6. Words

**English only, for good** (the owner's rule, 2026-12-15). There are no translations and no other
languages, so there is no localisation layer and no room left for text expansion.

- **British spelling**, as drawn and as in the project's docs: Favourites, colour, organisation,
  minimise.
- **Sentence case** everywhere: buttons, titles, menu items, tabs ("Reply all", "Move to folder…").
- **Plain words, no jargon.** "Sign in again", not "token expired". "Pictures", not "remote
  content". "Couldn't reach Microsoft", not "HTTP 503". Technical detail goes under "Details" with
  "Copy details".
- **Buttons are verbs** that say what will happen ("Copy message", "Sign in with these"). "OK" and
  "Yes/No" are not used.
- **An ellipsis (…)** marks commands that ask for more input before acting ("Move to…", "Snooze…").
- **Errors** say what happened, then what to do, in at most two short sentences, and never blame the
  user.
- **Product words follow Outlook**: Inbox, Focused, Other, Archive, Junk Email, Deleted Items,
  Favourites, Flag, Categories, Snooze. Folder and category names are the server's data and are
  shown exactly as the server gives them, even when the mailbox's language isn't English.
- **Our name** is "my-mail", always lower case.
- **Accounts** are named by display name and address together ("Alex Morgan
  <alex.morgan@example.com>") wherever they are listed. A message that must be unambiguous uses the
  address alone ("Removed sam.lee@example.org from my-mail."). Their kind is "Work" or "Personal",
  then the service, "Microsoft 365" or "Outlook.com".
- **Waiting** is said with the thing waited for and an ellipsis ("Waiting for Microsoft…", "Getting
  your folders…"), never "Loading…" or "Please wait".
- **The keyring** is "your system's keyring" to users. The standard is named only where it helps
  fix the problem ("the freedesktop Secret Service standard"), together with programs that provide
  it.
- **Reassurance is explicit** where users fear loss: "Nothing was added.", "nothing is lost while you
  wait", "Its mail stays on the server.", "Nothing changes on the server."

New strings in the drawings of 2026-12-15 (exact, with their place):

| Where | Strings |
| --- | --- |
| Sign-in (§3.3) | "Back", "Finish signing in in your browser", "Waiting for Microsoft…", "Didn't see a page? Open it again", "Copy the link to use another browser", "Couldn't open your browser", "Try the browser again", "Getting your mail…", "Getting your folders…", "Sign-in was cancelled", "This account is already in my-mail", "Go to it", "Add another account", "You're offline", "Your organisation's rules don't allow signing in from here", "Couldn't sign in", "Details", "Copy", "Copy details", "Unlock your keyring to finish", "Continue", "my-mail needs a keyring", plus the paragraphs and notes quoted in §3.3 |
| Sign-in, more states (§3.3, 11–14 and 6b) | "That was a different account", "This sign-in is for this account. On Microsoft's page, choose it, or "Use another account" and enter its address.", "Nothing was changed.", "This account was removed", "<name> was removed from my-mail while you were signing in, so the sign-in wasn't kept.", "Add it again", "Couldn't save your sign-in", "Your keyring didn't accept it, so the account wasn't added. Your Microsoft sign-in itself worked.", "Couldn't save the account", "my-mail couldn't write to its data on this computer; the disk may be full. The account wasn't added.", "Connect to the internet, then try again." |
| Settings (§3.9) | "Settings", "Close", "Accounts", "Appearance", "Mail", "Writing", "Notifications", "Keyboard" |
| Settings → Accounts (§3.10) | "The order here is the order in the folder list. Drag a row, or press Alt+Up and Alt+Down.", "Work · Microsoft 365", "Personal · Outlook.com", "· your organisation's own app registration", "Needs you to sign in again: its mail is not updating", "Sign in again", "More for this account", "Move up", "Move down", "Remove from my-mail", "Add an account", "Removing an account deletes only what my-mail keeps on this computer: its cached mail and its sign-in in your keyring. Nothing changes on the server." |
| Toast (§3.8) | "Removed <address> from my-mail. Its mail stays on the server.", "Undo", "Dismiss" |
| Error toasts for accounts (§3.8, §3.10; written 2026-12-15 by the rule above, not drawn: the drawn error toast with other words) | "Couldn't move <address>. The list is back as it was.", "Couldn't remove <address>. It's still in my-mail; try again.", "Couldn't finish removing <address>. my-mail finishes it the next time it starts.", "Couldn't bring back <address>. It stays removed." |

New strings in the drawings of 2026-12-22 (exact), and the few written to go with them:

| Where | Strings |
| --- | --- |
| The list (§3.1, §3.6) | "Focused", "Other · 3", "You're all caught up", "New mail shows up here.", "Nothing in Archive", "No unread messages", "Show all", "Nothing in Focused", "3 new in Other", "Sign in again to keep Work up to date.", "Sign in" |
| The list, not drawn | "No flagged messages", "No messages to you", "No messages with files"; the Sort and view menu: "Sort by", "Date", "From", "Subject", "Newest first", "Oldest first", "A to Z", "Z to A", "Show as conversations", "Show previews", "Density", "Comfortable", "Compact"; for screen readers, a row not read yet: "Getting this message…" |
| The list, when its data can't be read, and Other when empty (not drawn) | "Couldn't show Inbox", "my-mail couldn't read its data on this computer.", "Try again"; "Nothing in Other"; "Show Other" (nothing new there) |
| A row's fallbacks (not drawn) | "(No subject)", "(Unknown sender)", "(No recipients)", "To: Alex, Sam and 4 more" |
| The status bar's further states (not drawn) | "Synced", "Synced 5 min ago", "Synced 3 h ago", "Synced yesterday", "Synced 2 days ago"; " · trying again in 5 min" (or "in 2 h", or without a time) after any of: "Couldn't update Work", "Work has no mailbox my-mail can reach", "Work doesn't let my-mail read its mail: your organisation decides that", "Work's mailbox is full", "Unlock your system's keyring to update Work", "Couldn't use the sign-in of Work", "Couldn't save mail on this computer: the disk may be full" |
| Said to screen readers when a list was filtered, sorted or switched | "12 conversations", "1 message", or the empty list's title |
| The folder pane, not drawn | "Open", "Expand", "Collapse", "Add to Favourites", "Remove from Favourites" |
| The reading pane (§3.1, M3) | "3 messages selected", "Couldn't load this message.", "Microsoft didn't answer as expected. Trying again usually helps.", "Try again", "Copy details", "Downloading… 4.1 of 12 MB", "Couldn't download.", "3 KB · my-mail doesn't open programs", "Save all", "3 messages", "You accepted", "Change", "This meeting was cancelled", "Remove from calendar"; and, undrawn: "You said maybe", "You declined", "Getting this message…" (for screen readers), "Block pictures from Priya", "Copied" |

- **Numbers** are digits. Sizes are "212 KB", "18.4 MB".
- **Dates and times:** the *conventions* follow the system locale (`LC_TIME`): 12- or 24-hour clock,
  day-before-month or month-before-day, and the first day of the week (agenda, date picker). The
  *words* are always English: "Today", "Yesterday", "Mon", "December". So en_US gives "Dec 12,
  2:00 PM", and de_DE or en_GB give "12 Dec, 14:00". Formatting is done in Rust from the locale's
  conventions, never from a translated name table.

Actions, pickers and the palette (M4):

| Where | Strings |
| --- | --- |
| The selection (§3.12) | "12 selected", "Select all 214", "Clear", "12 messages selected", "5 unread · all in Inbox", "Clear selection" |
| Questions (§3.12) | "Delete 23 messages permanently?", "Delete 23 messages", "Cancel" |
| Over a message (§3.12, §3.13) | "This is in Junk Email. Links and pictures are off.", "Not junk", "Back in Inbox tomorrow at 08:00", "Change", "Unsnooze", "Flagged · due Friday 18 December", "Clear flag" |
| Folders (§3.13) | "Find a folder", "Recent", "New folder…", "Create “rep”…", "No folder matches “Offsite 2027”.", "New folder", "Name", "Inside", "Work (top level)", "Create and move", "There is already a folder called Clients here." |
| Categories (§3.13) | "Find or create a category", "New category…", "Manage categories…", "3 of 12", "all 12", "Colour: teal", "Outlook has the same 25 colours.", "Create and add", "Categories in Work", "They are kept in your mailbox, so Outlook shows the same ones." |
| Times (§3.5, §3.13) | "Later today", "Tomorrow", "This weekend", "Next week", "Choose a date and time…", "Today", "This week", "Choose a date…", "No date", "Flag with a date", "Time", "Due Friday 18 December" |
| The source and the file (§3.12) | "Message source", "This is the beginning of a long message. “Save as file…” has all of it.", "Couldn't load the source", "Try again", "The message is saved.", "Couldn't save the message. The disk is full." |
| Flagged and Snoozed (§3.13) | "Overdue", "Today", "Tomorrow", "This week", "Later", "No date", "Back today", "Back tomorrow", "Back this week", "Back later", "Soonest first", "Latest first" |
| Palette and shortcuts (§3.4, §3.14) | "Type a command or a folder…", "Until when?", "No command matches “xyz”", "Search mail for “xyz”", "Keyboard shortcuts", "Find a shortcut", "Everything else is in the command palette: press Ctrl+K and type what you want to do." |
| Not drawn, written by the same rules | "No category matches “x”.", "No shortcut matches “x”.", "Give the folder a name.", "Give the category a name.", "There is already a category called Travel.", "Type a time like 08:00.", "Choose a time that is still to come.", "The name is too long.", "No time matches “x”", "Due today", "Due tomorrow" |

Writing and sending (M5):

| Where | Strings |
| --- | --- |
| The writing window (§3.2) | "New message", "Close and keep the draft", "Send", "Attach", "Discard draft", "Open in its own window", "From", "Signature", "No signature", "Edit signatures…", "To", "Cc", "Bcc", "Subject", "14 more", "Show quoted text", "Hide quoted text" |
| The text (§3.2) | "Bold", "Italic", "Underline", "Bulleted list", "Numbered list", "Quote", "Link", "Picture", "Text colour", "Automatic", "Clear formatting", "More formatting", "Text", "Address", "Insert link", "Edit", "Copy", "Remove link", "Fit to the text", "Small", "Original size", "Describe the picture…", "Send as an attachment", "Cut", "Copy", "Paste", "Paste without formatting", "Select all", "Add to dictionary", "Ignore", "Remove from dictionary" |
| Not drawn, written by the same rules | "Change link", "Edit the link", "This isn't an address a link can have", "What the picture shows, for people who can't see it", "Done", "Select a message to see what it waits for", "Drop to attach 1 file", "None" (no signature) |
| Settings → Writing (§3.9) | "Signatures", "Add a signature", "Name", "Delete this signature", "Which signature goes where", "New messages", "Replies and forwards", "Undo send", "How long a message waits after Send, so that it can be taken back.", "No signatures yet", "Your name and contact details, added below what you write.", "Spelling", "Words that my-mail doesn't know get a line under them while you write. Right-click one for suggestions. Nothing you write leaves this computer for it.", "Check spelling", "Languages", "The languages of my desktop", "None installed", "None of these", "A word is right when one of them knows it.", "There is no dictionary for Turkish on this computer. Your software centre has them, under “hunspell”.", "Flatpak installs those of the languages it is set to.", "The dictionary for Turkish is damaged, so it is not used.", "Couldn't keep your dictionary. The change lasts until my-mail is closed." |

The agenda, search and notifications (D1, M6):

| Where | Strings |
| --- | --- |
| Agenda (§3.15) | "Agenda", "Today", "Tomorrow", "All day", "2 more", "Join", "Online", "Room 4 and online", "Online · not answered yet", "Overlaps with Supplier call", "Nothing today", "The next meeting is tomorrow at 09:30.", "Your agenda isn't on this computer yet", "It loads when you're back online.", "Try again" |
| An event (§3.15) | "Mail everyone", "Open in Outlook on the web", "Today, 10:00–10:15 · in 12 min", "Online, Microsoft Teams", "Every weekday", "Copy the link", "Copied", "Mara Lindqvist invited 4 people", "You", "Organiser", "Accepted", "Maybe", "Declined", "No answer yet" |
| The card (§3.15) | "Next · in 12 min", "Next · 11:30", "Now · ends in 9 min", "Supplier call overlaps", "All day · Release week 2.4", "Nothing else today", "Nothing today", "Tomorrow 09:30 · Online", "As of 08:30, you're offline" |
| Search (§3.16) | "Recent searches", "Clear recent searches", "Clear the search", "Results for “budget”", "People", "Messages", "Mail from Mara", "From", "Date", "Folder", "Unread", "Flagged", "Has files", "From Nadia Torres", "Today", "Last 7 days", "Last 30 days", "This year", "Between two dates…", "Searched the mail on this computer, back to 15 September.", "Search on the server", "Searching Microsoft…", "On the server · 12", "You're offline, so only the mail on this computer was searched.", "No results for “bugdet”", "Check the spelling, try fewer words, or look further back.", "5 results for “budget”", "Esc goes back to Inbox" |
| Notifications (§3.17) | "What notifications show", "Sender, subject and first line", "The most useful on your own desk", "Sender only", "For a shared screen", "Only that there is new mail", "Nothing about the message or the account" |
| Not drawn, written by the same rules | "Select a meeting to see its details", "This meeting isn't in your calendar any more.", "Loading your agenda…", "Couldn't load your agenda", "No calendar", "Newest first", "Best match first", "Nobody in these results", "No folder in these results", "Between two dates", "Show results", "Remove budget" |

Settings, automatic replies and what is around them (M7):

| Where | Strings |
| --- | --- |
| Appearance (§3.18) | "Theme", "System", "Light", "Dark", "Your desktop is dark now, and my-mail follows it.", "Accent colour", "From your desktop", "Density", "How close the rows of the lists are.", "Text size", "For the whole window. Ctrl + and − change only the message.", "Motion", "Reduced", "Full", "System follows your desktop's setting.", "Use the desktop's title bar", "The window buttons move there; the header keeps the search." |
| Mail (§3.19) | "Reading", "Show as conversations", "Messages and their answers are one row in the list.", "Show previews", "Mark as read", "When I open it", "After 3 seconds", "Only when I mark it", "After archiving, deleting or moving", "Open the next message", "Open the previous message", "Open nothing", "Pictures from the internet", "Allowed senders", "Mail on this computer", "Keep text and files for", "Newer mail opens without a connection.", "Mail that came after you freed up space opens without a connection.", "Space used", "Free up space", "Links to mail addresses", "Open them in my-mail" |
| Keyboard, About (§3.20, §3.21) | "Every command is in the command palette, with or without a key.", "Copy details", "Nothing is tracked.", "Free and open source, for good", "Read the licence", "Source code", "Report a problem", "Made with", "Show their licences", "New versions come with your system's app updates." |
| Automatic replies (§3.22) | "Off", "On", "Between two dates", "What it says", "Your organisation", "Everyone else", "Who gets it", "Anyone", "My contacts", "Nobody", "Copy the other text", "Turn on", "Save changes", "Discard changes", "Each person gets it once, however often they write.", "People still get the text from before.", "Your text is kept.", "The end is before the start." |
| Reminders and links (§3.23) | "Automatic replies on until Thu 08:00", "Automatic replies are on in Work and Personal.", "Turn off", "Show", "Open mail links from other apps in my-mail?", "Show me how", "Don't ask again", "Open mail links in my-mail", "Your desktop decides which app opens them, and apps can't change that for you.", "Try a mail link", "Your message to mara.lindqvist@example.com opens when an account is added.", "The link wanted to attach a file. my-mail doesn't let links do that." |
| First days, crashes (§3.24) | "Faster with the keyboard", "All shortcuts", "Got it", "my-mail stopped unexpectedly. This is your text as of 09:51.", "my-mail stopped unexpectedly. 3 drafts were open.", "Open them", "1 message is still waiting to send", "This draft was also changed on another device, at 10:04.", "Show the other", "Keep this one" |
| Conversations, windows (§3.25, §3.26) | "34 messages · 2 unread · Jonas, Mara, Priya and 5 more", "Oldest first", "Show 29 more messages, 24 November to 13 December", "12 of them aren't on this computer yet. They load when you're back online.", "Show 29 more", "Open in its own window" |
| Not drawn: settings | "None yet" (allowed senders), "Couldn't free up space. Your mail is as it was.", "Couldn't open your browser.", "Couldn't ask the desktop to open a mail link.", "Close this window" (the keys of a message's window) |
| Not drawn: automatic replies | "On until 4 January 2027 08:00", "They start tomorrow 17:00", "UTC+1 · same time as here", "Automatic replies are off in Work", "Couldn't turn off the automatic replies. They are still on.", "Couldn't turn the automatic replies on again. They are still off.", "3 messages are still waiting to send" |
| Not drawn: another version of a draft | "Couldn't delete the other version. You're offline. Both are in Drafts.", "“Offsite” was sent or changed on another device. What is written here is a draft of its own now." |
| Not drawn, written by the same rules | "Turn off the automatic replies", "Copy the command", "Show the allowed senders", "Don't show these keys again" (said by screen readers) |

---

## 7. Decisions

On 2026-12-15, with design D approved by the owner the same day; the last rows, from "The list's states"
on, on 2026-12-22.

| Decision | Why |
| --- | --- |
| Design D (three panes, header search, sidebar with Favourites, accounts and next meeting, status bar) is the look | Approved by the owner. It is the layout Outlook users already know. |
| Neutral palette = my-kde graphite (dark `colors`, light `variants.light.colors`), restated here | The owner's visual language; no code is shared. |
| Dark uses my-kde's `accent_soft` as `accent`, and light uses `accent` | That is what the approved drawings use, and it matches my-kde's own choice for highlights. |
| Accent derivation = my-kde `derive` plus a guard (≥ 4.5:1 on raised, avatar and hover) | One rule for ten accents and the system colour, and AA holds in every state. |
| Light blue accent `#005db9` / selection `#bfd2e6` instead of the drawn `#005fbf` / `#bfd3e7` | The guard's result. It fixes a 4.4:1 unread count under the pointer, and the change is invisible. |
| Light `positive` `#146c43` instead of `#20905c` | The drawn green was 3.4:1 as text. |
| Light `avatar` `#d9dfe7` as its own token | Accent initials must read at 4.5:1 for every accent. |
| On a selected row, `muted` → `textSoft` and `accent` → `text` | Both fail 4.5:1 on the selection colour. |
| Selected rows/folders get a 3 px accent bar, and selected chips/segments a 1 px accent outline (drawn and approved 2026-12-15) | The selection fill alone is 1.3–1.5:1, which fails WCAG 1.4.11 for states. Outlook draws the same bar. |
| `faint` is only for disabled things and decorative marks; `warning` was icons-only until the light value changed (see the `#84550b` row) | `faint` doesn't reach 4.5:1 as text. |
| Solid 2 px accent focus ring, keyboard-only | ≥ 3:1 on every surface, including the selection, and no rings on mouse clicks. |
| ~~No shadows at all~~ superseded: only floating layers cast a shadow (`shadowPopup` for menus, popups, tooltips, toasts and the palette; `shadowDialog` for dialogs), the window and its surfaces none, and floating layers keep their `borderStrong` outline | As drawn and approved on 2026-12-15. A shadow there says "on top, temporary", which is information. Light alphas are derived from my-kde's shadow ratio because only dark was drawn. |
| Hover = text colour at 7 % (dark) / 6 % (light), press 11 % / 10 % | As drawn, and the same rule as my-kde's states. |
| Ubuntu Sans and Ubuntu Sans Mono bundled, pixel sizes with fixed line heights | Identical measurement on every desktop. |
| Type scale 11/12/13/14/15/18/20/22/26 | Exactly the sizes the drawings use, plus 18 for dialogs and empty states. |
| Spacing tokens named by pixel size | No lookup table, and the drawings' values map one to one. |
| Radii 4/6/8/12, pill, and 14 for the app mark | As drawn. my-kde's control and card radii. |
| Control heights 20/26/30/32/36/44, Send normalised from 34 to 36 | One scale. 34 was the only odd one out. |
| Pane widths 240/384 with minimums 200/320/420, and the folder pane hiding when narrow | As drawn, and the reading pane never gets unreadably narrow. |
| Comfortable 78 px rows (as drawn), compact 50 px with two lines and no avatar | Outlook's two densities, and compact still shows sender and subject. |
| Motion 100/150/200 ms, OutCubic in / InCubic out, nothing loops, reduced motion honoured | Short and calm, and the portal preference is respected. |
| Client-side decorations by default on Wayland and X11, plus an optional "Use the desktop's title bar" where the desktop can draw one | The same product everywhere, while desktop purists can opt out (Chrome, VS Code and Firefox do the same). |
| No red close button, window corners 8 px floating and square when maximised | Calm, and the usual CSD behaviour. |
| The resize band is 6 px inside the frame (16 px corners), with no transparent margin outside it | Qt can't declare the xdg window geometry, so an outside margin would break snapping and tiling (M0 review). |
| X11 without a compositor: an opaque window with square corners, following a compositing flag from Rust | Transparent corners render black there. |
| Disabled controls are drawn with tokens: `faint` text, the accent dropped (`selectionInactive` fill on primary buttons and selected chips), outlines kept, no fill on fields, no opacity fade | A fade depends on the ground and can't be tested against tokens. The token look still reads as "not available" and stays legible. WCAG exempts disabled controls. |
| Every size, timing and layout constant is a named `Theme` token with one exact value | A test can compare `Theme` and this file 1:1. |
| Contrast values measured by the `theme_contrast` test replace the hand-computed ones | The test is the source of truth for numbers. |
| Filter chips are single-choice | Matches Outlook's filter, and combinations belong to search (M6). |
| Snoozed, Focused/Other, density, palette and undo send placed as described (drawn and approved 2026-12-22) | Owner-approved features, placed where Outlook users look for them. |
| `Backspace` = Archive, `Delete` = Deleted Items, `Shift+Delete` = permanent with confirmation | Outlook's keys. The only confirmation is for the one action that cannot be undone. |
| `Ctrl+Q` = Mark as read (Outlook), with no Quit shortcut | A misfire is harmless one way and disruptive the other. |
| `Ctrl+K` = palette in the main window, `Ctrl+K` = link in the writing window, `Ctrl+Shift+P` = palette everywhere | Keeps the approved palette key and the editor key every writer knows. |
| `Ctrl+B` folder list, `Ctrl+H` snooze, `Ctrl+Tab` Focused/Other, `Ctrl+,` Settings, `F9` sync | Outlook has no key, or its key clashes with the Linux desktop. Each choice is the nearest common convention. |
| No single-letter shortcuts except `?` | Typing can never trigger an action by accident. |
| Undo instead of confirmation, with a 20-step `Ctrl+Z` history beyond the toast | Fewest steps and nothing lost. Undo also works after the toast has gone (WCAG timing). |
| Undo send 10 s by default (setting: off/5/10/20/30), quitting sends pending mail | Owner-approved, and the user's intent to send is kept. |
| Invitation answers also wait 10 s in the outbox | The same certain Undo as sending. |
| Two questions before sending, in a bar: a missing attachment the text mentions, and an empty subject (the owner, 2026-12-22) | They catch the common mistakes without a dialog; undo send covers the rest. |
| Replies open in the reading pane, new mail and forwards in their own window (the owner, 2026-12-22) | An answer is written beside what it answers; the same editor in both, and one press moves it to a window. |
| Closing the writing window keeps the draft without asking, and `Esc` never closes it | Nothing is lost, and no accidental closes. |
| Show the sender's address next to the name in the reading header (drawn and approved 2026-12-15) | Display names are trivially spoofed, and mail is untrusted. |
| HTML messages with their own colours are shown on white paper; others take the theme | Avoids broken inverted newsletters in dark mode, while plain messages still match the theme. |
| Attachments open only on click, and program files are never opened, only saved | The untrusted-content rule made visible. |
| Static placeholders instead of shimmer, and no sync spinner | Calm, and nothing loops. |
| The next-meeting card covers all accounts and shrinks to "Nothing else today" | It is always useful, and never empty chrome. |
| Toasts at the bottom centre, 24 px from the window edge, one at a time (a newer replaces it), 14 px text, Undo as a 600-weight accent text button, dismiss ×, a polite status region (as drawn) | Predictable, and only one thing speaks at a time. |
| Toasts stay 10 s with an action and 4 s without, × `textScale` above 1, paused while hovered, focused or the window is inactive, never closing while focused, errors until dismissed, reachable with `F6` | WCAG 2.2.1 (timing adjustable) and 2.1.1. 10 s is the long end of the usual 4–10 s, because the action is an undo. |
| Removing an account: no confirmation; hidden at once, an Undo toast, deleted (cache and keyring entry) only when the toast goes without Undo or the app quits; a pending removal survives a crash. It asks first only when unsent mail or unsynced changes would be lost | Undo instead of confirmation, with nothing lost without warning. The removal is final at that point, so its undo cannot outlive the toast. |
| Sign-in: fifteen drawn states (1–14 and 6b) in one card (padding 32 36, gap 14), Back on all but "Signed in", 36 px status circles (warning, lock, negative, info, offline, ok), copy boxes with Copy, details closed by default | As drawn and approved. The states follow one pattern, so each problem is told the same way. |
| Keyring locked: the new sign-in is held in memory until Continue, never written to a file; no keyring: nothing is kept, and the user signs in again | The rule "refresh tokens only in the OS credential store", made visible. |
| Two offline states: 6 promises an automatic retry only when the NetworkMonitor portal is available and the retry is armed; 6b says "Connect to the internet, then try again." otherwise (drawn and approved 2026-12-15) | Never promise what the app can't do: without the portal there is no connectivity signal to retry on. |
| A sign-in that comes back for a different account than the one being renewed is dropped, the existing account is untouched, and the expected account is shown ("Nothing was changed.") (state 11, drawn and approved) | The user's real mistake is told plainly, and nothing is swapped silently. |
| An account removed while its sign-in was in the browser stays removed, and the returning sign-in is dropped, with "Add it again" offered (state 12, drawn and approved) | The removal the user made wins. Adding it back is one click. |
| A keyring refusal (13) and a storage failure (14) add nothing and keep nothing. Partial writes are rolled back, and Details is closed by default (drawn and approved) | No half-added accounts, the plain sentence first, technical detail on request. |
| Settings is a modal dialog inside the main window (880 × 600, shrinking to window − 24 px) with left navigation; changes apply at once; `Esc`/Close/`Ctrl+,` close it; it reopens at the last section | As drawn. The GNOME and KDE convention is that preferences apply live, so there is no Save or Cancel. |
| Accounts are ordered in Settings by drag, `Alt+Up`/`Alt+Down` or the row menu, and the folder pane follows | As drawn. The keyboard keys make the drag optional (WCAG 2.5.7). |
| The menu style is the drawn account menu (32 px rows, 14 px text, `kbd` on the right, padding 6, separators with 4 px margins) for every menu | One menu look everywhere. |
| A primary button under the pointer fills with `accentHover`, and text buttons turn `accentHover` | As drawn. It replaces the earlier overlay rule and still meets AA (9.8 / 8.9). |
| Dark `negativeHover` `#f47b7c` for destructive menu items under the pointer | The drawn `#f15e5f` is 3.8:1 on a hovered menu row. |
| Light `warning` `#84550b` (was `#8f5c0c`), which may now be text | The account warning line is drawn as text, and the old value was 4.3:1 on a hovered row. |
| New type tokens `paragraph` 14/21, `note` 13/19.5, `textHeading` 16/20; new spacing `space22`, `space36`; new sizes `avatarMd` 36, `iconInline` 13, `buttonCompact` 30, `buttonSmall` 32, the spinner, the grip, the dialog and menu sizes; `scrimTint` | Values the approved drawings use that were not tokens yet. |
| Sign-in is one centred card whose content changes by state | The two drawn cards are states, not a layout. |
| Tenant field accepts a GUID or a domain; the client id must be a GUID | Entra accepts both for the tenant. |
| English only, British spelling, sentence case | The owner's rule; matches the drawings and the docs. |
| Date/time conventions from the system locale, words always English | People read their own clock and date order, and the product stays English. |
| Folder and category names shown as the server gives them | They are the user's data, not our words. |
| Text size setting 90–150 % and the portal's higher-contrast preference honoured | Accessibility without depending on any one desktop. |
| Text fields show the focus ring whenever they have the focus, also after a click | Typing goes there next, and it is what `:focus-visible` does for text fields; buttons and lists keep the keyboard-only ring. |
| A menu opened from the keyboard (`Enter`, `Menu`, `Shift+F10`, `Space` on More) focuses its first enabled item; opened with the pointer, nothing is highlighted | Arrows, `Enter` and first letters work at once, as in the file and mail apps users know. |
| The sign-in dialog over Settings is titled "Add an account" or "Sign in again", after the button that opened it | The §3.9 frame needs a title; the words are the opening button's. |
| The Back chevron, not its word, lines up with the content edge | As drawn: the 8 px pull puts the glyph on the edge. |
| Line heights are kept to half pixels | `note` is 13/19.5 as drawn; whole pixels would make it 19 or 20. |
| The consent message keeps the font's own line spacing | It must be selectable (§3.3), and Qt's selectable text has no fixed line height; the drawn 1.5 applies to every other paragraph. |
| Settings lists only the sections the core offers | An unbuilt section would be an empty page; the drawn six appear as they are built (§3.11). |
| "Add an account" in Settings starts the sign-in at once; the dialog opens on state 1 | The first-start card's welcome, privacy note and "Gmail, IMAP…" line are for the empty window; inside Settings the user has already chosen to add an account, and Microsoft's page is where the account is chosen. |
| `Delete` on an account row removes it (undoable), and the menu item shows the key | The key every mail and file app uses; the removal has Undo, so it does not ask. |
| An account without a display name is shown by its address alone | Line 1 would otherwise start with an empty name and a bracketed address. |
| A dialog closing gives the focus back to what had it, or to the window when that is no longer shown | Focus on an invisible item would swallow the keys (Esc, Tab) until the user clicked. |
| A list with rows always has a current row | After the last row is removed and brought back (Undo), the keys would otherwise act on nothing. |
| State 3's name and address wrap with the sentence and are never cut off | They are how the user checks the right account was added; a long address wraps inside itself. |
| The surfaces of menus, dialogs and toasts are drawn without the shadow effect, the shadow under them | With Qt's software renderer (no GPU) the surface still shows and only the shadow is missing. |
| The list's states, Focused and Other, compact density, conversations, the folder pane's account states, the six status bar states, and the reading pane's states are built as drawn | Approved by the owner on 2026-12-22. |
| What the toolbar cannot do yet is disabled, never hidden; "Propose a new time" too until its popup is drawn, and "More actions" while its menu is empty | The bar is the drawn one from the first day, and nothing pretends to work (§3.1). |
| An address in the reading pane wraps and is never cut; a long name is cut at its end, a long file name in its middle | The address is how a sender is checked, and the ending is how a file is. |
| The sender's address is 14, as on the board of 2026-12-22 (was 13) | The newer drawing. |
| The conversation's count stands under the subject | As drawn on the board of 2026-12-22. |
| A conversation's messages fold with `Left` and unfold with `Right`, `Enter` or a click | As in the lists; every message is a `Tab` stop. |
| The links of a plain text are `Tab` stops; the text itself is selected with the mouse, and `Tab` goes on after what was clicked | WCAG 2.1.1, without a stop that does nothing. |
| A name or subject in a taller script gets the height it needs; each paragraph of a plain text reads in its own direction | Arabic and Thai lines ran into the line below, and an English paragraph after an Arabic one stood at the right. |
| With large text the reading toolbar goes on a second line | No action disappears and none is cut. |
| `retry` is a whole circular arrow | The board's arc was broken: its two ends did not meet the arrow head. |
| Compact keeps the unread dot on line 1 and the 28 px headings (the earlier plan had a dot column and 24) | As drawn: the dot stays next to the name it belongs to in both densities. |
| An empty filter's button says "Show all", not "All" | As drawn. "All" is the chip's name; the button is a verb phrase (§6). |
| On a selected row the time, preview and initials follow the selected-row rule (`textSoft`, and `text` for counts), although the drawings kept `muted` and `accent` there | The §2.2 rule: both fail 4.5:1 on the selection colour. |
| Controls of later milestones that the drawing places are shown disabled; menu entries, hover controls and dragging appear only when they work | The window looks as approved and never pretends. A disabled button says "not yet"; a dead menu entry only gets in the way. |
| No context menu on message rows before M4 | All its entries belong to later milestones. |
| Mail and Calendar have their icons, as in design D (the folder board drew the words alone) | The board repeats the pane at a smaller scale; the whole window is the drawing of that bar. |
| A small overlay scroll bar that fades, with a handle never shorter than 32 px | Undrawn. It takes no room from the rows, which are drawn edge to edge, and can still be grabbed in a list of 100 000. |
| The heading of the section on screen sticks, drawn over the rows | §3.1 asks for it. Rows are read as they come on screen, so the heading comes from the row at the top. |
| The splitters are `Tab` stops, moved with the arrows; the focused one is a 2 px accent line | WCAG 2.5.7: dragging needs another way, and this is the usual splitter behaviour. |
| In a narrow window the folder list floats over the messages (`shadowPopup`, 1 px `borderStrong` edge); choosing a folder, `Esc`, the button or a press elsewhere puts it away, and that press does nothing else | §2.7. A press that closes something should not also open what lies under it. The wide window's own choice (shown or hidden) is kept apart. |
| Panes give way before the reading pane gets narrower than 420, and take their own widths back when there is room | The widths the user chose are never overwritten by a small window. |
| Moving with the arrows in the folder pane opens nothing; `Enter` or `Space` does | Opening each folder on the way would load it. Outlook and file managers' trees do the same. |
| Clicking an account's row opens or closes it; a folder's chevron does so without opening the folder | An account has nothing of its own to show, and its whole row is the larger target. |
| `Space` on a folder opens it and keeps the focus there | For looking through folders one by one. |
| Text in the panes starts at the left, also right-to-left text, and is cut at its end | The interface is English and its columns line up; the words inside keep their own direction. |
| Menus mark what is on with a check mark in a leading column, and may have small headings (12/500 `muted`) that the keys pass over | Undrawn; the usual form of a view menu. |
| The app starts on the first account's Inbox, and "Go to Inbox" stays in the account whose folder is open | What people open first; with one account there is no difference to a remembered folder. |
| While the first rows are on their way the keyboard waits on the filters and goes to the list when they come, unless a filter was chosen or the focus moved; a list that empties hands the focus to the filters | Placeholders cannot take keys, and the keyboard must never be on nothing. New mail in an empty list does not pull the focus. |
| Settings never opens by itself; an account added from the folder pane opens its Inbox, one added in Settings is shown there | The user sees what they just did where they did it. |
| The three favourites (All inboxes, Flagged, Drafts) can't be removed, and their menu doesn't offer it | They are the ways into all accounts at once; folders the user adds come after them and can be taken out. |
| An account is called "Work" or "Personal"; with two of one kind, by its address | Short while it is clear, exact when it isn't. |
| Focused and Other show once an Inbox is read completely; until then its messages are one list | Which mail is missing can't be told while it still comes; the list keeps its place when the tabs appear. |
| Opening another folder resets the filter to All and keeps the sort | A filter is about one folder, a sort is a habit. Each sort starts in its own direction. |
| When the selected message goes, the one that takes its place is selected | As after deleting in every mail app. In a closed conversation it is the conversation. |
| At the very top of the list new mail moves in; scrolled down, what is on screen stays where it is | Reading is never interrupted, and nothing new is hidden from someone looking at the top. |
| One status for all accounts, the most urgent first: offline, sign-in, a problem, slow, first load, syncing, synced; "synced" counts from the account checked longest ago | The bar has one line, and it must not say all is well when one account isn't. A problem has the red dot, like the sign-in. |
| Pickers keep the focus in their field and move a mark (2026-12-22) | One can type, move and choose without leaving the field, as in every palette; the marked row is announced to screen readers. |
| In the category picker `Space` toggles until something is typed (2026-12-22) | A check box is expected to answer `Space`, and a category's name may contain one. |
| Quick actions are not `Tab` stops (2026-12-22) | They appear under the pointer only; the same actions have keys and are in the row's menu. |
| `Delete` on a folder deletes it, undoable (2026-12-22) | Outlook documents only the menu for it, but every file manager uses `Delete`, and Undo makes a slip harmless. |
| The message, the signature and the quote are three editors (2026-12-22) | Changing the signature or folding the quote never touches what was written; the arrows go from one to the next. |
| Spelling is checked in all chosen languages at once, up to four (2026-12-22) | Mail here is written in two languages, often in one sentence, and nobody wants to say which. Browsers do the same. More than four would let too many mistakes through. |
| The languages are the desktop's, its formats' and English until the user chooses; with three or fewer installed, all of them (2026-12-22) | It is right for most without a setting: an English desktop with Turkish dates gets both. |
| Words in capitals are not checked (2026-12-22) | Abbreviations and product names, as Outlook has it. |
| The found words are bands behind the text, not a change of the text (2026-12-22) | The text of a message stays as it came: it can be selected and copied, and nothing is built into its markup. |
| In the search box `Enter` searches at once, then goes to the results (2026-12-22) | One key does what is expected at both moments, and the box never has to be left with the mouse. |
| "Between two dates…" uses the pickers' month, with "From" and "To" as chips (2026-12-22) | One calendar in the whole product; `Enter` twice is enough. |
| The card keeps a meeting until it ends and names the one it overlaps with; a meeting after midnight counts once it is under an hour away (2026-12-22) | "Join" is needed most by who is late. At 23:30, "Nothing else today" would hide a call at 00:10. |
| "Join" is there only for Teams, Zoom, Google Meet, Webex and GoTo Meeting (2026-12-22) | An invitation comes from anybody and the button is pressed without looking. Other links are in the invitation's mail, with their address. |
| Cancelled and declined meetings are not in the agenda (2026-12-22) | The mail tells of a cancellation, and a declined meeting is not the user's. |
| Mail that comes within a moment is one notification, for all accounts; it goes away once it is read anywhere (2026-12-22) | One check is one interruption, and nothing on the screen tells of mail that was dealt with. |
| A setting's control goes below its words when they would be a narrow column, and a bar's buttons too (2026-12-22) | With text at 150 % or in a small window everything stays readable, and nothing is cut. |
| Only automatic replies have a Save (2026-12-22) | Everything else applies at once; this text goes to other people. |
| The picture of a theme shows its own colours, whichever theme is on (2026-12-22) | It is a picture of what one would get. |
| A menu's line that cannot be used now rests instead of going away (2026-12-22) | The lines stay where the hand knows them. |
| `Esc` closes a message's window (2026-12-22) | In the main window it leaves the message for the list; here there is nothing else to go to. Nothing is lost by it. |
| The command of "Show me how" wraps instead of being cut (2026-12-22) | Who runs a command in a terminal should have read it. |
| The palette and the list of keys open in a message's window too, with only what works there (2026-12-23) | "Every command is in the palette" must hold where one reads, and a key that is shown has to work. Going to a folder or to Settings would bring another window to the front. |
| A button reports only the owner's on or off to a screen reader (2026-12-23) | Qt's buttons write their own state over it: a switch that is on was heard as off, and a refused change would be heard as made. |
| Placeholders in fields are `muted`, everywhere (2026-12-23) | `faint` is 2.9:1 on light and only for what is disabled; an example of what to type has to be read. |
| `Tab` goes on in a menu instead of leaving it (2026-12-23) | The menu has the keyboard while it is open; `Esc` leaves it, and `Tab` in the other direction than expected helped nobody. |
| Freed space stays free, and the note says what opens offline then (2026-12-23) | Fetching it again would undo what the user asked for. The mail is one press away while there is a connection, and choosing a time brings it back. |
| No sorting by size (2026-12-22) | Microsoft's interface has no size for a message; "Has files" finds the large ones. |
| The question before removing an account says what would be lost, names the address, and has Cancel focused (2026-12-22) | Numbers say whether it matters, two accounts can have one name, and `Enter` out of habit loses nothing. |
| A removal the user walked away from is withdrawn (2026-12-22) | A question that appears over something else is answered without being read. |
