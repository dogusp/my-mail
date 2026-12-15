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
| `borderStrong` | `#4a5361` | `#a3adba` | outline of everything on `raised` (menus, popups, toasts); field outlines in higher contrast mode |
| `text` | `#e6e9ef` | `#232831` | primary text, titles, sender and subject |
| `textSoft` | `#c9cfd8` | `#3a414c` | body text, toolbar labels, secondary text **on a selected row** |
| `muted` | `#9aa3b2` | `#565d6a` | metadata: times, previews, counts, labels, placeholders, idle icons |
| `faint` | `#6b7381` | `#7d8592` | **disabled** text and icons only. It never carries information (fails 4.5:1) |
| `accent` | `#62a9ef` | `#005db9` | primary buttons, unread dot and counts, links, focus ring, progress, active tab underline |
| `accentOn` | `#0d0f12` | `#ffffff` | text and icons on `accent` (my-kde dark `bg0` / white) |
| `accentHover` | `#89bef3` | `#004990` | links under the pointer (an underline appears as well) |
| `link` | = `accent` | = `accent` | links in our own interface and in message bodies |
| `selection` | `#203f5f` | `#bfd2e6` | the selected row, folder, chip and switch segment; the invitation's month strip |
| `selectionInactive` | `#262e3a` | `#d6dce4` | selection while the window is not active; recipient chips; the remote-pictures bar; progress track |
| `avatar` | `#262e3a` | `#d9dfe7` | the circle behind initials (light differs from my-kde's `selection_inactive`, see §2.2) |
| `hover` | `rgba(230,233,239,0.07)` | `rgba(35,40,49,0.06)` | overlay under the pointer: `text` at 7 % (dark) and 6 % (light), as drawn |
| `press` | `rgba(230,233,239,0.11)` | `rgba(35,40,49,0.10)` | overlay while pressed or while the control's menu is open |
| `focusRing` | = `accent` | = `accent` | 2 px keyboard focus ring |
| `positive` | `#36c888` | `#146c43` | "You are free then", the synced dot, the lock on first start (light differs from my-kde, see §2.2) |
| `warning` | `#feca6e` | `#8f5c0c` | **icons and shapes only**: flag, conflict, offline dot, admin-consent sign (my-kde `neutral`) |
| `negative` | `#f15e5f` | `#a11620` | errors, high importance, failed sending, invalid recipient |
| `scrim` | `rgba(0,0,0,0.40)` | `rgba(35,40,49,0.20)` | behind the rare modal dialog |

**State overlays.** For hover and press, the state colour is drawn over whatever is underneath. On a
primary (accent) button the overlay is `accentOn` at the same opacity. A selected row shows no hover
overlay.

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
gets corrected. The other nine accents are checked when the accent setting is built (§2.3).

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
| `warning` (icons) | – | 11.1 | – | 7.2 | 9.1 | – |
| `faint` (disabled) | 3.8 | 3.5 | – | – | – | – |
| `accentOn` on `accent` | 7.7 (hover 6.8, press 6.3) | | | | | |
| `focusRing` | 7.2 | 6.7 | 6.0 | 4.4 | 5.5 | – |

**Light**

| Foreground | on `window` | on `pane` / `raised` | on `selection` | on `selectionInactive` | on `avatar` | on `hover` over `window` / `pane` |
| --- | --- | --- | --- | --- | --- | --- |
| `text` | 11.6 | 12.5 | 9.6 | 10.7 | – | – |
| `textSoft` | 8.1 | 8.7 | 6.7 | 7.5 | – | – |
| `muted` | 5.2 | 5.6 | **4.3 ✗** → `textSoft` | 4.8 | 4.9 | 4.7 / 5.0 |
| `accent` | 5.05 (measured) | 5.4 | **4.2 ✗** → `text` | – | 4.8 | 4.54 (measured) / 4.9 |
| `accentHover` | 7.0 | – | – | – | – | – |
| `positive` | 5.1 | 5.4 | – | – | – | – |
| `negative` | 6.2 | 6.7 | – | – | – | – |
| `warning` (icons) | 4.5 | 4.8 | 3.7 | 4.1 | – | – |
| `faint` (disabled) | 2.9 | 3.1 | – | – | – | – |
| `accentOn` on `accent` | 6.4 (hover 5.71, press 5.23, measured) | | | | | |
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

`faint` stays below 4.5:1 on purpose and is only allowed for disabled things, which WCAG exempts.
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

For blue this gives: dark strong `#2e8cea` (t = 0.18), accent `#62a9ef`, selection `#203f5f`, which
are exactly the drawn values. Light strong = accent `#005db9` (t = 0.19; the 4.8 target alone stops
at 0.17 with `#005fbe`, the guard needs 0.19), selection `#bfd2e6`. The drawing has `#005fbf` /
`#bfd3e7`. The difference is at most 6/255 in one channel and cannot be seen.
The other nine accents are not listed here because they were not computed by hand. When the
accent setting is built, the `theme_contrast` test measures every accent and they are added here.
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
| `textBase` | 14 / 20 | 400, 500, 600 | folder names, sender in the list, "New mail", recipient input, sign-in buttons |
| `textLg` | 15 / 24 | 400 body, 600 titles | message body (1.6), invitation title, writing subject, first-start paragraph and its 44 px button |
| `textXl` | 18 / 24 | 600 | dialog titles, empty-state headlines, the command palette input |
| `title` | 20 / 26 | 600 | list title ("Inbox"), sign-in state titles, invitation day number |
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
| `space20` | 20 | reading pane top padding |
| `space24` | 24 | writing body side padding, sign-in outer padding |
| `space28` | 28 | reading pane side padding |
| `space32` | 32 | consent card side padding, gap between sign-in cards |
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
| `iconSm` / `icon` / `iconLg` | 12 / 16 / 18 | window glyphs and chevrons / everything / file icons |
| `avatarSm` / `avatarLg` | 32 / 38 | list / reading header |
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
| `resizeBand` | 6 | window resize band inside the frame (§3.1) |
| `resizeCorner` | 16 | diagonal resize zone, along each edge from a corner |

Pane widths are remembered. Below `folderPaneAutoHide` the folder toggle shows the folder pane over
the list, and it closes after a choice or `Esc`.

**Density** (a setting, both from `Theme`; compact is **to be drawn**)

| Token | Comfortable (default, as drawn) | Compact |
| --- | --- | --- |
| `messageRowHeight` | 78 | 50 |
| `messageRowPadding` (vertical; horizontal is always 12) | 10 | 6 |
| `messageRowLines` | 3 (sender 20, subject 18, preview 18, `rowLineGap` 1 apart) | 2 (sender 20, subject 18, no gap) |
| `messageRowAvatar` | 32 (`avatarSm`) | 0 (hidden) |
| `unreadDotColumn` | 0 (the dot sits on line 1) | 12 (the leading column where the avatar was) |
| `folderRowHeight` | 30 | 26 |
| `groupHeaderHeight` | 28 | 24 |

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

Nothing loops. Sync is shown as a status dot and text, never a spinner. The only spinner is in the
sign-in wait (16 px ring, 1 s per turn, linear).
**Reduced motion** (the app's own setting, which defaults to the portal's `reduced-motion`
preference where the portal offers it): every movement and size change becomes instant, fades stay
at `durationFast`, and the spinner becomes a static "…" in the text.

### 2.9 Elevation

None. Surfaces are told apart by tone (`window` < `pane` < `raised` in dark; `window` < `pane` =
`raised` in light) and by 1 px borders. Things that float (menus, popups, tooltips, toasts, the
palette) are `raised` with a 1 px `borderStrong` outline. No drop shadows anywhere, including the
window itself (§3.1). Modal dialogs, which are rare, sit on `scrim`.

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

Set (from the drawings and the planned additions): pencil (new mail), sidebar, search, minimise,
maximise, restore, close, chevron down/right, mail, calendar, settings, select, sort, reply, reply
all, forward, archive, delete, move, flag, mark unread, mark read, more, invitation, attachment,
file, archive file, save, pictures blocked, check, warning, lock, send, bold, italic, underline,
bulleted list, numbered list, quote, link, text colour, clear formatting, remove, snooze (clock),
undo, error, offline, high importance, conversation.

### 2.12 Other fixed values

These values appear in §3 but belong in `Theme` too, so the 1:1 test covers them.

| Token | Value | |
| --- | --- | --- |
| `hoverOpacity` | 0.07 dark / 0.06 light | the `hover` overlay's alpha (of `text`, or of `accentOn` on primary buttons) |
| `pressOpacity` | 0.11 dark / 0.10 light | the `press` overlay's alpha |
| `headerTitleWidth` | 190 | the "my-mail" zone in the header |
| `searchWidth` / `searchMinWidth` | 460 / 240 | header search field |
| `windowButtonsZone` | 236 | right header zone, keeps search centred |
| `paletteWidth` / `paletteTop` / `paletteRows` / `paletteRowHeight` | 560 / 72 / 8 / 36 | command palette |
| `toastHeight` / `toastMinWidth` / `toastMaxWidth` / `toastBottom` | 44 / 320 / 560 / 12 | toast; `toastBottom` is the gap above the status bar |
| `attachmentCardWidth` | 280 | reading pane |
| `composeAttachmentMinWidth` / `composeAttachmentMaxWidth` | 240 / 300 | writing window tray |
| `dateTileWidth` | 46 | invitation date tile |
| `appMarkSize` | 56 | first-start app mark |
| `signInCardWidth` | 540 | sign-in card |
| `bodyMaxWidth` | 600 | plain-text body line length |
| `toolbarLabelsMinWidth` | 560 | below this reading pane width, Reply/Reply all/Forward lose their labels |
| `quoteBarWidth` | 2 | quoted-text bar in plain-text bodies |
| `progressHeight` | 3 | progress bars |
| `tooltipDelay` | 600 ms | |
| `toastDuration` / `sentToastDuration` | 6000 ms / 3000 ms | errors stay until closed |
| `copiedFeedback` | 2000 ms | "Copied" on Copy message |
| `searchDebounce` | 150 ms | |
| `bodyPlaceholderDelay` | 300 ms | |
| `draftSaveDelay` | 2000 ms | after typing stops |
| `undoSendDelay` | 10 s (choices 0, 5, 10, 20, 30) | setting, default |
| `undoDepth` | 20 | `Ctrl+Z` history |
| `bodyZoomMin` / `bodyZoomMax` | 0.5 / 2.0 | `Ctrl` `+`/`−` |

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
in the reading header (below). Still **to be drawn** before they are built: Focused/Other tabs,
snooze, compact density, undo toasts and the palette (§3.4–§3.8).

#### Header (44)

| Part | Behaviour |
| --- | --- |
| Folder toggle (32 icon button, left) | Hides or shows the folder pane (`Ctrl+B`). Its name follows its state: "Hide the folder list" / "Show the folder list". |
| "my-mail" (13 `muted`, 190 wide) | App name. The area is also a drag handle. |
| Search field (460 × 30, centred, `pane` fill, `border`, radius 6) | Search icon, placeholder "Search mail and people" (`muted`), and a `kbd` hint "Ctrl E" that hides once there is text. It shrinks down to 240 px. `Ctrl+E` or `F3` focuses it. Results update as you type (150 ms after the last key) and replace the list (§3.1 List, "Search"). `Esc` clears it and returns to the folder. In D1 it searches the local index over every folder and account. Server search (M6) adds "Search Microsoft too" at the end of the results. |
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
3. **Accounts**, one block each, 12 px above the first and 4 px between them: a header row (12 px
   chevron, account name 14/600 `text`, provider "Microsoft 365" / "Outlook.com" 11 `muted`),
   then its folders indented to 32 px. Well-known folders come first in Outlook's order (Inbox,
   Drafts, Sent Items, Archive, Deleted Items, Junk Email, Snoozed when it exists), then the user's
   folders alphabetically, with subfolders under chevrons. Folder names are the server's, shown as
   they come.
4. A flexible gap.
5. **Next meeting card** (`pane`, `border`, radius 8, padding 10 12, gap 3): "Next · in 12 min"
   (12 `muted`) with a "Today" link on the right, the title (14/500), and "10:00–10:15 · Online"
   (12 `muted`). Clicking the card opens the agenda at that meeting. A meeting with an online link
   gets a "Join" text button in `accent` (it opens the link in the system browser or app). States:
   during a meeting, "Now · ends in 20 min"; nothing left today, the card shrinks to one line,
   "Nothing else today" with the "Today" link; calendar not readable (offline before the first
   load, or an error), the card is hidden. It refreshes with the mail poll and covers all accounts
   (the earliest wins).
6. **Bottom bar** (border above, padding 8 2 0): Mail and Calendar (32, icon + label;
   `Ctrl+1`/`Ctrl+2`), with the active one in `selection` and an accent outline (§2.2), then
   Settings (32 icon button, `Ctrl+,`).

**Folder rows** (30, padding 0 10, gap 10, radius 6, 14 `textSoft`). Hover: overlay. Selected:
`selection` + `text` + the accent bar. The count is on the right, 12. Unread counts (Inbox,
Junk Email, user folders) are `accent` 600. Total counts (Drafts, the Flagged favourite) are
`muted` 400. Sent Items, Archive and Deleted Items show none. A collapsed account shows the unread
total of its inboxes. Drop target: dragging messages onto a folder highlights it with `selection`
and moves them on drop (with Undo).

**Account states.** Needs sign-in again: a `warning` icon before the name and, in place of the
provider label, a "Sign in again" link. The status bar repeats it (below). While an account's
folders are loading for the first time: the account header plus three placeholder rows
(`selectionInactive` bars, static).

**Calendar** (phase 1): the read-only agenda, today and the next 7 days, in the list and reading
panes, with today's meetings first and Join links. **(to be drawn)**

#### Message list (384, `pane`)

**Title row** (padding 12 12 8 18): folder name (20/600), account name (13 `muted`; "All accounts"
for favourites), then two icon buttons: **Select messages** (shows check boxes on every row) and
**Sort and view** (a menu: sort by date, from, subject, size; newest or oldest first; show as
conversations on/off; density; show previews on/off).

**Focused / Other** (Inbox folders and All inboxes only) (to be drawn): two text tabs between the
title row and the chips, 13/500. The active tab is `text` 600 with a 2 px `accent` underline. The
other tab is `muted`. "Other" carries its unread count once new mail lands there ("Other · 3").
`Ctrl+Tab` switches. The account setting "Sort mail into Focused and Other" (on by default when the
mailbox classifies mail) hides the tabs when it is off. Moving a message: "Move to Other" / "Move
to Focused" in the context menu, the More menu and the palette. The toast then offers "Always for
this sender" (a server-side override, so Outlook follows too) and Undo.

**Filter chips** (padding 0 18 10, gap 6): All, Unread, Flagged, To me, Has files. Exactly one is
active (like Outlook's filter). Chip: 26, pill, 12/500, `muted` text, 1 px `border`. Active chip:
`selection` fill, `text`, 1 px `accent` outline. The filter resets to All when the folder changes.

**Date groups** (12/500 `muted`, padding 6 18, 10 above all but the first). Today, Yesterday,
weekday names for the rest of this week, Last week, Earlier this month, then month names
("November"), and "November 2025" for other years. The header sticks to the top while its group
scrolls.

**Row anatomy** (comfortable: margin 0 6, padding 10 12, gap 10, radius 6)

| Part | Rule |
| --- | --- |
| Avatar | 32 circle, `avatar` fill, initials 12/600: `accent` if unread, `muted` if read. Initials come from the display name (address if none). The same treatment for everyone, with no per-person colours (calm). Under the pointer the avatar becomes a check box, as in Outlook. |
| Line 1 | Unread dot (7, `accent`) when unread. Sender 14, 600 unread / 400 read, ellipsised. Sent Items and Drafts show "To: name". Conversations show participants ("Mara, Jonas"). Conversation count: 11 `muted`, pill, 1 px `border`, padding 0 6, only when > 1. Time 12 `muted`. |
| Line 2 | Subject 13 `text`, weight as the sender. Then 14 px `muted` icons in this order: high importance (`negative`), invitation, attachment, snoozed (clock), flag (`warning`). A draft shows "Draft" in `negative` 12/500 before the subject. |
| Line 3 | Preview 13 `muted`, one line, ellipsised (hidden in compact and when previews are off). |
| Time format | today: clock time ("09:58"); this week: weekday ("Mon"); this year: date ("12 Dec"); older: "12 Dec 2025". In Snoozed: the wake time ("Tue 08:00"). Format rules in §6. |
| States | hover: overlay. Selected: `selection` + accent bar + the selected-row text rule. Window inactive: `selectionInactive`. Keyboard focus: 2 px ring inside the row. Multi-selected: every selected row has `selection` and a checked box in place of the avatar. |

**Interaction.** Click selects and shows the message. `Ctrl`-click and `Shift`-click select several.
Double-click on a draft opens it in the writing window. On any other message it does the same as a
click, because there is no separate reading window in this scope. Drag rows to a
folder to move them. Right-click (or `Menu` / `Shift+F10`) opens the context menu: Reply, Reply all,
Forward · Archive, Delete, Move to…, Snooze… · Mark as read/unread, Flag, Categories ▸ · Move to
Other/Focused · Report junk / Not junk. A conversation row expands with `Right` or its count badge
to show its messages indented by 16 px, and collapses with `Left`.

After Archive, Delete, Move or Snooze, the selection moves to the next row below (older), or the
one above when there is none.

**States**

| State | What shows |
| --- | --- |
| First load, nothing cached | 6 placeholder rows (avatar circle and three bars in `selectionInactive`, static, no shimmer). Status bar: "Getting your mail…". |
| Folder empty | Centred in the list: 32 px folder icon (`muted`), headline 15/500 `text`, one line 13 `muted`. Inbox: "You're all caught up" / "New mail shows up here." Other folders: "Nothing in Archive". |
| Filter empty | "No unread messages" (or flagged, to you, with files), plus an "All" text button that resets the filter. |
| Focused empty, Other not | "Nothing in Focused", with "3 new in Other" as a link. |
| Search | Title "Results for “budget”", count in `muted`. Rows add the folder name in `muted` after the time. Matches in subject and preview are 600 (not coloured). Empty: "No results for “budget”" / "Check the spelling or try fewer words." Searching only the cached mail (D1): a one-line note at the end: "Searched mail on this computer." |
| Offline | The list works from the cache, and everything stays usable. Only the status bar says so. |
| Account needs sign-in | A bar at the top of that account's folders (the remote-pictures bar style, `warning` icon): "Sign in again to keep Work up to date." with a "Sign in" button. |

#### Reading pane (`window`)

**Toolbar** (48, padding 0 12, gap 2, `border` below): Reply, Reply all, Forward (32 text buttons
with icons) · separator (1 × 18 `border`, margin 0 8) · Archive, Delete, Move to folder, Snooze (to
be drawn), Flag, Mark as unread (32 icon buttons) · spacer · More (…). The flag and read buttons
show their current state in their icon and name ("Flag" / "Clear flag", "Mark as unread" / "Mark as
read"). Every icon button has a tooltip with its name and shortcut ("Archive  Backspace"). Below
560 px pane width, Reply/Reply all/Forward lose their labels. More: Categories ▸, Move to Other
/ Focused, Report junk, Block pictures from this sender (when allowed), Save as file (.eml), View
source.

**Header** (content padding 20 28, gap 14): subject 22/600, line height 1.25, wrapping. Sender row:
38 avatar, name 14/600, then **the sender's address in 13 `muted` on the same line** (approved 2026-12-15:
a mail client must not hide the address behind a display name), and "to you, Platform team ·
Today 09:58" (13 `muted`) below. Clicking the sender row expands full details: From, To, Cc, date
in full, each address with Copy. If the display name itself contains an address different from the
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
`.flatpakref`, `.jar`, scripts) are never opened: the card shows only Save, and its tooltip says "my-mail
doesn't open programs. Save it if you trust it." With more than 3 attachments a "Save all" text
button follows them. Downloading shows a 3 px progress bar in the card. Failure: the size line
becomes "Couldn't download. Try again" in `negative`, with a retry button.

**Body**: plain text in 15 `textSoft`, line height 1.6 (24), max width 600, with quoted lines (`> `)
indented behind a 2 px `borderStrong` bar in `muted`. HTML is sanitised in Rust, rendered with
scripts off, as wide as the pane minus padding. **HTML colours:** a message that sets no colours
takes our theme's text and background. A message that sets its own colours or backgrounds is shown
as the sender made it, on a white "paper" area (radius 8) in both themes, rather than being
inverted. Links are `link` and always underlined in bodies. Pointing at one shows its real address
in the status bar. Clicking opens the system browser. `Ctrl` `+`/`−`/`0` zoom the body (50–200 %,
remembered).

**Conversations** (to be drawn): the reading pane stacks a conversation's messages, newest on top
(Outlook's default), as cards. The newest and any unread message are expanded. Older ones are
one-line headers (sender, preview, time) that expand on click.

**States**

| State | What shows |
| --- | --- |
| Nothing selected | Centred, 15/500 `text` "Select a message to read it", below it 13 `muted` "214 messages, 7 unread". |
| Several selected | "3 messages selected" (18/600) and large secondary buttons: Archive, Delete, Move to…, Mark as read, Flag, Snooze. (to be drawn) |
| Body loading | The header shows at once from the cache. After 300 ms without the body, four static placeholder lines. |
| Body not cached and offline | "This message isn't on this computer yet. It will load when you're back online." with "Try again". |
| Body error | "Couldn't load this message." plus the reason in plain words and "Try again". A "Details" disclosure holds the technical error and a "Copy details" button. |
| Message deleted elsewhere | "This message was moved or deleted in another app." The list updates. |

#### Status bar (28, `window`, padding 0 12, gap 16, 12 `muted`, `border` above)

Left: a 6 px status dot and text, then "Inbox · 214 messages, 7 unread". Right: a context hint,
"Press ? for keyboard shortcuts" by default, and a link's real address while one is pointed at.

| Sync state | Dot | Text |
| --- | --- | --- |
| Up to date | `positive` | "Synced just now" / "Synced 5 min ago" |
| Syncing | `accent` | "Syncing…" (no spinner) |
| Offline | `warning` | "Offline · changes are kept and sync when you're back" |
| Server slow (throttled or retrying for more than 2 min) | `warning` | "Microsoft is slow to answer · trying again in 1 min" |
| Account needs sign-in | `negative` | "Work needs you to sign in again" with a "Sign in" link |
| Outbox not empty | – | "1 message waiting to send" (a second item; click opens Outbox) |

The status text is a polite live region (screen readers hear changes, at most once per 10 s for
the same state).

### 3.2 The writing window

A separate top-level window for each draft (New mail, Reply, Reply all, Forward). Default 1000 × 760,
`window` surface, the same client-side decorations as the main window. Inline replies in the
reading pane are not in this scope: one editor, one behaviour.

| Area | Spec |
| --- | --- |
| Title bar (44) | Centred: subject (13 `textSoft`), "New message" while it is empty. Minimise, Maximise, and Close, whose name is "Close and keep the draft". |
| Action bar (52, padding 0 12 0 16, gap 8) | **Send** (primary, 36 tall, normalised from the drawn 34, send icon), `kbd` "Ctrl Enter", separator, **Attach** (text button with icon), spacer, save state (12 `muted`), **Discard draft** (trash icon button). |
| From (44 row) | Label 64 wide 13 `muted`. Account picker (text button "Work · Microsoft 365" with a chevron). With a single account it is plain text. |
| To (44 row) | Recipient chips (26, pill, `selectionInactive`, 13 `text`, remove button 20 with a 24 px target), then the input (14). "Cc" and "Bcc" text buttons on the right reveal their rows (and are remembered per draft). |
| Subject (44 row) | 15/600 input. |
| Formatting bar (44, `role=toolbar`) | Bold, Italic, Underline · Bulleted list, Numbered list, Quote, Link, Text colour (swatch shows the current colour), Clear formatting. Buttons show their on/off state with `selection` fill and accent outline. |
| Body (padding 18 24) | 15 `text`, line height 1.6. The signature block is drawn in `muted` 14 so it is recognisable. It is sent without a colour, like the rest of the text. Replies end with "Show quoted text" (26, outlined), which expands the original. |
| Attachment tray (border above, padding 12 16, gap 10, wraps) | Cards 240–300 wide as in the reading pane, with Remove instead of Save. While uploading: "18.4 MB · uploading, 62%" and a 3 px bar (`selectionInactive` track, `accent` fill), and the button becomes "Cancel the upload of …". Dropping files anywhere on the window attaches them. While dragging, a 2 px `accent` frame and "Drop to attach" (15/500) cover the body. |

**Recipients.** Typing suggests addresses from mail on this computer (people you wrote to and who
wrote to you, by frequency and recency), in a `raised` popup with name and address per row. `Enter`,
`Tab`, `,` or `;` turn the text into a chip. Pasting a list makes one chip per address.
`Backspace` in an empty input selects the last chip, and pressing it again removes it. A chip
that isn't a valid address gets a `negative` outline, a warning icon and the tooltip "This isn't a
valid address". Double-click or `Enter` on a chip edits it.

**Saving.** The draft is a server draft. It is saved 2 s after typing stops, on blur and on close.
States in the action bar: "Saving…", "Draft saved 09:51 · also in Outlook on your phone" (as drawn),
"Saved on this computer · syncs when you're back online" (offline), and "Couldn't save the draft
online · kept on this computer" with a `warning` icon. Nothing is ever only in memory.

**Sending** (`Ctrl+Enter`, `Alt+S`, or Send):
- No recipient: nothing is sent. The To row shows "Add at least one recipient" (13 `negative`)
  and gets focus.
- An invalid chip: the same, "Fix or remove “mara@”".
- The text mentions an attachment ("attached", "attachment", "enclosed") and there is none: a bar
  above the body says "Did you mean to attach a file?" with "Attach…" and "Send anyway". This is
  the one check before sending (industry standard), decided in Rust.
- No subject: sent without asking. The toast says "(no subject)", and Undo covers it.
- Uploads still running: sending is allowed, and the message waits in the outbox until they finish.
- Otherwise the window closes at once and the main window shows the undo-send toast (§3.8).

**Closing** (Close button or `Ctrl+W`) keeps the draft, with no question asked. **Discard draft**
deletes it and shows "Draft discarded" with Undo in the main window.

**States**: opening a reply shows the editor at once, with the quoted original filled in when it
arrives. Offline: everything works and the draft and sending wait (status text above). Attachment
too large for the server: the card shows the server's reason in `negative` and the file is not sent.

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

**Sign-in states** (all in the same card; the states other than first start and the consent card
are **to be drawn**):

| State | Content |
| --- | --- |
| Waiting for the browser | "Finish signing in in your browser" (20/600), a 16 px spinner, "Didn't see a page? Open it again" (text button), "Copy the link" (for another browser), Cancel. It waits as long as needed. Cancel stops the loopback listener. |
| Browser couldn't be opened | "Couldn't open your browser." with the link in `mono` and Copy. The rest is as above. |
| Signed in | "Getting your mail…" for at most a moment, then the main window, already showing the cached Inbox as it fills. |
| Cancelled in the browser | "Sign-in was cancelled." with "Try again". |
| Already added | "This account is already in my-mail." with "Go to it". |
| Offline | "You're offline. Connect to the internet to add an account." The primary button reads "Try again". |
| Blocked by the organisation's rules (conditional access and the like) | "Your organisation's rules don't allow signing in from here." plus "Ask your IT team; this code helps them:" and the AADSTS code in `mono` with Copy. |
| Anything else | One plain sentence, "Try again", and "Details" with the technical error and "Copy details". |

**When the organisation must approve the app** (`AADSTS65001`, `AADSTS90094` and their kin;
padding 28 32, gap 12):
- 36 px circle (`avatar` fill) with the `warning` sign, and "Your organisation needs to approve
  my-mail first" (20/600, line height 1.3);
- "Only an administrator can allow a new app for this work account. Nothing is wrong with your
  account. Send this to your IT team:" (14/1.5 `textSoft`);
- the message (`window` fill, `border`, radius 8, padding 12 14, 13/1.5 `textSoft`, selectable), as
  drawn, with the real client id in `mono` where the drawing has the placeholder:
  > Hello, I would like to use my-mail, a free and open-source mail client, with my work account. It
  > needs administrator consent in Microsoft Entra ID to read and write my mail, send mail as me and
  > change my mailbox settings.
  > Application (client) ID: `<client id>`
  > Thank you.
- **Copy message** (primary, 36) shows "Copied" for 2 s. **Try again** (secondary) restarts sign-in;
- below a divider: "Your IT team registered its own app?" (14/500), two fields side by side
  (gap 12): "Application (client) ID" and "Directory (tenant) ID" (labels 12 `muted`; inputs 36,
  `window` fill, `border`, radius 6, `mono` 13, placeholder `xxxxxxxx-xxxx-…`), then **Sign in with
  these** (secondary). The client id must be a GUID. The tenant may be a GUID or a domain
  (`contoso.onmicrosoft.com`). Invalid input shows a 12 `negative` line under the field, "This
  doesn't look like an ID: it has the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx", and the button
  stays enabled (pressing it focuses the first wrong field).
- a "Back" text button (top left of the card) returns to first start.

Adding a second account: the palette ("Add an account"), Settings → Accounts, or the account
context menu. It shows the same card in a dialog over the main window.

### 3.4 Command palette (`Ctrl+K`; also `Ctrl+Shift+P`) (to be drawn)

- A `raised` panel, 560 wide, `borderStrong`, radius 8, 72 px from the top of the window,
  horizontally centred, with no scrim. A text input (18) with the placeholder "Type a command or a
  folder…", then up to 8 result rows (36: icon 16, name 14, context in `muted` such as the folder's
  account, and the shortcut as a `kbd` on the right).
- The commands come from the core for the current context (selection, focused pane, window), so the
  palette, menus and shortcuts never disagree. Empty input shows recent commands first, then all of
  them grouped (Message, Go to, Create, View, Account, Help). Matching is fuzzy over names and
  aliases ("trash" finds Delete, "rsvp" finds Accept/Maybe/Decline). Folder names appear as
  "Go to Projects" and, with messages selected, "Move to Projects".
- `Up`/`Down` move, `Enter` runs, `Esc` or `Ctrl+K` closes. Commands that need input (Snooze…,
  Move to…) continue in the same panel. No match: "No command matches “xyz”".
- In the writing window `Ctrl+K` inserts a link (Outlook's and Word's key), so the palette is
  `Ctrl+Shift+P` there.

### 3.5 Snooze (to be drawn)

- Where: a clock icon button in the reading toolbar between Move and Flag, in the row context menu,
  in the palette, and `Ctrl+H`.
- A `raised` menu: **Later today** (3 hours from now, rounded up to the hour; not offered after
  18:00), **Tomorrow** (08:00), **This weekend** (Saturday 08:00; not offered on Saturday or
  Sunday), **Next week** (Monday 08:00), **Choose a date and time…** (a date grid and a time field
  in the same popup). Each row shows its exact time on the right in `muted` ("Tue 08:00").
- The message leaves the list at once, and a toast says "Snoozed until tomorrow 08:00" with Undo.
  It lives in the account's **Snoozed** folder (a real server folder), whose rows show the wake
  time. At the wake time it returns to the Inbox as unread, on top. **Unsnooze** (menu and palette)
  brings it back now.

### 3.6 Focused and Other (to be drawn)

Placement and behaviour are in §3.1 (List). Notifications (D1) are only for Focused mail when the
tabs are on. Other shows a count, never a notification.

### 3.7 Density (to be drawn)

Comfortable (as drawn) or Compact, set in Settings and in the list's Sort and view menu. Values in
§2.7. It changes live, and the selection and scroll position are kept.

### 3.8 Toasts, undo and undo send (to be drawn)

- **Toast**: `raised`, `borderStrong`, radius 8, height 44, 320–560 wide, padding 0 4 0 14, bottom
  centre of the main window 12 px above the status bar. Message 13 `text`, then text buttons in
  `accent` ("Undo", "Try again"…), then a close icon button. One at a time: a new toast replaces the
  old. A toast stays 6 s, longer while it is hovered or holds focus. Errors stay until closed, with
  a `negative` icon before the text.
- **Undo** is not tied to the toast. `Ctrl+Z` undoes the last action and keeps going back through
  this session's last 20 (archive, delete, move, flag, read, snooze, categories, Focused/Other).
  The toast is only the visible shortcut.
- **Undo send**: Send closes the writing window, and the toast reads "Sending “Thursday deploy…” in
  10 s" with **Undo**. The number counts down each second visually, and is announced only once.
  Undo (or `Ctrl+Z` while it shows) reopens the writing window with everything as it was. When the
  time is up: "Sent", for 3 s. Offline: "Will send when you're back online", and the message waits in
  the outbox. Failure: an error toast "Couldn't send “…”: <reason>" with "Open draft". The message
  stays in the outbox and the status bar counts it. The delay is a setting (Off, 5, 10, 20, 30 s;
  default 10). Quitting with a message in its undo window sends it right away (the user asked to
  send). If offline, it stays in the outbox for the next start.
- **Permanent deletion** (`Shift+Delete`, or Delete inside Deleted Items) is the one confirmation:
  a dialog (`raised`, radius 12, on `scrim`) "Delete 3 messages permanently? This can't be undone."
  with **Delete** (`negative` text on a secondary button) and **Cancel** (focused by default).

### 3.9 Not yet drawn, needed in this scope

Settings (appearance, accent, density, text size, reduce motion, title bar, undo-send delay,
Focused/Other and signatures per account, accounts), the keyboard shortcuts overlay (`?`), the
agenda, multi-selection, conversations in the reading pane, categories (colour dot + name in rows
and the header), "Propose a new time", sign-in waiting and error states, and every empty and error
state described above. Each one is drawn and approved before it is built.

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
| `Ctrl+Z` | Undo the last action (repeatable, 20 deep) | universal |
| `Ctrl+K`, `Ctrl+Shift+P` | Command palette | owner-approved; VS Code |
| `Ctrl+1` / `Ctrl+2` | Mail / Calendar | Outlook |
| `Ctrl+Shift+I` | Go to Inbox | Outlook |
| `Ctrl+Y` | Go to folder… | Outlook |
| `Ctrl+B` | Hide / show the folder list | VS Code (no Outlook key; `Alt+F1` is the launcher on Linux desktops) |
| `F6` / `Shift+F6` | Next / previous pane (folders → list → reading → header) | Outlook, GNOME |
| `F9`, `F5` | Sync now | Outlook `F9` |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Focused ↔ Other | tab convention |
| `Ctrl+.` / `Ctrl+Shift+.` | Next / previous message, from anywhere | Outlook `Ctrl+.` (its `Ctrl+,` is Settings here) |
| `Ctrl+,` | Settings | Linux convention |
| `?`, `Ctrl+?`, `F1` | Keyboard shortcuts | Outlook on the web, GNOME |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Zoom the message body | browsers |
| `Esc` | Close the open popup; in search, clear it and return to the list; in the reading pane, return to the list | |

**In the list**: `Up`/`Down` move, `Home`/`End`, `Page Up`/`Page Down`, `Shift+arrows` extend the
selection, `Ctrl+Space` toggles a row, `Ctrl+A` selects all, `Enter` moves focus to the reading
pane (or opens a draft), `Right`/`Left` expand/collapse a conversation, `Space`/`Shift+Space`
page the reading pane, `Menu`/`Shift+F10` opens the context menu.

**In the folder pane**: `Up`/`Down`, `Right`/`Left` expand/collapse, `Enter` opens the folder and
moves focus to the list, `Menu`/`Shift+F10` context menu.

**In the reading pane**: arrows and `Page Up`/`Page Down`/`Space` scroll, `Tab` walks the header,
invitation buttons, pictures bar, attachments and links. `Esc` returns to the list.

**In menus and the palette**: `Up`/`Down`, `Enter`, `Esc`, first letters jump (menus only).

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
| `Ctrl+Shift+V` | Paste as plain text | browsers, GNOME |
| `Ctrl+Z` / `Ctrl+Shift+Z`, `Ctrl+Y` | Undo / redo typing | universal |
| `Ctrl+Shift+P` | Command palette | |

### 4.3 Focus order

- **Main window, at start:** the message list, on the selected (or first) row.
- **`Tab` order:** header (folder toggle → search → window buttons) → folder pane (New mail →
  Favourites and folders as one tree, a single tab stop → next-meeting card → Mail → Calendar →
  Settings) → list (Select → Sort and view → Focused/Other → chips (one tab stop, arrows move
  between them) → rows (one tab stop, arrows inside)) → reading pane (toolbar, one tab stop with
  arrows inside → sender → invitation buttons → pictures bar buttons → attachments → links in the
  body) → status bar links.
- **`F6`** jumps between panes and remembers where focus was in each.
- **Writing window:** To (or the body when replying) → Cc → Bcc → Subject → body → attachments →
  action bar (Send → Attach → Discard) → From. Formatting buttons are one tab stop (arrows inside).
  `Shift+Tab` goes back.
- **Popups and dialogs** take focus when they open and return it to where it was when they close.
  The palette's input has focus. Dialogs focus the safe button.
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
  toasts are alerts.
- **Rows speak in one sentence.** For example: "Unread. Priya Raman. Invitation: Q1 planning. 09:58.
  Meeting invitation, has attachments." The order is state, sender, subject, time, then extras. The
  preview is the accessible description.
- **Announcements** (`Accessible.announce`, Qt 6.8+): toasts (polite; errors assertive), sync state
  changes (polite, de-duplicated), search result counts. The undo-send countdown is announced
  once: "Sending in 10 seconds. Press Control Z to undo."
- **Not by colour alone.** Unread: weight and dot. Selected: fill and accent bar/outline (to be
  drawn). Flagged, importance and errors: icon plus text. Focus: ring. Links in bodies: underlined.
- **Contrast** as in §2.2, checked by `theme_contrast` for both themes (default accent; every accent
  once the accent setting exists). Higher
  contrast follows the portal.
- **Targets**: every pointer target is at least 24 × 24 (WCAG 2.2 AA 2.5.8). Ours are 32 or more,
  except the recipient-chip remove button, which is drawn at 20 and has a 24 px hit area.
- **Keyboard**: everything in §4. No keyboard trap: the HTML body view hands `Tab` back to the app
  after its last link.
- **Tooltips** appear after 600 ms on hover and on keyboard focus, stay while pointed at, and close
  with `Esc` (WCAG 1.4.13). They include the shortcut.
- **Time**: every timed thing can be extended or reversed. Undo send is a setting up to 30 s or
  off. Toasts wait while focused. `Ctrl+Z` works after a toast has gone.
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
- **Numbers** are digits. Sizes are "212 KB", "18.4 MB".
- **Dates and times:** the *conventions* follow the system locale (`LC_TIME`): 12- or 24-hour clock,
  day-before-month or month-before-day, and the first day of the week (agenda, date picker). The
  *words* are always English: "Today", "Yesterday", "Mon", "December". So en_US gives "Dec 12,
  2:00 PM", and de_DE or en_GB give "12 Dec, 14:00". Formatting is done in Rust from the locale's
  conventions, never from a translated name table.

---

## 7. Decisions

All on 2026-12-15, with design D approved by the owner the same day.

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
| `warning` is for icons and shapes only, and `faint` for disabled things only | Neither reaches 4.5:1 as text in both themes. |
| Solid 2 px accent focus ring, keyboard-only | ≥ 3:1 on every surface, including the selection, and no rings on mouse clicks. |
| No shadows at all, `raised` surfaces outlined with `borderStrong` | Calm and flat, as the principle says, and popups still separate. |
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
| Snoozed, Focused/Other, density, palette and undo send placed as described, all to be drawn | Owner-approved features, placed where Outlook users look for them. |
| `Backspace` = Archive, `Delete` = Deleted Items, `Shift+Delete` = permanent with confirmation | Outlook's keys. The only confirmation is for the one action that cannot be undone. |
| `Ctrl+Q` = Mark as read (Outlook), with no Quit shortcut | A misfire is harmless one way and disruptive the other. |
| `Ctrl+K` = palette in the main window, `Ctrl+K` = link in the writing window, `Ctrl+Shift+P` = palette everywhere | Keeps the approved palette key and the editor key every writer knows. |
| `Ctrl+B` folder list, `Ctrl+H` snooze, `Ctrl+Tab` Focused/Other, `Ctrl+,` Settings, `F9` sync | Outlook has no key, or its key clashes with the Linux desktop. Each choice is the nearest common convention. |
| No single-letter shortcuts except `?` | Typing can never trigger an action by accident. |
| Undo instead of confirmation, with a 20-step `Ctrl+Z` history beyond the toast | Fewest steps and nothing lost. Undo also works after the toast has gone (WCAG timing). |
| Undo send 10 s by default (setting: off/5/10/20/30), quitting sends pending mail | Owner-approved, and the user's intent to send is kept. |
| Invitation answers also wait 10 s in the outbox | The same certain Undo as sending. |
| One confirmation before sending: a missing attachment the text mentions; no question for an empty subject | It catches the common mistake without nagging, and undo send covers the rest. |
| Writing in its own window for new mail, replies and forwards (no inline replies in this scope) | As drawn: one editor and one behaviour. |
| Closing the writing window keeps the draft without asking, and `Esc` never closes it | Nothing is lost, and no accidental closes. |
| Show the sender's address next to the name in the reading header (drawn and approved 2026-12-15) | Display names are trivially spoofed, and mail is untrusted. |
| HTML messages with their own colours are shown on white paper; others take the theme | Avoids broken inverted newsletters in dark mode, while plain messages still match the theme. |
| Attachments open only on click, and program files are never opened, only saved | The untrusted-content rule made visible. |
| Static placeholders instead of shimmer, and no sync spinner | Calm, and nothing loops. |
| The next-meeting card covers all accounts and shrinks to "Nothing else today" | It is always useful, and never empty chrome. |
| Toasts at the bottom centre, one at a time, 6 s, errors stay | Predictable, and only one thing speaks at a time. |
| Sign-in is one centred card whose content changes by state | The two drawn cards are states, not a layout. |
| Tenant field accepts a GUID or a domain; the client id must be a GUID | Entra accepts both for the tenant. |
| English only, British spelling, sentence case | The owner's rule; matches the drawings and the docs. |
| Date/time conventions from the system locale, words always English | People read their own clock and date order, and the product stays English. |
| Folder and category names shown as the server gives them | They are the user's data, not our words. |
| Text size setting 90–150 % and the portal's higher-contrast preference honoured | Accessibility without depending on any one desktop. |
