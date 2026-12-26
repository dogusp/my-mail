# Design

How my-mail looks and behaves. The owner approved **design D** on 2026-12-15: the main screen (dark
and light), the writing window, and first start with sign-in (including the admin-consent case and the
organisation's own app registration). Every other screen of the product followed until 2026-12-23. This file turns
those drawings into rules that `qml-ui` builds from. Every value here belongs in `app/qml/Theme.qml` and nowhere else.

**The owner's rule for the look (2026-12-15):** a screen is drawn on the design canvas and approved by
the owner before any interface code is written for it. Anything below marked **(to be drawn)** is
decided in words only. It gets drawn and approved before it is built. What has no drawing yet is listed in §3.11.

The visual language comes from the owner's my-kde theme, since 2026-12-23 in its version 2.9: neutral greys, the eight accent
colours of macOS, round window buttons, Ubuntu Sans and thin stroke icons. my-mail shares no code with my-kde. The values it uses
are restated here, and the few places where it differs are called out.

---

## 1. Principles

1. **The same on every desktop**, on Linux first, on Windows and macOS from the same code (2026-12-23). The app draws its controls
   and, on Linux and Windows, the title bar and the window buttons. Fonts and icons are bundled. What is taken from
   the system: the light/dark preference, the accent colour (when the user picks "System"), reduced motion and higher contrast (on
   Linux through freedesktop portals); on Windows the colours of a contrast theme and the snap layouts (§3.45); on a Mac
   its three window buttons, its menu bar and its keys (§3.46). Notifications are drawn by the system everywhere.
2. **Familiar to people leaving Outlook.** Three panes (folders, list, reading). Outlook's words
   (Inbox, Focused, Other, Archive, Junk Email) and Outlook's shortcuts (`Ctrl+E` search,
   `Ctrl+R` reply, `Ctrl+Shift+R` reply all, `Ctrl+F` forward, `Ctrl+Enter` send, `Backspace` archive,
   `Insert` flag, `Ctrl+Q`/`Ctrl+U` read/unread). Where Outlook and the Linux convention collide, the
   choice is written in §4.
3. **Keyboard first.** Every action can be reached from the keyboard. The frequent ones have direct
   keys and everything else is in the command palette. Focus is always visible.
4. **Fewest steps, nothing lost.** Actions take effect at once and offer **Undo** instead of
   asking first. Confirmation dialogs are only for things that cannot be undone, or that other people are told with a
   message one may want to add; §3.12 has the complete list. Drafts are saved all the time, and closing a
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

Hex values for the default accent (blue). The neutral colours are those of my-kde 2.9 (drawn and approved on 2026-12-23, board
Header2Colours). The accent-derived rows are computed by the rule in §2.3.

| Token | Dark | Light | Used for |
| --- | --- | --- | --- |
| `window` | `#323232` | `#ececec` | what surrounds: header, folder pane, status bar, writing window, first start; cards and boxes that stand on `pane` |
| `pane` | `#1e1e1e` | `#ffffff` | what is read: message list, reading pane, the calendar's work hours, dialogs; the search field and cards that stand on `window` |
| `raised` | `#383838` | `#fafafa` | menus, popups, tooltips, toasts, the command palette |
| `border` | `#464646` | `#d5d5d5` | separators, outlines of cards, chips, fields and secondary buttons |
| `borderStrong` | `#656565` | `#b2b2b2` | outline of everything that floats: menus, popups, toasts, and dialogs (which are `pane` filled, §3.9). In higher contrast every border is this one, in stronger greys (§2.2) |
| `text` | `#e0e0e0` | `#242424` | primary text, titles, sender and subject; the signs of the window buttons |
| `textSoft` | `#d0d0d0` | `#3b3b3b` | body text, toolbar labels, secondary text on `selection` and `selectionInactive` |
| `muted` | `#b4b4b4` | `#636363` | metadata: times, previews, counts, labels, placeholders, idle icons (dark is lighter than my-kde's `#a6a6a6`, see §2.2) |
| `faint` | `#8a8a8a` | `#8a8a8a` | **disabled** text and icons, and purely decorative marks (the drag grip in Settings → Accounts). It never carries information (fails 4.5:1) |
| `accent` | `#47b0ff` | `#0062b8` | links, text buttons, unread dot and counts, focus ring, progress, active tab underline, the bar and the outline of what is selected. Never a fill with words on it |
| `accentHover` | `#75c4ff` | `#004c90` | links and text buttons under the pointer (links also get an underline) |
| `accentFill` | `#0161ae` | `#036ac9` | the fill of primary buttons, of the chosen row in a list of content and of the chosen day in a month, with `accentOn` on it |
| `accentFillHover` | `#136cb4` | `#1574cd` | a primary button under the pointer |
| `accentFillPress` | `#01569b` | `#035eb3` | a primary button while pressed |
| `accentOn` | `#ffffff` | `#ffffff` | text and icons on `accentFill`, and the mark or knob on `controlOn` |
| `controlOn` | `#0091ff` | `#036ac9` | a switch, check box or round choice that is on. Only a mark stands on it, never words |
| `link` | = `accent` | = `accent` | links in our own interface and in message bodies |
| `selection` | `#2a4a62` | `#d1e3f2` | the quiet selection: folder, section of Settings, chip, tab, segment, date strip, marked row of a picker; selected text; the words that were searched for |
| `selectionInactive` | `#464646` | `#dcdcdc` | selected rows while another window is in front; recipient chips; the remote-pictures bar; progress track |
| `avatar` | `#3c3c3c` | `#e0e0e0` | the circle behind initials |
| `paper` | `#ffffff` | `#ffffff` | the sheet under a message that brings its own colours (M3) |
| `paperText` | `#232831` | `#232831` | the text on `paper` that has no colour of its own, in both themes. The paper, its text and its links stayed as they were on 2026-12-23 |
| `paperLink` | `#005db9` | `#005db9` | the same for links |
| `paperSelection` | `#d1e3f2` | `#d1e3f2` | the bands of the words that were searched for (§3.16) on `paper`: the light theme's `selection`, following the accent, in both themes |
| `paperDark` | `#121212` | `#121212` | the same sheet when the message on it is darkened (§3.1): what the engine makes of white. Only the dark theme has it |
| `paperDarkSelection` | `rgba(71,176,255,0.35)` | `rgba(0,98,184,0.35)` | the bands of the words that were searched for on `paperDark`: `accent` at 35 %. The engine lightens a dark band; a thin one stays dark enough for `textSoft` (6:1) |
| `hover` | `rgba(224,224,224,0.07)` | `rgba(36,36,36,0.06)` | overlay under the pointer: `text` at 7 % (dark) and 6 % (light) |
| `press` | `rgba(224,224,224,0.11)` | `rgba(36,36,36,0.10)` | overlay while pressed or while the control's menu is open |
| `titleButton` | `rgba(224,224,224,0.09)` | `rgba(36,36,36,0.09)` | the circle of a window button at rest (§3.1), and the circle round a chip's × |
| `titleButtonHover` | `rgba(224,224,224,0.16)` | `rgba(36,36,36,0.16)` | the same under the pointer |
| `titleButtonPress` | `rgba(224,224,224,0.20)` | `rgba(36,36,36,0.20)` | the same while pressed |
| `focusRing` | = `accent` | = `accent` | 2 px keyboard focus ring; inside a row that is `accentFill` it is `accentOn` |
| `positive` | `#55d976` | `#207a37` | "You are free then", the synced dot, the lock on first start |
| `warning` | `#ffde33` | `#685200` | flag, conflict, offline dot, sign-in warning and lock circles; as **text** only for the account warning line in Settings → Accounts |
| `negative` | `#ff7577` | `#7d1b1e` | errors, high importance, failed sending, invalid recipient, destructive menu items ("Remove from my-mail") |
| `negativeHover` | `#ff9ea0` | `#7d1b1e` | a destructive menu item under the pointer (dark: `mix(negative, white, 0.30)`, §2.2; light: unchanged) |
| `scrimTint` | `window` at 0.45 | `window` at 0.45 | first scrim layer behind a modal dialog: it dims the window toward its own ground (the drawing shows the window at 55 %) |
| `scrim` | `rgba(0,0,0,0.40)` | `rgba(36,36,36,0.20)` | second scrim layer, over `scrimTint` |

**Which ground.** What is read stands on `pane`, what surrounds it on `window`. A card, box or field on `window` is filled with `pane`, one on `pane`
with `window`, so it always differs from what is round it.

**State overlays.** For hover and press, the state colour is drawn over whatever is underneath. A
selected row shows no hover overlay. Three exceptions:
- a **primary button** changes its fill: `accentFillHover` under the pointer (`accentFill` mixed with 7 % white), `accentFillPress`
  while pressed (with 11 % black);
- a **text button** (`tx`) under the pointer gets the `hover` overlay and its text turns
  `accentHover`;
- a **destructive menu item** under the pointer gets the overlay and its text turns `negativeHover`.

**Two selections** (approved on 2026-12-23, board Header2Colours).
- **The chosen row of a list of content** (messages, results of a search, the Outbox, the agenda, contacts) is filled with `accentFill`. Everything on it
  is `accentOn`: words, the unread dot, every icon with the flag among them, a calendar's shape. The picture keeps `avatar`, with initials in `text`. The
  dot of a category keeps its colour and gets a 1 px ring in `accentOn`. Found words have a 1 px line in `accentOn` under them in place of their band. The
  ticked box is white (`accentOn`) with its mark in `accentFill`, and so is a primary button on the row (Join). When several rows are selected, all of
  them look so.
- **Everything else that is on or chosen** (folder, section of Settings, chip, tab, segment, format button, marked row of the palette and of pickers, a
  folder one drags to) is filled with `selection`. Its words are `text`, `muted` becomes `textSoft`, `accent` words (unread counts) become `text`,
  icons keep their colours.
- **While another window is in front** both are `selectionInactive`, with words in `text` and `textSoft` and icons in their own colours.
- Rows have the fill alone, without a strip at the leading edge (the owner, 2026-12-26: the look stays plain). Chips and segments keep the 1 px `accent`
  outline. On the dark `pane` the fill is 2.6:1 and `selection` 1.8:1, below the 3:1 of WCAG 1.4.11; what is chosen is therefore also said in words:
  the open folder and section stand as the title beside them, the open message in the reading pane, and a screen reader hears "selected".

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
| Text field | none (its fill is dropped, so the field sits flush on its ground) | 1 px `border` (unchanged) | value and placeholder `faint` |
| Check box, switch | off: none, on: `faint` | 1 px `border` | mark or knob in `window` |
| Menu item, palette row | none | none | name and shortcut `faint` |

A **read-only** field is not disabled. It keeps the normal look and its text stays selectable.
Disabled controls are exempt from WCAG's contrast minimums. As a check, `faint` on
`selectionInactive` is 2.7:1 in dark and 2.5:1 in light, so a disabled primary
button is still legible.

### 2.2 Contrast

WCAG 2.x relative luminance, computed from the hex values above. Body text needs 4.5:1. Large text
(≥ 18.66 px bold, ≥ 24 px regular), icons, focus rings and other UI parts need 3:1. The
`theme_contrast` test (`app/tests/qml.rs`) reads both tables below and measures every pair on
Theme's own colours with the default accent, blue: each pair meets its minimum (by its row: text
4.5:1, icons and the focus ring 3:1, disabled exempt), a pair marked ✗ still fails and its
replacement passes, and every value here is the measured one rounded to the decimals it is written
with. An overlay is measured the way Qt Quick draws it, 8 bits a channel (an alpha of 0.07 is 18/255, one of 0.06 is
15/255). The values of 2026-12-23 were computed by the same formula and wait for the test to confirm them. Wherever the test and this
table disagree, the test is right and the table gets corrected. All eight accents are in §2.3.

**Dark**

| Foreground | on `window` | on `pane` | on `raised` | on `selection` | on `selectionInactive` | on `avatar` | on `hover` over `window` | on `hover` over `pane` | on `hover` over `raised` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `text` | 9.7 | 12.6 | 8.9 | 7.1 | 7.1 | 8.4 | 8.1 | 10.6 | 7.4 |
| `textSoft` | 8.3 | 10.8 | 7.6 | 6.0 | 6.1 | 7.2 | 6.9 | 9.1 | 6.3 |
| `muted` | 6.2 | 8.0 | 5.7 | **4.49 ✗** → `textSoft` | 4.6 | 5.3 | 5.1 | 6.8 | 4.7 |
| `accent` | 5.4 | 7.1 | 5.0 | **4.0 ✗** → `text` | **4.0 ✗** → `text` | 4.7 | 4.5 | 6.0 | **4.1 ✗** → `accentHover` |
| `accentHover` | 6.8 | 8.8 | 6.2 | – | – | – | 5.6 | 7.4 | 5.2 |
| `positive` | 7.1 | 9.2 | 6.5 | 5.1 | 5.2 | – | – | – | – |
| `negative` | 4.9 | 6.4 | 4.5 | **3.6 ✗** → `text` | **3.6 ✗** → `text` | – | – | 5.4 | **3.7 ✗** → `negativeHover` |
| `negativeHover` | – | – | – | – | – | – | – | – | 5.0 |
| `warning` | 9.6 | 12.5 | 8.8 | 7.0 | 7.1 | 8.3 | 8.0 | 10.5 | 7.3 |
| `faint` (disabled) | 3.7 | 4.8 | 3.4 | – | 2.7 | – | – | – | – |
| `focusRing` | 5.4 | 7.1 | 5.0 | 4.0 | 4.0 | 4.7 | – | – | – |
| `accentOn` on `accentFill` | 6.3 (hover on `accentFillHover` 5.5, press on `accentFillPress` 7.5) | | | | | | | | |

**Light**

| Foreground | on `window` | on `pane` | on `raised` | on `selection` | on `selectionInactive` | on `avatar` | on `hover` over `window` | on `hover` over `pane` | on `hover` over `raised` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `text` | 13.1 | 15.5 | 14.9 | 11.8 | 11.3 | 11.8 | 11.8 | 13.9 | 13.3 |
| `textSoft` | 9.5 | 11.2 | 10.7 | 8.5 | 8.2 | 8.5 | 8.5 | 10.0 | 9.6 |
| `muted` | 5.1 | 6.0 | 5.8 | 4.6 | **4.4 ✗** → `textSoft` | 4.6 | 4.6 | 5.4 | 5.2 |
| `accent` | 5.2 | 6.1 | 5.9 | 4.6 | **4.45 ✗** → `text` | 4.6 | 4.6 | 5.5 | 5.2 |
| `accentHover` | 7.3 | 8.6 | 8.3 | – | – | – | 6.5 | 7.7 | 7.4 |
| `positive` | 4.6 | 5.4 | 5.2 | – | – | – | – | – | – |
| `negative` | 8.7 | 10.3 | 9.8 | 7.8 | 7.5 | – | – | 9.2 | 8.8 |
| `negativeHover` | – | – | – | – | – | – | – | – | 8.8 |
| `warning` | 6.4 | 7.5 | 7.2 | 5.7 | 5.5 | 5.7 | 5.7 | 6.7 | 6.4 |
| `faint` (disabled) | 2.9 | 3.5 | 3.3 | – | 2.5 | – | – | – | – |
| `focusRing` | 5.2 | 6.1 | 5.9 | 4.6 | 4.5 | 4.6 | – | – | – |
| `accentOn` on `accentFill` | 5.4 (hover on `accentFillHover` 4.8, press on `accentFillPress` 6.4) | | | | | | | | |

**What the numbers changed**

| Pair | Ratio | What is done |
| --- | --- | --- |
| my-kde's dark `muted` `#a6a6a6` as a key in a menu under the pointer | 4.0 | dark `muted` is `#b4b4b4` (4.7 there, 6.2 on `window`) |
| white on macOS's own blue | 3.2 dark, 3.5 light | words stand on `accentFill` (6.3 / 5.4); the bright one is the dark `controlOn` and carries only marks, which need 3:1 |
| dark `accent` on `accentFill`: ring, dot and links on a chosen row | 2.7 (light 1.1) | everything on it is `accentOn` (6.3 / 5.4), the focus ring inside the row too |
| light `warning` on `accentFill`: the flag of a chosen row | 1.4 (dark 4.7) | it is `accentOn` there in both themes; its shape says what it is |
| **state** of what is selected against its ground (WCAG 1.4.11): `accentFill` on `pane`; `selection` on `window` | 2.6 dark, 5.4 light; 1.4 dark, 1.1 light | the fill stays, and a second cue comes with it: for a row or folder the title or the message beside it (its strip went on 2026-12-26, §2.1), for a chip or segment the 1 px `accent` outline |
| dark `negative` on a menu row under the pointer ("Remove from my-mail") | 3.7 | it turns `negativeHover` (5.0 there). Light `negative` passes (8.8) and stays |
| `muted` and `accent` on `selection` and `selectionInactive` | 4.0 to 4.6 | `textSoft` and `text`, in both themes and also where one of them would just pass: one rule |

**The window buttons** (icons, 3:1), `text` on their circle over `window`: at rest 7.6 dark, 11.1 light; under the pointer 6.3 and 9.7; pressed 5.7 and
8.9; `muted` while another window is in front 4.9 and 4.3.

`faint` stays below 4.5:1 on purpose and is only allowed for disabled things and decorative marks,
which WCAG exempts.
`border` (1.4:1 on `window` in dark) is decorative. Every bordered control is identified by its label, icon or
placeholder, and its focus ring is ≥ 3:1. When the portal asks for higher contrast (§2.10), borders
become `borderStrong` and `muted` becomes `textSoft`. `borderStrong` itself is then `#969696` in dark and `#767676` in light (2026-12-26), so
that a line is seen at 3:1 on whatever it stands on (WCAG 1.4.11): on `window` 4.3 dark and 3.8 light, on `pane` 5.6 and 4.5, on `raised`
4.0 and 4.4, on `selection` 3.2 and 3.5, on `selectionInactive` 3.2 and 3.3. The greys of the table had 1.8 to 2.9 there.
`tst_Theme` computes it.

### 2.3 Accent colours

The accent is a setting: **System** (the portal's `accent-color`), or one of macOS's eight accents, which my-kde has since 2.9
(approved on 2026-12-23, board Header2Colours). Each has a base for dark and one for light. Blue is the default.

**How a base colour becomes tokens.** This is my-kde 2.9's rule plus one guard. It is written in Rust, because it is logic, and exposed to `Theme`.
`mix(a, b, t)` blends each 8-bit sRGB channel, `a + (b − a)·t`, and rounds half to even. **Deepen** makes a colour darker in OKLCH: its lightness goes
down in steps of 0.002, its hue stays, and it keeps as much of its chroma as sRGB holds (less by steps of 0.002 until the colour exists).

1. **accent** = `mix(base, white, t)` in dark, `mix(base, black, t)` in light, for the smallest `t` in 0.00, 0.01 … 1.00 with contrast ≥ 4.8 against
   both `window` and `pane`,
2. and with the **guard (my-mail's addition)**: ≥ 4.5 on `raised`, on `avatar`, and on `text` at 18/255 over `window` and over `pane` (the dark `hover`; light
   uses the same, though its own is a little weaker), measured before it is rounded to 8 bits. Without this a folder's unread count fails when the pointer is over it.
3. **accentHover** = `mix(accent, white, 0.25)` in dark, `mix(accent, black, 0.22)` in light.
4. **accentFill** = `base`, deepened until white on it reads at 6.27 in dark, 5.37 in light. Those are the contrasts of macOS's own selection.
   **accentFillHover** = `mix(accentFill, white, 0.07)`, **accentFillPress** = `mix(accentFill, black, 0.11)`.
5. **controlOn** = `base`, deepened until white on it reads at 3.0, in dark (at least 3.5 against `window`: a desktop's colour that is darker gets white first, in the steps of 1). In light it is `accentFill`: the brighter one would
   be 2.5 against `window`, and a control has to be seen there too.
6. **selection** = `mix(pane, accent, 0.30)` in dark, `mix(pane, accent, 0.18)` in light; in dark then deepened until `text` on it reads at 7.0.
7. **accentOn** = `#ffffff`.

**The eight, by this rule.** "Lowest" is the lowest contrast of `accent` as text on every ground it may stand on, then that of white on a primary button
in any state. A test in `crates/core/src/accent.rs` keeps the tables true.

**Dark**

| Name | Base | `accent` | `accentHover` | `accentFill` | `controlOn` | `selection` | Lowest |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **Blue** (default) | `#0091ff` | `#47b0ff` | `#75c4ff` | `#0161ae` | `#0091ff` | `#2a4a62` | 4.5, 5.5 |
| Purple | `#db34f2` | `#e981f7` | `#eea0f9` | `#a600ba` | `#db34f2` | `#5b3c5f` | 4.6, 5.8 |
| Pink | `#ff375f` | `#ff839c` | `#ffa2b5` | `#c1013d` | `#ff375f` | `#623c44` | 4.6, 5.9 |
| Red | `#ff4245` | `#ff8486` | `#ffa3a4` | `#c3021e` | `#ff4245` | `#623d3d` | 4.5, 5.9 |
| Orange | `#ff9230` | `#ff9230` | `#ffad64` | `#934d02` | `#e17906` | `#614022` | 4.8, 5.5 |
| Yellow | `#ffd600` | `#ffd600` | `#ffe040` | `#715e01` | `#af9308` | `#534703` | 7.6, 5.4 |
| Green | `#30d158` | `#30d158` | `#64dc82` | `#016f26` | `#04ac3f` | `#1f512c` | 5.3, 5.5 |
| Graphite | `#8e8e93` | `#a9a9ad` | `#bebec2` | `#5f5f64` | `#8e8e93` | `#474748` | 4.6, 5.4 |

**Light**

| Name | Base | `accent` | `accentHover` | `accentFill` | `controlOn` | `selection` | Lowest |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **Blue** (default) | `#0088ff` | `#0062b8` | `#004c90` | `#036ac9` | `#036ac9` | `#d1e3f2` | 4.6, 4.8 |
| Purple | `#cb30e0` | `#a226b3` | `#7e1e8c` | `#b605cb` | `#b605cb` | `#eed8f1` | 4.6, 5.1 |
| Pink | `#ff2d55` | `#bd213f` | `#931a31` | `#d4023e` | `#d4023e` | `#f3d7dc` | 4.6, 5.1 |
| Red | `#ff383c` | `#ba292c` | `#912022` | `#d60520` | `#d60520` | `#f3d8d9` | 4.6, 5.1 |
| Orange | `#ff8d28` | `#915017` | `#713e12` | `#a45504` | `#a45504` | `#ebe0d5` | 4.7, 4.7 |
| Yellow | `#ffcc00` | `#755e00` | `#5b4900` | `#836703` | `#836703` | `#e6e2d1` | 4.7, 4.6 |
| Green | `#34c759` | `#1d6f32` | `#175727` | `#027b2d` | `#027b2d` | `#d6e5da` | 4.7, 4.8 |
| Graphite | `#8e8e93` | `#626265` | `#4c4c4f` | `#6a6a6f` | `#6a6a6f` | `#e3e3e3` | 4.6, 4.6 |

**Accents of before.** Ubuntu's ten were offered until 2026-12-23. Orange, Blue, Purple, Red and Yellow keep their names and take the new colours; whoever
had one that is gone gets the nearest: Magenta → Purple, Olive → Green, Prussian Green → Green, Sage → Graphite, Warty Brown → Orange. Nothing is asked or
announced; Settings → Appearance shows the new one as chosen. **System** takes whatever colour the desktop gives, through the same rule.

`selectionInactive`, `avatar` and every other neutral are fixed per theme and do not follow the accent.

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
| `keyGroups` | 17 / 26 | 400 | the groups of a key, in the `mono` family |

Unread is shown by **weight** (600) as well as by the dot. Weight is a cue that does not rely on
colour.

### 2.5 Spacing

A 2 px base. The tokens are named by their size (`space2` … `space48`) so they never need a lookup.

| Token | px | Typical use |
| --- | --- | --- |
| `space2` | 2 | gap between icon buttons (a row's text lines are 1 px apart: `rowLineGap`, §2.7) |
| `space4` | 4 | sidebar bottom bar gap, chip close inset |
| `space6` | 6 | chip gap, row horizontal inset (`margin 0 6`) |
| `space8` | 8 | header gap and left padding, sidebar side padding, button groups |
| `space10` | 10 | **gutter**: folder row padding, row avatar gap, chip padding (my-kde `space.gutter`), header right padding |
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
| `radiusCard` | 8 | the window, cards (next meeting, invitation, consent message) |
| `radiusFloating` | 10 | menus, popups, toasts, the palette (my-kde's popup) |
| `radiusLarge` | 12 | sign-in cards, dialogs |
| `radiusPill` | 13 | chips and recipient chips (both `controlSm`, 26 tall: half the height) |
| `radiusBadge` | 8 | conversation count badge (as drawn) |
| `radiusRemove` | 8 | the circle round a chip's × (`controlXs` / 2) |
| `radiusProgress` | 2 | upload and download progress bars (3 px tall, as drawn) |
| `radiusTile` | 14 | the 56 px app mark (25 % of its size) |
| round | 50 % | avatars, the unread dot, the status dot, switches (a property of the shape, not a token) |

The rule behind `radiusPill`, `radiusRemove` and the switch is "half the height". A control with a
new pill height gets its own token here, rather than computing it in QML.

### 2.7 Sizes

| Token | px | |
| --- | --- | --- |
| `controlXs` | 16 | the circle (`titleButton`) round the × of a recipient, category or search chip; its pointer target is 24 |
| `controlSm` | 26 | chips, recipient chips, "Show quoted text" |
| `controlMd` | 30 | search field, folder rows (comfortable) |
| `control` | 32 | buttons, icon buttons, toolbar buttons, Mail/Calendar |
| `controlLg` | 36 | "New mail", Send, sign-in buttons and fields |
| `controlXl` | 44 | first-start primary button |
| `headerHeight` | 44 | window header (48 on Windows, §3.45); writing window field rows and formatting bar |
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
| `dialogMarginNarrow` | 12 | the same in a window below 740 (§3.44), a toast's too |
| `dialogHeaderHeight` | 52 | dialog header |
| `settingsNavWidth` | 200 | Settings navigation |
| `menuWidth` | 230 | menus (the account menu as drawn; longer labels may widen a menu, never narrow it) |
| `menuPadding` / `menuRowHeight` / `menuSeparatorMargin` | 6 / 32 / 4 | menus |
| `unreadDot` / `statusDot` | 7 / 6 | |
| `rowLineGap` | 1 | between the text lines of a message row (comfortable) |
| `focusRingWidth` | 2 | drawn 1 px outside the control (inside for list rows; on a selected one 2 px in from its edge, or white would run into the white pane) |

**Panes and windows**

| Token | px | |
| --- | --- | --- |
| `folderPaneWidth` / `folderPaneMin` / `folderPaneMax` | 240 / 200 / 360 | folder pane |
| `listPaneWidth` / `listPaneMin` / `listPaneMax` | 384 / 320 / 560 | message list |
| `readingPaneMin` | 420 | the reading pane takes the rest |
| `folderPaneAutoHide` | 1044 | below this window width (`folderPaneWidth` + `listPaneWidth` + `readingPaneMin`) the folder pane hides itself |
| `windowWidth` / `windowHeight` | 1280 / 800 | main window at first start; as every window, no larger than the screen has room for beside the taskbar, even where that is less than its smallest size (a small screen, a high scaling) |
| `windowMinWidth` / `windowMinHeight` | 500 / 560 | the smallest main window; below 740 there is one pane at a time (§3.44) |
| `composeWidth` / `composeHeight` | 1000 / 760 | writing window, when opened |
| `composeMinWidth` / `composeMinHeight` | 640 / 480 | |
| `splitterLine` | 1 | visible splitter (a `border` line) |
| `splitterZone` | 6 | invisible drag zone, centred on the line |
| `splitterStep` | 10 | one press of an arrow key on a focused splitter |
| `scrollBarWidth` / `scrollBarHandle` / `scrollBarMinHandle` | 10 / 6 / 32 | the scroll bar's strip, its handle's thickness, and the handle's least length |
| `folderIndent` / `folderChevronIndent` / `folderIndentStep` | 32 / 16 / 12 | where a folder's name starts; where its chevron starts when it has subfolders; one level further in |
| `accountGap` | 8 | above each account in the folder pane |
| `placeholderRowHeight` | 67 | a row of the first load (comfortable; compact uses `messageRowHeight`) |
| `placeholderBar` / `placeholderBarSmall` / `placeholderBarBody` | 10 / 9 / 12 | the bars where a name, a line of a row and a line of a body will be |
| `emptyStateLift` | 60 | how much of the list's foot is left out when an empty state is centred |
| `bodyNoticeWidth` | 480 | the longest line of a message in place of a body (M3) |
| `detailsLabelWidth` | 44 | "From", "To", "Cc", "Date" in the sender's details (M3) |
| `resizeBand` | 6 | window resize band inside the frame (§3.1) |
| `resizeCorner` | 16 | diagonal resize zone, along each edge from a corner |

Pane widths are remembered. Below `folderPaneAutoHide` (740 while the reading pane is hidden, §3.1) the folder toggle shows the folder pane over
the list, and it closes after a choice or `Esc`. Below 740 there is one pane at a time (§3.44).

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
to what had it, never through the window or what is behind an open dialog (`PopupFocus.leave()`: the focus first, then the closing). Our windows are plain `Window`s for the same reason: Qt's
`ApplicationWindow` hands the keyboard to its content when a popup ended by a press outside is gone.

Nothing loops. Sync is shown as a status dot and text, never a spinner. The only spinner is in the card that adds an
account, while the browser, a search for servers or a check is waited for (16 px ring, 1 s per turn, linear; §3.3, §3.32–3.34), and beside
the words of a short wait that somebody asked for (`WaitingLine`, 2026-12-26). It never stands alone: the words name the thing and are
announced once, "Unlocking…", "Saving your choice…", "Reading the contact…", "Reading the file…".
**Reduced motion** (the app's own setting, which defaults to the portal's `reduced-motion`
preference where the portal offers it): every movement and size change becomes instant, fades stay
at `durationFast`, and the spinner goes, whatever shows it: the "…" of its words is what is left. Moving pictures in a message (GIF) stand still at
their first frame (2026-12-23); styles in a message never move, the sanitiser takes animations out. Lists follow the
keyboard at once, with or without it.

### 2.9 Elevation

Surfaces in the window are told apart by tone (from dark to light `pane`, `window`, `raised` in dark; `window`, `raised`,
`pane` in light) and by 1 px borders. They have no shadows. Only things that float above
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
- **Accent:** System or one of the eight (§2.3). With System, the portal's `accent-color` goes through
  the same rule.
- **Higher contrast:** when the portal's `contrast` preference asks for it, `border` uses
  `borderStrong` and `muted` uses `textSoft`.
- **A contrast theme of Windows** takes the place of all our colours (§3.45).
- **Text size:** 90 % to 150 %, default 100 % (`textScale`, §2.7). It scales the type tokens and
  row and control heights together. The desktop's own display scaling applies on top, as usual.
- All of these change live, with no restart.

### 2.11 Icons

Our own SVG set in `app/resources/icons`, tinted from `Theme` (never multi-colour, except the
text-colour swatch). Drawn on a **16 px grid**, **1.4 px stroke**, **round caps and round joins**, no
fills except small dots. 12 px glyphs (window buttons, chevrons) use the same stroke at their size.
File icons are 18 px with a 1.3 px stroke. Idle icons are `muted`. Under the pointer they turn
`text`. On `accentFill` they are `accentOn`. The flag is `warning`, high importance is `negative`.

**The app icon** (chosen by the owner, 2026-12-23) is a letter coming out of its envelope, flat, on a tile with a radius
of 25 %. `packaging/flatpak/io.github.dogusp.my-mail.svg` is the one file with colours in it: the blue `#005db9` it was chosen with, which stayed when the accents changed.
Desktops find it by the application id; the running windows carry the same file as well, for a desktop that asks the
window (X11) or where my-mail is not installed. Windows needs it in 16, 24, 32, 48 and 256 px at least; macOS gets the same drawing as square
layers and cuts the corners itself, with a dark variant on `#12304f` (§3.46). Inside the app the same drawing is the **app mark** (`AppMark`), coloured
by the theme: the tile and the letter's lines `accentFill`, the letter `accentOn`, the envelope `appMarkEnvelope`, halfway
between the two in sRGB. That keeps it apart from both with every accent (lowest contrast 2.3 and 2.2 in dark, 2.1 and 2.1
in light); it is a decoration, always beside the product's name, and screen readers pass over it.

The three pictures of the empty states (`empty-inbox`, `empty-folder`, `empty-filter`) are 16 px
drawings shown at 32 px with a 0.9 px stroke, so their lines are 1.8 px there.

Set (from the drawings and the planned additions): pencil (new mail), sidebar, search, minimise,
maximise, restore, close, chevron down/right, mail, calendar, settings, select, sort, reply, reply
all, forward, archive, delete, move, flag, mark unread, mark read, more, invitation, attachment,
file, archive file, save, pictures blocked, check, warning, lock, send, bold, italic, underline,
bulleted list, numbered list, quote, link, text colour, clear formatting, remove, snooze (clock),
undo, error, offline, high importance, conversation, picture, open in a window, people, person, place, video,
category (tag), folder, cloud, away, block. New with the screens of 2026-12-23, on the same grid and stroke: `reminder` (a bell), `star`
(outlined; filled in `warning` when on), `phone`, `key`, `eye` ("Show the password").

New with the header (board Header1Buttons), each on the 16 px grid with the 1.4 stroke, given as it is drawn:

| Icon | For | Drawing |
| --- | --- | --- |
| `panes` | the reading pane's button | a rectangle 12 × 10 at 2, 3 with corners of 1.5, and a line down its middle: `M8 3v10` |
| `lines` | the main menu | three lines, 11 wide: `M2.5 4.5h11 M2.5 8h11 M2.5 11.5h11` |
| `command` | Command palette… | a rectangle 13 × 10 at 1.5, 3 with corners of 1.5, and in it a prompt: `M4.5 6.2L6.5 8l-2 1.8 M8.5 10h3` |
| `keyboard` | Keyboard shortcuts | a rectangle 13 × 8.5 at 1.5, 4 with corners of 1.5; four dots at height 6.8 (4, 6.7, 9.3, 12) and the long key `M5 9.8h6` |
| `new-version` | Check for a new version… | a circle of radius 5.8 round 8, 8, and an arrow up: `M8 11V5.5 M5.7 7.6L8 5.3l2.3 2.3` |

### 2.12 Other fixed values

These values appear in §3 but belong in `Theme` too, so the 1:1 test covers them.

| Token | Value | |
| --- | --- | --- |
| `hoverOpacity` | 0.07 dark / 0.06 light | the `hover` overlay's alpha (of `text`). Primary buttons have fills of their own instead (§2.1) |
| `pressOpacity` | 0.11 dark / 0.10 light | the `press` overlay's alpha (of `text`) |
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
| `appMarkSize` | 56 | the app mark: first start, Settings → About |
| `bodyMaxWidth` | 600 | plain-text body line length |
| `toolbarLabelsMinWidth` | 560 | below this reading pane width, Reply/Reply all/Forward lose their labels |
| `quoteBarWidth` | 2 | quoted-text bar in plain-text bodies |
| `progressHeight` | 3 | progress bars |
| `tooltipDelay` | 600 ms | |
| `toastDuration` / `toastInfoDuration` | 10000 ms / 4000 ms | with an action / without one; both × `textScale` when it is above 1; paused while hovered, focused or the window is inactive; errors stay until dismissed (§3.8) |
| `questionRest` | 300 ms | a question of the calendar that has just appeared takes no answer but the way back (§3.29), so that a double click on one question can't answer the next |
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
| `signatureEditorLeast` | 240 | with less room beside the list, the editor is below it, and the choices of an account are below its name (2026-12-23) |
| `signatureListWidth` / `signatureBoxHeight` / `signatureChoiceWidth` / `signatureChoiceHeight` | 176 / 178 / 176 / 42 | Settings → Writing (M5) |
| `inkBrown` / `inkGrey` / `inkRed` / `inkOrange` / `inkYellow` / `inkGreen` / `inkTeal` / `inkBlue` / `inkPurple` / `inkMagenta` | `#96632f` / `#7d8592` / `#c7162b` / `#c4441a` / `#a87400` / `#2c7a3f` / `#308280` / `#1d6fd0` / `#7764d8` / `#b34cb3` | the ten colours of text in a mail as they are sent; the same in both themes, because they are part of the message (M5). While writing they are shown as in the next table |
| `bodyZoomMin` / `bodyZoomMax` | 0.5 / 2.0 | `Ctrl` `+`/`−` |

**The ten colours of text while writing.** On the greys of 2026-12-23 some were hard to read (red 2.2:1 in dark), so the editor shows each in a shade that
reads: `mix(colour, white, t)` in dark, `mix(colour, black, t)` in light, with the smallest `t` in 0.00, 0.01 … that gives 4.5:1 on `window`. What is
saved, copied and sent is always the colour of the table above; each shown colour stands for exactly one of them. The menu's circles have the shown
shade. *Not drawn.*

| Token | Dark | Light |
| --- | --- | --- |
| `inkBrownShown` | `#b7936f` | `#92602e` |
| `inkGreyShown` | `#939aa5` | `#646a75` |
| `inkRedShown` | `#e07d88` | `#c7162b` |
| `inkOrangeShown` | `#d88468` | `#bc4119` |
| `inkYellowShown` | `#bc943b` | `#8d6100` |
| `inkGreenShown` | `#72a67e` | `#2c793e` |
| `inkTealShown` | `#68a4a2` | `#2b7573` |
| `inkBlueShown` | `#659ddf` | `#1c69c6` |
| `inkPurpleShown` | `#9c8ee3` | `#6c5bc5` |
| `inkMagentaShown` | `#c980c9` | `#a345a3` |

### 2.13 Actions, pickers and the palette (M4)

The 25 colours of Outlook's categories, in a shade for each theme. For a category or a label they are only ever a dot beside its
name, never text and never the only sign. They are the calendars' colours too, with a shape beside them (§2.16, §3.27). The ratios are the lowest against `window`, `pane` and
`raised`, dark / light: every dot has at least 3:1 there (WCAG 1.4.11). For the greys of 2026-12-23 thirteen dark ones went lighter:
`mix(colour, white, t)` with the smallest `t` in 0.00, 0.01 … that gives 3:1 on all three. On `selection` and under the pointer
some have less (down to 2.4:1); the name beside the dot says the same. On `accentFill` a dot has a 1 px ring in `accentOn`.

| Token | Dark | Light | Used for |
| --- | --- | --- | --- |
| `categoryRed` | `#e97276` | `#e0393e` | Red: 4.0:1 / 3.7:1 |
| `categoryOrange` | `#ef7b1c` | `#c66617` | Orange: 4.2:1 / 3.3:1 |
| `categoryBrown` | `#be8c5c` | `#a67648` | Brown: 4.0:1 / 3.3:1 |
| `categoryYellow` | `#e8c400` | `#947d00` | Yellow: 6.9:1 / 3.4:1 |
| `categoryGreen` | `#45ab4b` | `#36903b` | Green: 4.0:1 / 3.4:1 |
| `categoryTeal` | `#1ca89d` | `#168e85` | Teal: 4.0:1 / 3.4:1 |
| `categoryOlive` | `#909e37` | `#798629` | Olive: 4.0:1 / 3.4:1 |
| `categoryBlue` | `#5999e6` | `#2f7fe0` | Blue: 4.0:1 / 3.4:1 |
| `categoryPurple` | `#a886e1` | `#8a5bd6` | Purple: 4.0:1 / 3.9:1 |
| `categoryCranberry` | `#df74a6` | `#d23b82` | Cranberry: 4.0:1 / 3.8:1 |
| `categorySteel` | `#8598b1` | `#708198` | Steel: 4.0:1 / 3.4:1 |
| `categoryGrey` | `#969696` | `#808080` | Grey: 4.0:1 / 3.3:1 |
| `categoryBlack` | `#828282` | `#4e4e4e` | Black: 3.1:1 / 7.0:1 |
| `categoryDarkRed` | `#da5458` | `#922528` | Dark red: 3.0:1 / 7.1:1 |
| `categoryDarkOrange` | `#ba6f31` | `#773d0e` | Dark orange: 3.0:1 / 7.2:1 |
| `categoryDarkBrown` | `#a07a55` | `#66482c` | Dark brown: 3.0:1 / 7.0:1 |
| `categoryDarkYellow` | `#94821c` | `#5a4c00` | Dark yellow: 3.1:1 / 7.2:1 |
| `categoryDarkGreen` | `#48914c` | `#215925` | Dark green: 3.0:1 / 7.1:1 |
| `categoryDarkTeal` | `#339089` | `#0e5751` | Dark teal: 3.1:1 / 7.1:1 |
| `categoryDarkOlive` | `#7c873d` | `#4a5219` | Dark olive: 3.0:1 / 7.1:1 |
| `categoryDarkBlue` | `#4483d0` | `#1d4d89` | Dark blue: 3.0:1 / 7.2:1 |
| `categoryDarkPurple` | `#956dd7` | `#5c3d8f` | Dark purple: 3.0:1 / 7.1:1 |
| `categoryDarkCranberry` | `#d1558f` | `#8b2756` | Dark cranberry: 3.0:1 / 7.0:1 |
| `categoryDarkSteel` | `#768495` | `#454f5d` | Dark steel: 3.1:1 / 7.0:1 |
| `categoryDarkGrey` | `#828282` | `#4d4d4d` | Dark grey: 3.1:1 / 7.2:1 |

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
| `iconRemove` | 8 | the × of a chip |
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
| `previewDarkWindow` / `previewDarkAccent` / `previewDarkText` / `previewDarkLine` | `#323232` / `#47b0ff` / `#b4b4b4` / `#656565` | the dark theme in its picture, whichever theme is on |
| `previewLightWindow` / `previewLightAccent` / `previewLightText` / `previewLightLine` | `#ececec` / `#0062b8` / `#636363` / `#b2b2b2` | the light theme in its picture |
| `wheelFirst` / `wheelSecond` / `wheelThird` / `wheelFourth` | `#ff9230` / `#0091ff` / `#30d158` / `#db34f2` | the desktop's accent, as a wheel of four |
| `menuRowTall` | 44 | a choice with a line of explanation |
| `replyLabelWidth` / `replyDateWidth` / `replyTimeWidth` | 40 / 190 / 76 | "From" and "Until", a date, a time |
| `replyTimesWidth` / `replyTimesRows` | 130 / 7 | the list of times: its width, and the rows it shows |
| `zonePickerWidth` | 340 | the time zones |
| `replyEditorHeight` / `replyEditorTall` | 188 / 200 | the text; the second without tabs over it |
| `replyAudienceWidth` / `audienceMenuWidth` | 176 / 300 | "Who gets it" and its menu |
| `encryptMenuWidth` | 300 | the menu of Encrypt |
| `typingRest` | 400 | ms: how long typing or resizing rests before the core hears of it |
| `licenceListWidth` | 250 | the list beside a licence |
| `mailLinkWidth` / `stepNumber` | 520 / 20 | "Show me how", and the circle of a step |
| `keychainWidth` | 364 | the card before macOS asks for the password (§3.46) |
| `noticeWordsLeast` | 120 | narrower than this beside its buttons, a bar has them below |
| `conversationMoreHeight` / `foldedRowDash` | 36 / 4 | the folded messages of a long conversation, and the dashes around them |
| `messageWindowWidth` / `messageWindowHeight` | 900 / 680 | a message's own window, the first time |
| `messageWindowMinWidth` / `messageWindowMinHeight` | 480 / 360 | and the smallest |
| `firstDaysWidth` | 360 | the keys of the first days |

### 2.15a Rules (§3.42)

| Token | Value | |
| --- | --- | --- |
| `ruleRow` / `ruleDialogWidth` | 60 / 580 | a rule in the list; the editor |
| `ruleLikeWidth` / `rulesWhereWidth` / `rulesWarningWidth` | 404 / 368 / 480 | "Mail like this one"; "Where do rules run?"; the question before the first change at Microsoft |
| `ruleWhatWidth` / `ruleHowWidth` | 150 / 96 | in a line of the editor: what is looked at or done, and how |
| `ruleFieldLeast` | 180 | narrower than this, its field goes under them |

### 2.16 The whole product (approved on 2026-12-23, not all in `Theme` yet)

These tables say **New token**: the test that compares this file with `Theme` reads only tables whose first column is called "Token". Whoever builds a part adds
its tokens to `Theme` and moves their rows into a table of that kind, in the same change.

**The calendar** (§3.27–3.31)

| Token | Value | |
| --- | --- | --- |
| `eventTint` | 0.24 dark / 0.22 light | the fill of an event: `mix(pane, colour, eventTint)`, the colour being its calendar's (§2.13) |
| `eventTintOver` / `eventTintStripe` | 0.45 / 0.35 | as a part of `eventTint`: an event that is over; the second stripe of "maybe" |
| `eventStripe` / `eventDash` | 5 / 3 | the width of a stripe, at 135°; the dashes of an event without an answer |
| `eventMarkMix` | 0.30 | the shape before a title: `mix(colour, text, eventMarkMix)` |
| `eventMark` / `eventMarkGap` | 9 / 5 | the shape; from it to the title, and from mark to mark in a narrow month |
| `eventRadius` / `eventGap` | 4 / 8 | the corners; the room that stays free at the right of each day |
| `eventBar` | 3 | the bar of the calendar's own colour at the left of an event |
| `eventMinWidth` / `eventTall` | 60 / 40 | the least width side by side; from this height on the time has a line of its own |
| `hoursWidth` / `dayMinWidth` | 52 / 100 | the column of hours (each of the two); the least width of a day; both grow with the text |
| `dayHeaderHeight` / `allDayRow` | 44 / 24 | |
| `monthRow` / `monthWeekWidth` / `monthMarkLine` | 20 / 32 / 4 | a line in the month; the column of week numbers; an all-day event in a narrow month |
| `viewBarHeight` / `viewMenuWidth` | 48 / 264 | the view bar; its menus, a day's list, a calendar's menu and "Go to a date" |
| `eventEdge` / `eventTitleWidth` / `dragScroll` | 6 / 180 / 600 | the edge of an event that takes its end; the least width of a title typed in place; how fast the hours go on under a drag, px a second |
| `smallMonthRow` / `smallMonthColumn` / `calendarRow` | 26 / 28 / 28 | the left pane's month; a calendar in the list |
| `quickLookWidth` / `quickEventWidth` | 360 / 340 | the panels beside an event and a new one |
| `eventAsideWidth` | 320 | the people beside an event in its own window |
| `eventFormWidth` / `eventFormHeight` | 1040 / 760 | the form for an event; an event's own window is `messageWindowWidth` × `messageWindowHeight` |
| `eventFormMinWidth` / `eventFormMinHeight` | 500 / 480 | and the smallest |
| `seriesMenuWidth` / `seriesMenuDragWidth` | 320 / 340 | "Which ones do you want to change?"; after a drag |
| `questionSmall` / `questionLarge` / `questionDayWidth` | 378 / 480 / 122 | the calendar's questions; a day in the lines of what is lost |
| `avatarQuestion` / `messageFieldHeight` / `quickTitleHeight` | 24 / 64 / 40 | in the calendar's questions; the title of a quick event |
| `eventDateWidth` / `eventTimeWidth` / `eventMenuRows` | 176 / 76 / 9 | the form's day and times; so many half hours show in their menus |
| `repeatMenuWidth` / `repeatPanelWidth` | 300 / 364 | the choices under Repeat; "Something else…" |
| `freeTimesWidth` / `freeTimesHour` | 340 / 40 | the panel "When everybody can" |
| `freeBusyMix` / `freeSecondMix` | 0.45 / 0.12 | `muted` over `pane` there: busy; the second stripe of "maybe" and the ground of "away" |
| `remindersWidth` / `snoozeReminderWidth` | 372 / 208 | the list after a start; the menu under Snooze |
| `eventTextLeast` | 180 | the least height of the form's text; below it the form scrolls as a whole |

An hour is 48, 72 or 96 high, times `textScale` (`Ctrl` `+` and `Ctrl` `-`); which one is the core's.

**Contrast in the calendar**, measured again on 2026-12-24 over all 25 colours, dark / light. The mixes above stay: with the thirteen lighter colours of
§2.13 nothing falls short.

| | On | Lowest | Needs |
| --- | --- | --- | --- |
| `text` | the fill of an event · the same under the pointer | 7.2 / 10.5 · 6.1 / 9.5 | 4.5 |
| `textSoft` | the same two | 6.1 / 7.6 · 5.2 / 6.8 | 4.5 |
| `muted` | an event that is over | 6.4 / 5.1 | 4.5 |
| `muted` signs, the `negative` sign | the fill | 4.6 / 4.1, 3.6 / 7.0 | 3 |
| the shape | the fill · an event that is over | 4.4 / 4.6 · 5.2 / 5.3 | 3 |
| the bar at the left | the fill (under the pointer 2.6 / 2.7, where the shape says the same) | 3.1 / 3.0 | 3 |
| the outline of a free or unanswered event | `pane` · `window` | 4.3 / 4.0 · 3.3 / 3.3 | 3 |
| the `accent` ring of the chosen event | `pane` · the fill | 7.1 / 6.1 · 4.0 / 4.1 | 3 |

The ghost of a dragged event is exempt. `tst_Calendar.qml` measures all of these, over every colour.

**Accounts, contacts, encryption, rules** (§3.32–3.43)

| Token | Value | |
| --- | --- | --- |
| `kindHeight` | 48 | a kind of account on the first card |
| `stepMark` | 22 | the circle of a numbered step: 1 px `borderStrong`, number 12/600 |
| `whyWidth` | 326 | "Why isn't it one click?" |
| `keyDialogWidth` | 404 | the steps for a key, and those of import and export |
| `importDialogHeight` / `importDialogMost` | 500 / 570 | the steps of import and export; the most, where a step needs more room |
| `labelBesideLeast` | 280 | from this width on, times the text size, the meaning of a label stands beside it |
| `typeAheadRest` | 1 s | letters typed in the list of folders within this time belong together |
| `contactAvatar` / `contactInitials` | 72 / 27 | the picture on a person's page, and its initials (600) |
| `personCardAvatar` / `personCardWidth` | 44 / 340 | the small card |
| `contactRow` | 52 | a contact in the list |
| `fieldLabelWidth` / `fieldLabelNarrow` | 92 / 76 | "Email", "Phone" on the person; one pane at a time (§3.44) |
| `contactFormWidth` / `contactKindWidth` | 560 / 110 | New and Edit, and "Are these the same person?"; "Work", "Mobile" behind an address or a number |

| New token | Value | |
| --- | --- | --- |
| `protectionMark` | 28 | "Encrypted", "Signed by …" under the sender |

**Keys** (§3.40, §3.41)

| Token | Value | |
| --- | --- | --- |
| `keyDialogHeight` | 440 | the steps for a key, `keyDialogWidth` wide |
| `findKeyWidth` | 540 | "Find a key for…" |
| `personAvatar` | 44 | the picture over one person's keys |
| `personBeside` | 520 | below this width what is known of a key stands under the address, not at the right |

**Signed and encrypted mail** (§3.39)

| Token | Value | |
| --- | --- | --- |
| `protectionMark` / `protectionPanel` | 28 / 380 | "Encrypted", "Signed by …" under the sender; the panel that says what it means |

**The header** (§3.1)

| Token | Value | |
| --- | --- | --- |
| `titleCircle` / `titleCircleGap` / `titleCircleInset` | 24 / 3 / 10 | a round window button; between two; from the last to the window's right edge |
| `headerButtonsGap` | 10 | from the main menu's button to the first circle |
| `mainMenuWidth` | 276 | the main menu |

**Systems and windows** (§3.44–3.46)

| Token | Value | |
| --- | --- | --- |
| `onePaneBelow` | 740 | the width under which there is one pane at a time: `listPaneMin` + `readingPaneMin` |
| `searchWidthNarrow` | 300 | the search field then |
| `headerHeightWindows` | 48 | the title area on Windows |
| `captionButtonWidth` / `captionButtonHeight` | 46 / 47 | its three buttons, to the corner |
| `captionClose` / `captionCloseOn` | `#c42b1c` / `#ffffff` | Close under the pointer on Windows, in both themes |
| `macButtonsInset` | 16 | from the window's left edge to the Mac's own buttons |
| `contrastFrame` / `contrastFocusGap` | 2 / 2 | frames and the focus in a contrast theme |

**Controls that are new**, all of approved parts and colours:
- **A numbered step**: `stepMark`, 10 px, then what to do (14 `text`; what has to be typed or pressed there in 600), under it a line 12 `muted`, and at the right **Open**
  (`buttonCompact` with the sign of a new window). A screen reader hears the step with its number, and the button with its step ("Open Google's app password page").
- **A choice card** (radius 8, 1 px `border`, padding 12 14, 12 px apart): a round choice (`radioSize`) or an icon, the name 14/500, a line 12 `muted`. Chosen: `selection` fill, 1 px
  `accent`, the line in `textSoft`. The group is one `Tab` stop, the arrows choose.
- **A drop field**: 1 px dashed `borderStrong`, radius 8, padding 14: "Drop the file here" and a button that does the same ("Choose the file…").
- **A password field**: dots, and the eye at its end, a toggle called "Show the password". It is off again when the window loses the focus, and the field is announced as protected.
- **A notice** (`window` fill on `pane`, `pane` on `window`; 1 px `border`, radius 8, padding 12 14, gap 12): icon 16, words 14/21 `textSoft` with a title 15/600 where there is one, buttons
  32 high below the words.

---

## 3. Screens

**Disabled controls on these screens** look as in §2.1 ("Disabled controls"). They are disabled only
where pressing them could not possibly work:
- reading-toolbar actions (Reply, Archive…) while no message is selected;
- menu items that don't apply to the selection.

Mail, Calendar and Contacts are never disabled: each has pages of its own for the first load and for having none (§3.30, §3.37).
Send, Sign in with these, Try again and Copy message are never disabled either. They explain the problem
when pressed. State toggles are never disabled either: Mark as read on a read message becomes Mark
as unread (§3.1).

### 3.1 The main window

```
┌ header 44 ───────────────────────────────────────────────────────────────────────┐
│ [◧] my-mail          [ 🔍 Search mail and people       Ctrl E ]  [◫][≡] (–)(□)(×) │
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
│ [✉ Mail] ▦ ☺     │                           │                                      │
├ status bar 28 ───┴───────────────────────────┴──────────────────────────────────────┤
│ ● Synced just now   Inbox · 214 messages, 7 unread                                │
└───────────────────────────────────────────────────────────────────────────────────┘
```

Surfaces: header, folder pane and status bar are `window`. The message list and the reading pane are
`pane` (since 2026-12-23), with a 1 px `border` before each. 1 px `border` lines sit under the header, above the status
bar and under the reading toolbar.

**Changes to the first drawing.** Drawn and approved by the owner on 2026-12-15, so they are built
with this screen: the selection cue (a 1 px accent outline on the selected chip and switch segment, §2.2; the strip on
selected rows and folders was taken away again on 2026-12-26) and the sender's address next to the name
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

#### Header (44, padding 0 10 0 8)

The round window buttons, the reading pane's button and the main menu: drawn and approved on 2026-12-23, board Header1Buttons.

| Part | Behaviour |
| --- | --- |
| Folder toggle (32 icon button `sidebar`, left) | Hides or shows the folder pane (`Ctrl+B`). Its name follows its state: "Hide the folder list" / "Show the folder list". |
| "my-mail" (13 `muted`; with the folder toggle a zone of 236) | App name. The area is also a drag handle. |
| Search field (460 × 30, centred, `pane` fill, `border`, radius 6) | Search icon, placeholder "Search mail and people" (`muted`; "Search the calendar" and "Search contacts" there), and a `kbd` hint "Ctrl E" that hides once there is text. It shrinks down to 240 px. `Ctrl+E` or `F3` focuses it. Results update as you type (150 ms after the last key) and replace the list (§3.1 List, "Search"). `Esc` clears it and returns to the folder and the message that was open. All of it is in §3.16. |
| Reading pane (32 icon button `panes`) | Hides or shows the reading pane (`Ctrl+Shift+B`). "Hide the reading pane" / "Show the reading pane". Below. |
| Main menu (32 icon button `lines`, 2 px further) | "Main menu", `F10`. While its menu is open the button has the `press` overlay. Below. |
| Window buttons (10 px further: three circles of 24, 3 apart, the last 10 from the right edge; with the two buttons before them a zone of 236, which keeps the search centred) | Minimise, Maximise or Restore, Close. Below. |

**The window buttons on Linux** (Windows: §3.45, macOS: §3.46). A round 24 px button with its sign (12 px, `window-minimize`, `window-maximize` or
`window-restore`, `window-close`) in the middle, 10 px from the top of the 44:

| State | Circle | Sign |
| --- | --- | --- |
| At rest | `titleButton` | `text` |
| Under the pointer | `titleButtonHover`; Close too, no red | `text` |
| Pressed | `titleButtonPress` | `text` |
| Focus from the keyboard | as at rest, with a 2 px `focusRing` inside its edge | `text` |
| Another window in front | `titleButton` | `muted` |
| Higher contrast (§2.10) | also a 1 px line in `borderStrong` round it | `text` |

- **What can be pressed is more than the circle**: the whole height of the header, half of the gap to the neighbour on each side, and for Close
  everything as far as the window's corner. The resize band (6 px, below) goes first, except where the window is maximised: there the corner itself
  closes.
- Each has a tooltip with its name and says it to a screen reader. A click leaves the keyboard focus where it was (§4.3).
- When the window is maximised the second is "Restore" with its own sign, and the window has square corners.

**The reading pane's button.** It is there in Mail only: the calendar and the contacts have no pane to hide. Below 740 it goes, as there is one pane
anyway (§3.44).
- **Hidden**, the list takes the pane's room, with the same rows, and the splitter between them goes. The folder pane stays as it was, and doesn't
  hide by itself down to 740.
- **The arrows and a click with `Ctrl` or `Shift` only choose.** Nothing is opened and nothing counts as read. With several chosen the bar over the
  list is there as always; what can be done with them is in the menu of the row, on the keys and in the palette.
- **A click or `Enter` opens the message** in the list's place, beside the folder pane, as in a narrow window: its toolbar begins with the arrow "Back
  to Inbox" and the folder's name, a separator, and then the buttons as always. A double click opens it in its own window and the list stays: the
  second press counts for the row, though the first has already opened the message. A notification, a link from the agenda and a result of the search
  open it in the same place; from a result the arrow says "Back to the results".
- **The arrow, `Esc` and `Alt+Left`** go back to the list, which is where it was, with the focus on the row of the message shown last. `Esc` first
  closes what is open over it, a menu for example.
- **Next and previous message** (`Ctrl+.`, `Ctrl+Shift+.`) go on in the open message, and the list moves along unseen. In the list they only move the
  choice.
- **After Archive, Delete, Move or Snooze** it goes on as set under "After archiving, deleting or moving" (§3.19); with "Open nothing", or when no
  message is left, one is back in the list.
- **Reply and Reply all** open above the message as in the pane (§3.2); from the list, the message opens with them. Going back keeps the draft, as
  choosing another message does. Gone back before the message was there, the answer isn't begun any more.
- **Another search** while a result is open shows its results in the place of that message, and so does `Down` in the search field.
- **A message that is gone**, with its account for example, leaves what it covered.
- **Hiding it while a message is open** goes to the list, with the focus on its row. While an answer is being written there, the message and the
  answer take the whole width instead, so that nothing disappears that somebody is writing. **Showing it** puts the open message beside the list, and
  the focus stays where it is.
- It is remembered, for all folders, also after a restart, when one begins in the list. A window that gets narrow and wide again has it as before.
- Without the pane `F6` goes from the folders to the list to the header.

**The main menu** (276 wide, `raised`, `borderStrong`, corners of 10; under its button, the right edges in line). What belongs to the whole program
and has no other place:

| Entry | Icon | Key | What it does, and when it is off |
| --- | --- | --- | --- |
| Sync now | `retry` | `F9` | Fetches in every account. Also offline: it tries, and the status bar says what came of it. Off while no account can be reached for want of a sign-in; the bar over the list has the way |
| Command palette… | `command` | `Ctrl K` | §3.4 |
| – | | | |
| Automatic replies… | `away` | | Settings → Automatic replies (§3.22). Off while no account can have them (Microsoft's can, and Google's with one's own client) |
| Import and export… | `save` | | Settings → Import and export (§3.43) |
| – | | | |
| Settings | `settings` | `Ctrl ,` | §3.9, at the page last shown |
| Keyboard shortcuts | `keyboard` | `?` | §3.14 |
| – | | | |
| Check for a new version… | `new-version` | | Settings → About, with the row about new versions chosen (§3.47). It asks nobody by itself: the button there does |
| About my-mail | `info` | | Settings → About (§3.21) |

- An entry that is off is `faint`, and the arrows pass over it (§2.1). The others are never off: what they open says itself what can't be done now,
  for example offline.
- Opened by a click nothing is marked; opened with `F10` or from the keyboard the first entry is. `Up`, `Down`, `Home`, `End` and first letters move,
  `Enter` chooses, `Esc`, `F10` or a press outside closes it. The focus goes back to the button when it had it, otherwise to where it was.
- It is the same in Mail, Calendar and Contacts. Settings has no other button: the gear in the bottom bar and the hint about the keys in the status
  bar went when it came.

**When there is little room.** Below 740 "my-mail" and the reading pane's button go and the field is 300 at most; at 500 px it still has 292. Only
where less than `searchMinWidth` (240) is left, for example at 500 px with text at 150 %, a 32 px button `search` ("Search", `Ctrl+E`) stands in its
place, before the main menu. Pressed, the field covers the whole header, with a back arrow ("Close the search") at its left and the focus in it; the
arrow or `Esc` closes it, clears it, and brings back the list as before the search. While something is searched for it stays.

**Other windows** (writing, a message, an event, first start) have their title in the middle and the round buttons, nothing else: search, panes and
the main menu belong to the main window. `F10` does nothing there.

**Window decorations on Linux** (Windows: §3.45, macOS: §3.46). my-mail draws its own title bar (client-side decorations) **by default on
every Linux desktop, on Wayland and on X11**. That keeps it the same product everywhere.
- Empty header space drags the window (`QWindow::startSystemMove`). Double-click maximises or
  restores. Snapping, tiling and Super-drag stay the compositor's.
- **Resizing** (`startSystemResize`) uses an invisible band **inside** the visible frame:
  `resizeBand` (6 px) along each edge, and `resizeCorner` (16 px) along each edge from every corner
  for diagonal resizing. The window surface is exactly the visible window. A transparent margin
  outside it would make the compositor count that margin as part of the window, because Qt cannot
  declare the xdg window geometry, so snapping, tiling and placement would be off by the margin.
  The band wins over whatever is under it. What is drawn stays out of it: the circle of Close ends 10 px
  from the frame, though a press counts for it up to the band, and scroll bars end `resizeBand` from the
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
  the frame and buttons. Our header stays as a 44 px toolbar with the folder toggle, the search, the
  reading pane's button and the main menu, the last at the right edge, without "my-mail" or the window buttons.

#### Folder pane (240, `window`, padding 12 8 8)

From top to bottom:

1. **New mail** (36, full width minus 4, primary: `accentFill`, `accentOn` 14/600, pencil icon),
   10 px below it. `Ctrl+N`.
2. **Favourites** label (12/500 `muted`), then favourite folders. The default set is All inboxes,
   Flagged, Drafts (across accounts). Any folder can be added or removed from its context menu
   ("Add to Favourites" / "Remove from Favourites").
3. **Accounts**, one block each, `accountGap` (8 px) above each: a header row (12 px chevron,
   account name 14/600 `text`, provider 11 `muted` ("Microsoft 365", "Outlook.com", "Gmail" or "Google" with one's own client, "iCloud", or the
   server's name for any other), or the unread
   total in its place while the account is collapsed), then its folders indented to 32 px. A folder
   with subfolders has its chevron at 16 px and its name at 32 px too, in line with its siblings; its subfolders start 12 px
   further in (the owner, 2026-12-26: at 22 px they stood too far to the right). Well-known folders come first in Outlook's order (Inbox,
   Drafts, Sent Items, Archive, Deleted Items, Junk Email, Snoozed when it exists), then the user's
   folders alphabetically, with subfolders under chevrons. Folder names are the server's, shown as
   they come. Gmail has its own order and its labels: §3.36.
4. A flexible gap.
5. **Next meeting card** (`pane`, `border`, radius 8, padding 10 12): §3.15.
6. **Bottom bar** (border above, padding 8 2 0), the same in all three places: Mail, Calendar and Contacts (`Ctrl+1`, `Ctrl+2`,
   `Ctrl+3`). Settings is in the main menu (above). The place one is in has icon and word, in `selection` with an accent
   outline (§2.2); the others are 32 px icon buttons whose name is in the tooltip and is what a screen reader says (approved on 2026-12-23; three words
   don't fit into 240 px).

**Folder rows** (30, padding 0 10, gap 10, radius 6, 14 `textSoft`). Hover: overlay. Selected:
`selection` + `text`. The count is on the right, 12. Unread counts (Inbox,
Junk Email, user folders) are `accent` 600. Total counts (Drafts, the Flagged favourite) are
`muted` 400. Sent Items, Archive and Deleted Items show none. A collapsed account shows the unread
total of its inboxes. Drop target: dragging messages onto a folder highlights it with `selection`
and moves them on drop (with Undo).

**The menu of a row** (right-click, `Menu`, `Shift+F10`): a folder has Open, Expand or Collapse when it
has subfolders, and "Add to Favourites" or "Remove from Favourites"; an account has Expand or
Collapse, "Sign in again" and "Add an account". The folder's own actions (rename, delete, mark all
as read) join with the milestone that builds them.

**Account states** (drawn and approved on 2026-12-22). Needs sign-in again: a 14 px `warning` icon before the
name and, in place of the provider label, a "Sign in again" link (12/500; "Enter password" for an account with a password, §3.35). The status bar repeats it (below). While an account's
folders are loading for the first time: the account header plus three placeholder rows, each a 10 px
bar at the folders' indent (`placeholderFolder…`, `selectionInactive`, static).

**In the calendar and in Contacts** the pane keeps its place and width: "New event" and the calendars (§3.27), "New contact" and the
groups (§3.37). The next-meeting card stays in all three.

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
| Line 2 | Subject 13 `text`, weight as the sender. Then 14 px `muted` icons in this order: high importance (`negative`), invitation, attachment, snoozed (clock), flag (`warning`). A draft shows "Draft" in `negative` 12/500 before the subject; one that only this computer has says "On this computer" (12 `muted`) before the icons, until the server has it. |
| Line 3 | Preview 13 `muted`, one line, ellipsised (hidden in compact and when previews are off). |
| Inside a conversation | Drawn and approved on 2026-12-22. Indented by 16 px, no avatar and no subject: sender and time, then the preview, also in compact and with previews off (there it is all that tells the messages apart). The user's own messages say "You". 59 tall, 50 in compact. |
| Not read from the cache yet | Three static bars (`selectionInactive`) and the avatar's circle, in a row of the same height, so nothing moves when it arrives. |
| Time format | today: clock time ("09:58"); this week: weekday ("Mon"); this year: date ("12 Dec"); older: "12 Dec 2025". In Snoozed: the wake time ("Tue 08:00"). Format rules in §6. |
| States | hover: overlay. Selected: `accentFill` with everything on it in `accentOn` (§2.1, "Two selections"). Another window in front: `selectionInactive`. Keyboard focus: 2 px ring inside the row, on a selected one in `accentOn` and 2 px in from its edge. Multi-selected: every selected row looks so, with a checked box in place of the avatar. |

**Interaction.** Click selects and shows the message. `Ctrl`-click and `Shift`-click select several.
Double-click on a draft opens it in the writing window, on any other message its own window (§3.26). Drag rows to a
folder to move them. Right-click (or `Menu` / `Shift+F10`) opens the context menu: Reply, Reply all,
Forward · Archive, Delete, Move to…, "Always do this with such mail…" (§3.42), Snooze… · Mark as read/unread, Flag, Categories ▸ · Move to
Other/Focused · Mark as junk / Not junk. For Gmail it is Labels in place of Categories (§3.36). A conversation row expands with `Right` or its count badge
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

#### Reading pane (`pane`)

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
Today 09:58" (13 `muted`) below. A click on the name or the picture opens the person's small card (§3.38, approved on 2026-12-23). The arrow at the end of the row
(32 icon button, "Show the addresses" / "Hide the addresses") expands full details (drawn and approved on 2026-12-22): a box with From, To, Cc and Date (labels 44 wide, `muted`), each address with Copy, and the date in
full ("Tuesday 15 December 2026, 08:05"). If the display name itself contains an address different from the
real sender, the header shows a `warning` icon and "This name doesn't match the sender's address." Signed and encrypted mail has its marks under
this row (§3.39).

**Invitation card** (meeting requests; `window`, `border`, radius 8, padding 14 16, gap 14):
- date tile (46 wide, radius 6, `border`): month strip "DEC" 11/600 on `selection` with `text`, day
  20/600, weekday 11 `muted`;
- title 15/600, "Thursday 17 December, 14:00–15:00 · Room 4 and online" 13 `textSoft`;
- availability, from the calendar: "You are free then" (`positive`, check icon); "Conflicts with
  Platform stand-up" (`warning` icon, text in `textSoft`); unknown (offline): nothing;
- buttons (32, gap 8, 8 above): **Accept** (primary), **Maybe**, **Decline** (secondary: `border`
  outline, `text` 13/500), then on the right **Propose a new time** (text button), shown only where
  another time can be proposed (§7). It opens the panel of §3.13;
- after answering, the buttons are replaced by "You accepted" (or "said maybe", "declined") with a
  "Change" text button. With another time: "You said maybe and proposed Friday 18 December, 14:00–15:00".
  The answer waits 10 s in the outbox, like sending (§3.8), so the toast's
  Undo is certain. Cancelled meetings: "This meeting was cancelled" and "Remove from calendar";
- somebody's answer to the user's own meeting that proposes another time has the same card, to read only: the
  time they propose, and "Said maybe and proposes this time instead of Thursday 17 December, 14:00–15:00" (or
  "Declined and proposes…"). The mail itself says no time anywhere.

**Invitations my-mail judges by itself** (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small3; accounts at a mail server and Gmail; at
Microsoft Exchange judges). The same card. At most mail servers it can't be told for certain who sent a mail. That is the usual case, so it is said
quietly (info icon, 13 `muted`) and one click is enough; the `warning` icon stands only where something doesn't fit. Every line has an icon of 14.

| When | What the card says | Buttons |
| --- | --- | --- |
| A change with another time, sender not certain | "instead of Thursday 17 December, 14:00–15:00" · the availability · "my-mail can't tell whether this really came from Priya, so your calendar changes only when you answer." | the approved four |
| A cancellation, sender not certain | "This meeting was cancelled" · "my-mail can't tell whether this really came from Priya, so it is still in your calendar." | Remove from calendar |
| A change that leaves the time as it was, sender not certain | "Room 2 instead of Room 4" · "You accepted, and that stays" · "my-mail can't tell whether this really came from Priya, so your calendar still has Room 4." Afterwards "Your calendar is up to date" and "You accepted" with Change | **Update my calendar**: nobody gets a mail |
| A change from somebody else than the organiser | `warning` "Priya Raman organises this meeting, but this mail came from sam.lee@example.net. Your calendar was not changed. If in doubt, ask Priya." · "In your calendar: Thursday 17 December, 14:00–15:00" | Show in calendar |
| A cancellation from somebody else | the same, with "The meeting is still in your calendar." in place of the second sentence | Show in calendar |
| The sender didn't pass the check | `warning` "This may not be from Priya: the sender of this mail didn't pass the check. The meeting is still in your calendar. If in doubt, ask Priya, by phone and not by answering." (without the second sentence when it isn't there; for a change "Your calendar was not changed.") | Show in calendar, when it is there |
| Somebody's proposal of another time, not from their own address | `warning` "This is an answer for Lena Fischer, but it came from sam.lee@example.net. Your guest list was not changed. If in doubt, ask Lena." | – |
| Another meeting with the same `UID` is in the calendar | the availability · "Your calendar already has “Winter party” from sam.lee@example.net under the same number, so this one can't be added beside it. Your answer goes to Priya by mail." | Accept, Maybe, Decline, "Show the other one" |
| It isn't clear yet whether it is in the calendar | "my-mail is still looking whether this is in your calendar. The buttons come right after." It is asked again by itself | – |
| The organiser left no mail address | the availability · "The organiser left no mail address, so nobody can get an answer." | Add to calendar; none without a calendar |
| The user isn't named in it (a list, forwarded) | the availability · "You aren't on the guest list. Your answer goes out as club@example.org." | the approved four |

A `warning` stands under the time and before what the calendar has ("In your calendar: …"); what is only not certain comes last, before the buttons.
As long as my-mail hasn't looked into the calendar, everything about the calendar is left out of these sentences: "my-mail can't tell whether this
really came from Priya." is all. A name that shows another address is never used, the address stands there. A mail that names no organiser says "This
mail came from sam.lee@example.net." or "The sender of this mail didn't pass the check.", without whom to ask.

**A guest's answer to one's own meeting** has the card too, when it can't be told for certain who sent it: "Lena accepted" (check, `positive`), "Lena
said maybe" (info) or "Lena declined" (×, `negative`), with the note in quotes ("Lena declined: “I'm travelling, please send me the notes.”"), and
"my-mail can't tell for certain that this came from Lena, so you add it to the guest list yourself." · **Add to the guest list** (primary). It writes
the answer and the note into the meeting, and the toast says "Lena is on your guest list as accepted" (Undo). Afterwards the line is "On your guest
list", with "Show in calendar". From another address: `warning` "This is an answer for Lena Fischer, but it came from sam.lee@example.net. Your guest
list was not changed. If in doubt, ask Lena." · Show in calendar. When the sender didn't pass the check, the sentence of the table, with "Your guest
list was not changed."

**After an answer**, in place of "You accepted" (or "You said maybe", "You declined"): "You accepted. Priya is told when you're back online."
(Change); `warning` "You accepted, but Priya wasn't told: the mail couldn't be sent." (Send again); `warning` "Priya gets your answer, but your
calendar didn't take it." (Try again; where the calendar's server would tell Priya a second time by that, Change in its place); `warning` "The time
changed before your answer went out, so it wasn't sent. Please answer again.", with the buttons; the same with "This meeting isn't in your calendar any
more, so your answer wasn't sent. Please answer again." when it was deleted meanwhile (2026-12-25). When the calendar's server may have told Priya and
nobody can say, it is the sentence for a mail of which that isn't known, and no mail goes by itself. While "Send again" or "Try again" shows, "Change"
doesn't: one way on is enough.

**Several invitations in one mail** have no card. A bar above the text (`selectionInactive`) says "3 invitations came in this mail. They are below, as
files."

**Remote pictures bar** (never in encrypted mail, §3.39) (`role=status`; `selectionInactive`, radius 6, padding 4 4 4 12, gap 10,
13 `textSoft`). Shown only when the sanitiser blocked something: icon, "Pictures blocked to protect
your privacy.", then "Show once" and "Always for Priya" (the sender's first name, or the address).
After "Always for…", the bar goes away. **Too many pictures** (drawn and approved on 2026-12-23, board Last1Questions): the same bar and sign say
"Some pictures are not shown because there are too many." In a conversation whose other messages take up the room it has **"Show them"**: theirs give
way, and they get this bar. When one message alone has too many there is no button, as nothing would help; if the pictures came as files, "They are
among the files." follows. It never shows together with the bar about blocked pictures, which comes first.
The More menu gets "Block pictures from Priya".

**Attachments** (cards 280 wide, `border`, radius 6, padding 8 8 8 12, gap 10; they wrap with 8 px
gaps): 18 px file icon `muted`, name 13 `text`, size 12 `muted`, and a Save icon button (system file
chooser through the portal). Clicking the card opens the file with the default app through the
portal. That is a request, so it is allowed. Program files (`.desktop`, `.sh`, `.AppImage`, `.exe`,
`.flatpakref`, `.jar`, scripts) are never opened: the card shows only Save, its size line says
"3 KB · my-mail doesn't open programs" (that is what everybody can read), and its tooltip "my-mail doesn't open programs. Save it if you
trust it." With more than 3 attachments a "Save all" text button follows them. Downloading
("Downloading… 4.1 of 12 MB") shows a 3 px progress bar in the card. Failure: the size line becomes
"Couldn't download." in `negative`, with a "Try again" button. (Drawn and approved on 2026-12-22.)
A **link to a file** in the cloud opens in the browser and has no Save. Its name is the sender's, so the line under it says where
a click leads: "Link to a file · opens drive.example.com", the host as the internet writes it (`xn--…` where it has other letters),
whole and wrapped, never cut. Screen readers say it with the name. The files of an event do the same (§3.28). (Not drawn; 2026-12-25.)

**Body**: plain text in 15 `textSoft`, line height 1.6 (24), max width 600, with quoted lines (`> `)
indented behind a 2 px `borderStrong` bar in `muted`. HTML is sanitised in Rust, rendered with
scripts off, as wide as the pane minus padding. **HTML colours:** a message that sets no colours
takes our theme's text and background. A message that sets its own colours or backgrounds is shown
as the sender made it, on a white "paper" area (radius 8, padding 20 24, at most 600 wide) (drawn and approved on 2026-12-22). In the
**dark theme** it is darkened, and its paper with it (`paperDark`; approved by the owner without a drawing, 2026-12-26): the web engine turns light
grounds dark and dark words light, keeps the hues, and leaves pictures as they are. A sign that is black on nothing can be lost that way, so the
sender's row has a 32 px button (`appearance`, before the arrow of the details): "Show original colours", and then "Show in dark colours". It counts for
this message while my-mail runs; Settings → Appearance has "Darken messages" for all (§3.18). The dark paper is not the pane's ground, so a message
cannot pass for a part of my-mail on it either. Contrast themes darken nothing. So is every
message that is more than text, lists, links, quotes and plain tables: with a border, a line or a picture it could pass
for a part of my-mail on our own ground (approved on 2026-12-23 for boxes; the short list of what stays is in
ARCHITECTURE §7.2). On the theme's ground a quote has our own 2 px `borderStrong` bar, as in plain text. Links are `link` and always underlined in bodies. Pointing at one shows its real address
in the status bar. Clicking opens the system browser. `Ctrl` `+`/`−`/`0` zoom the body (50–200 %,
remembered).

**Conversations** (drawn and approved on 2026-12-22): the subject with "3 messages" beside it, then the
conversation's messages, newest on top (Outlook's default), as cards (`window`, `border`, radius 8). The newest
and any unread message are open (padding 14 16, 28 px avatar). Older ones are one line (padding
10 12: name 14/500, preview, time) that opens on click.

**States** (drawn and approved on 2026-12-22)

| State | What shows |
| --- | --- |
| Nothing selected | The toolbar disabled, and centred "Select a message to read it" (15/500 `text`) with "214 messages, 7 unread" (13 `muted`) below. |
| Several selected | "3 messages selected" (18/600) and 40 px secondary buttons with icons that wrap in 420 px: Archive, Delete, Move to…, Mark as read, Flag, Snooze. |
| Body loading | The header shows at once from the cache. After 300 ms without the body, four static bars, 12 px high, 92, 85, 88 and 60 % wide. |
| Body not cached and offline | "This message isn't on this computer yet. It will load when you're back online." (15, at most 480 wide) with "Try again". |
| Body error | "Couldn't load this message.", the reason in plain words ("Microsoft didn't answer as expected. Trying again usually helps.", with the name of the account's server as in the status bar) and "Try again". A "Details" disclosure holds the technical error and a "Copy details" button. |
| The server gave only a part (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small2) | A bar above the text (`selectionInactive`, `warning` icon): "The mail server sent only part of this message." with "Try again". After a try that brought no more: "The mail server sent only part of this message again. It may not have the rest." with "Try again". |
| Message deleted elsewhere | "This message was moved or deleted in another app." The list updates. |

#### Status bar (28, `window`, padding 0 12, gap 16, 12 `muted`, `border` above; drawn and approved on 2026-12-22)

Left: a 6 px status dot and text, then "Inbox · 214 messages, 7 unread". Right: a link's
real address while one is pointed at, otherwise nothing (the hint about the keys went on 2026-12-23: they are in the main menu).

| Sync state | Dot | Text |
| --- | --- | --- |
| Up to date | `positive` | "Synced just now" / "Synced 5 min ago" |
| Syncing | `accent` | "Syncing…" (no spinner) |
| First load | `accent` | "Getting your mail…", with no counts yet |
| Offline | `warning` | "Offline · changes are kept and sync when you're back" |
| Server slow (throttled or retrying for more than 2 min) | `warning` | "Microsoft is slow to answer · trying again in 1 min", with the name of the account's server: "Google", "iCloud", "mail.example.org", or "The server" |
| Account needs sign-in | `negative` | "Work needs you to sign in again" with a "Sign in" link; with a password "iCloud needs a new password" with "Enter it" |
| Bringing mail in, or saving it | – | "Bringing in mail · 38%" (a second item; click opens the page, §3.43) |
| The version is three months old | – | "my-mail is 3 months old", once a month (a link to About, §3.47) |
| A change has waited for more than a day, though the account is up to date (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small2) | as the state | "3 changes waiting" (a second item, beside "Synced 5 min ago"). Under the pointer or with the focus on it: "Rowing club: waiting since yesterday, 09:41. my-mail goes on trying." It goes once the server has taken them |
| Outbox not empty | – | "1 message waiting to send" (a second item; click opens Outbox) |

Too narrow for all of it, the counts give way first, then what the state says, which keeps a third of the bar; the links stay, in a window of
500 too (2026-12-26). What is cut is whole in its tooltip, under the pointer and with the keyboard: a state that is cut is a `Tab` stop.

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
| Action bar (52, padding 0 12 0 16, gap 8) | **Send** (primary, 36, send icon), `kbd` "Ctrl Enter", a line, **Attach** (toolbar button), **Encrypt** where the account has a key (§3.40), spacer, save state (12 `muted`, with an icon when something is wrong), **Discard draft**. Below 656 wide Attach is its icon and the key hint goes; the save state takes its short form where the long one does not fit. |
| From (44 row) | Label 64 wide 13 `muted`. Account button "Work · Microsoft 365" with a chevron; its menu (330) has each account's name and address and a check. With one account it is plain text. At the right "Signature **Work**": the signatures, "No signature", "Edit signatures…". |
| To (44 row, grows) | Recipient chips (26, pill, `selectionInactive`, 13 `text`, a × of 8 in a circle of 16 (`titleButton`) with a 24 px target), then the input (14). "Cc" and "Bcc" at the right reveal their rows, each its own. |
| Subject (44 row) | 15/600 input. `Enter` goes to the text. |
| Formatting bar (44, one `Tab` stop) | Bold, Italic, Underline · Bulleted list, Numbered list, Quote · Link, Picture, Text colour ("A" over the colour at the cursor), Clear formatting. On: `selection` fill and accent outline. Where they do not fit (a narrow reading pane), the rarer ones are in "More formatting". |
| Text (padding 18 24; in the reading pane 14 16) | 15/24 `text`. The signature 18 below, 14/21 `muted`, can be changed for this mail; it is sent without a colour. An answer ends with "Show quoted text" (26, outlined), which unfolds the original behind a 2 px bar; it can be edited too. `Up` and `Down` go from one part to the next. |
| Attachment tray (border above, padding 12 16, gap 10, wraps; at most a quarter of the window, then it scrolls) | Cards 240–300 wide with Remove. Uploading: "18.4 MB · uploading, 62%" and a 3 px bar, and the button is "Cancel the upload of …". Too large: "412 MB · the limit is 150 MB" with an error icon. Failed: "Couldn't upload." and Try again. |

**In the reading pane** the card is filled with `window` and has a 1 px `borderStrong` outline and radius 8, no From and no Subject, and
is as tall as its text until it scrolls inside.

**Recipients.** Typing suggests contacts and groups, then people from mail on this computer (§3.38), in a 380 wide popup: avatar, name and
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
  Copy, Remove link. `Ctrl`+click puts the cursor into the link, so that the bar shows where it leads, and opens it when the bar already does: a link that came with
  a quote can name another place than it goes to. What is typed after a link is not part of it.
- *Pictures*: a chosen one has a 2 px accent frame and corners that resize it, never wider than the text. Its
  menu (right click, `Menu`): Fit to the text, Small, Original size, Describe the picture…, Send as an
  attachment.
- *Direction*: each paragraph starts at the side its own words do.
- *Text colour*: the ten colours of §2.12 and Automatic. They are part of the message, so what is sent is the same in
  both themes; the editor shows them in shades that read on its ground (§2.12).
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
- From 20 people in To and Cc an answer says so beforehand: "This goes to 24 people." with "Reply only to Priya". The people of a
  group count one by one.
- A saved message (`.eml`) with hidden recipients is asked about as soon as it is attached (approved on 2026-12-23): "**offer.eml names 2 people in
  Bcc.** Whoever gets this mail could read their addresses." with **Take them out** (primary) and "Leave them in"; "2 people" opens who they
  are ("In the Bcc of offer.eml", 300 wide). Several such files have one bar: "2 files name people in Bcc." The card's size line says "A message · 48 KB · names 2
  people in Bcc", afterwards "A message · 48 KB · without Bcc", and a toast "Took Bcc out of the copy you send. The file on your computer is
  unchanged." Send with the bar unanswered sends nothing and goes to it: "**Not sent yet.** offer.eml still names 2 people in Bcc.", "Take them out and
  send", "Send as it is". When the message inside is signed (not drawn), there is no "Take them out": "It is signed, so they can't be taken out
  without breaking the signature.", "Leave them in", "Remove the file"; after Send "Send as it is" and "Remove the file". A file dropped on the window
  is treated the same; a message attached from inside my-mail never carries Bcc.
  The rest of its words (2026-12-25): one person is "1 person", with "Whoever gets this mail could read the address." and "It is signed, so the
  address can't be taken out without breaking the signature."; "people" opens who they are where there are several files, each under its own heading;
  after Send "2 files still name people in Bcc." with "Send as they are"; several signed ones "They are signed, so nobody can be taken out without
  breaking the signatures." with "Remove the files". Signed files are asked about after the others. The toast for several: "Took Bcc out of the
  copies you send. The files on your computer are unchanged." When it can't be done: "Couldn't take Bcc out: the disk may be full. The people are
  still in it.", "Couldn't keep your answer: … Please choose again.", "Couldn't show who is in Bcc: …". The bar has two rows, its words (13) and its
  compact buttons under them, 12 from the text; it takes the keyboard only when Send stopped. Screen readers hear "Show who is in Bcc" for the link.
  Until the bar is answered the file stays on this computer, as nobody would be asked about it elsewhere: "Draft saved 09:51 · 1 file waits for your
  answer" ("2 files wait for your answer"; files that are still uploading are said first). After the answer it goes there by itself.
- Uploads still running: the message waits in the Outbox until they are done.
- A file still being copied from the disk (a slow network drive): the window stays until it is there, and
  can be written in; what is typed goes along. In the place of the save state, with the clock: "Will send when
  photos.zip is attached" (short: "Waiting to send"), or "Will close when …" after Close. It is read out.
- Otherwise the window closes at once and the undo-send toast shows (§3.8).

**Closing** (Close or `Ctrl+W`) keeps the draft, with no question asked. Only when it can be kept nowhere
(the disk is full and the server can't be reached) a dialog asks: "This draft isn't saved", "Close and
lose it" or "Keep writing", which has the focus. **Discard draft** shows "Draft discarded" with Undo.

**With a screen reader.**
- A file that comes is announced: "plan.txt attached", several at once "3 files attached"; one that fails or is too
  large with its name and the words on its card. How far an upload is stands on the card and is not announced. What was
  wrong with files already when a draft is opened is said once its window has the keyboard.
- "Will send when photos.zip is attached" is announced (above). So is "This isn't an address a link can have".
- The buttons of the formatting bar say whether they are on; those that only do something (Link, Picture, Text
  colour, Clear formatting) do not.
- A link is removed with the keyboard too: `Ctrl+K`, the address emptied, and the button says "Remove link".

### 3.3 First start and sign-in

The address comes first since 2026-12-23 (board Acc1Adding); this section has the first start and Microsoft's sign-in, §3.32 to §3.34 have every
other provider.

One screen in the `window` surface, with a centred header (44: "my-mail" 13 `muted`, window buttons,
no border). The page shows **one** card, 540 wide, centred, `pane`, `border`, radius 12. The two
cards drawn side by side are two states of this card.

**First start** (540 × 560 or more, padding 32 36, gap 14):
- the app mark (§2.11), 56 px;
- "Your mail, on your own computer" (26/600);
- "my-mail talks to your mail provider directly. There is no account with us and nothing is
  tracked." (15/1.55 `textSoft`);
- "Your email address" (label 12/500 `muted`), a field (36) with the placeholder "name@example.com" and the focus, and
  **Continue** (primary, 36, 14/600) beside it. `Enter` presses it. An address of Microsoft's, or of a domain whose mail is there, opens the browser
  with the address filled in (state 1 below); any other goes on in §3.32;
- "Or choose where your mail is" (12/500 `muted`) over the **kinds**: outlined buttons, 48 high, three in a row, two in a narrow window,
  8 px apart, name 14/500 over a line 12 `muted`: "Microsoft" (365, Outlook.com), "Google" (Gmail, Workspace), "Yahoo" (and AOL), "iCloud" (Apple),
  "Fastmail", "Another server" (IMAP). Words, no logos;
- privacy note (`window` fill, radius 8, padding 12, 13/1.5 `textSoft`, lock icon in `positive`):
  "Your sign-in stays in your system's keyring and goes only to your mail provider."

Where the window is too low for the card and what stands under it (a link that waits, §3.23; large text), the page scrolls:
the scroll bar stays in sight, and what gets the focus is brought on screen (2026-12-23).

**Sign-in states** (drawn and approved by the owner on 2026-12-15). They are written for Microsoft; Google and Fastmail in the browser have the same ones with
their name in Microsoft's place ("Waiting for Fastmail…"). The same card, 540 wide,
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
- **State 10** keeps nothing, so the user signs in again after starting a keyring. It exists on Linux only: Windows and macOS always have a
  store for sign-ins.

**When the organisation must approve the app** (`AADSTS65001`, `AADSTS90094` and their kin; its message corrected and approved on 2026-12-23, board
Small1Corrections; padding 32 36, gap 14). It is not state 7: an approval would not lift a rule that blocks the sign-in.
- 36 px circle (`avatar` fill) with the `warning` sign, and "Your organisation needs to approve
  my-mail first" (20/600, line height 1.3);
- "Only an administrator can allow a new app for this work account. Nothing is wrong with your
  account. Send this to your IT team:" (14/1.5 `textSoft`);
- the message (`window` fill, `border`, radius 8, padding 12 14, 13/1.5 `textSoft`, selectable), as
  drawn, with the real client id in `mono` where the drawing has the placeholder:
  > Hello, I would like to use my-mail, a free and open-source mail program, with my work account. It needs an administrator's approval in
  > Microsoft Entra ID, once for our organisation. You can read what it asks for and approve it here:
  > `https://login.microsoftonline.com/organizations/adminconsent?client_id=<client id>`
  > It signs me in and keeps me signed in, and reads my profile. It reads and writes my mail, calendar and contacts, sends mail as me, changes my
  > mailbox settings, and finds names and addresses in our directory. It acts only for the person who signs in. The mail goes from Microsoft
  > to that person's computer and nowhere else.
  > Application (client) ID: `<client id>`
  > Source code: github.com/dogusp/my-mail
  > Thank you.

  What it lists must be what the app asks for when it is built. Where the administrator lands after approving is to be tried;- **Copy message** (primary, 36) shows "Copied" for 2 s. **Try again** (secondary) restarts sign-in;
- below a divider: "Your IT team registered its own app?" (14/500) with **Enter its IDs** (`buttonCompact`), which unfolds two fields side by side
  (gap 12): "Application (client) ID" and "Directory (tenant) ID" (labels 12 `muted`; inputs 36,
  `window` fill, `border`, radius 6, `mono` 13, placeholder `xxxxxxxx-xxxx-…` in `muted`), then **Sign in with
  these** (secondary). The client id must be a GUID. The tenant may be a GUID or a domain
  (`contoso.onmicrosoft.com`). Invalid input shows a 12 `negative` line under the field, "This
  doesn't look like an ID: it has the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx", and the button
  stays enabled (pressing it focuses the first wrong field).
- the **Back** text button, as in the states below, returns to first start.

Adding a second account: the palette ("Add an account"), Settings → Accounts ("Add an account"),
or the account context menu. It shows the card with the address field (title "Add an account", 20/600, no mark and no welcome) in a dialog over the main window
(the dialog frame of §3.9).

### 3.4 Command palette (`Ctrl+K`; also `Ctrl+Shift+P`) (drawn and approved on 2026-12-22)

- A `raised` panel, 560 wide, `borderStrong`, radius 10, 72 px from the top of the window, horizontally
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
off, and there are none during the first load. Only Microsoft
classifies mail: other accounts have no tabs. All inboxes has them as soon as one account does; the mail of the others stands
under Focused there and can't be moved to Other.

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
- **Never over what has the keyboard focus** (2026-12-23; WCAG 2.4.11). Where the usual place would cover it, the
  toast stands right above it, 12 px (`space12`) away, or right below it when there is no room above, and goes back once the way is
  free. In a list the current row counts, in a longer text the line of the cursor. Something at least twice as high as
  the toast (a pane, a list without a current row) is seen around it and moves nothing. It moves at once, without
  sliding, and stays where it is while the focus is in the toast. The look is the approved one; it is most needed in small windows and with larger text.
- **Look**:
  - `raised` fill, 1 px `borderStrong`, radius 10 (`radiusFloating`), `shadowPopup` (§2.9);
  - padding 10 10 10 16, gap 16, content centred vertically;
  - the message in 14 `text` (`textBase`), on one line while it fits;
  - then the action as a text button (`tx`, 32 tall) in `accent` at weight 600 ("Undo", "Try
    again", "Open draft");
  - then a 28 px dismiss icon button (`controlToastClose`) with a 10 px × glyph, named "Dismiss".
- **Width**: as wide as its content, from `toastMinWidth` (320) to `toastMaxWidth` (720). Longer
  text wraps to a second line, and the toast never truncates.
- **Errors** put a 16 px `negative` error icon before the text.
- **One at a time.** A newer toast replaces the one showing. **What nobody may miss is said in turn:** changes to mail that the
  server refused, what is left after changes to meetings (who was not told by mail among it), changes of contacts that stopped, and removals that couldn't be finished. A mail that
  couldn't be sent is said so too, but waits only for a toast whose Undo is nowhere else; a newer word about the same mail takes its place.
  Several of them come one after the other, each when the one before has gone. They wait for an error, or anything else that stays until it
  is dismissed, and for a toast that has an Undo. When another toast takes the place of one of them, it comes back afterwards. A refused change
  to mail, and what is left after a change to a meeting, is also said again after the next start, until its toast was closed or went by itself.
- **No news takes an Undo away.** A toast that only tells something (no error, no Undo of its own) waits while one is showing whose Undo is
  nowhere else, as after removing an account, discarding a draft or sending a message; of several such news the newest is said. That a mail
  couldn't be sent comes by itself, so it waits as well. An error the user has just caused, and the Undo of something done later, are shown at once.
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
- **Undo send** (drawn and approved on 2026-12-22, M5; it holds for everything that tells people: invitations, new times,
  cancellations and answers too, §3.29): Send closes the writing window, and the toast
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
and its state with an icon (13). The message shows a card (`window`, `border`, radius 8, padding 14 16) with what
is wrong or what it waits for and what can be done, the best first:
- "We don't know if this was sent" (one title for every provider since 2026-12-23, before that "my-mail isn't sure this was sent"): "Look in Sent
  again", "Send again", "It was sent, remove it" (the folder by its own name). my-mail never sends twice by itself. What it does before it asks, and the
  words for other servers: §3.35.
- "Couldn't send this message", with the reason: Edit and send, Try again.
- "Work needs you to sign in again": Sign in again.
- "Waiting for the connection"; "Waiting for photos.zip" with a progress bar and Send without the file.

**Four more ends** (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small2), under "Needs you":

| What happened | Words | Buttons |
| --- | --- | --- |
| The draft is gone from the server (mail servers only) | `warning` "This draft is no longer on the server" · "It may have been sent or deleted on another device. If it was sent, sending it here delivers it twice." | Send anyway, Open as a draft (both secondary, as nothing is certain) |
| Some got it | `negative` "Paul didn't get it" ("2 people didn't get it") · "Sent to Priya and Lena. Paul (Bcc) did not get it: mail.example.org refused paul.novak@example.com." | Send to Paul again ("Send to them again"): it goes only to those who didn't get it |
| An address the server can't take | `negative` "Couldn't send this message" · "mail.example.org can't send to jörg@example.net: it doesn't take the letter “ö” in an address. Nobody received the message." | Edit and send |
| Refused after an earlier one that may be out | `warning` "Couldn't send it again" · "The first one may have been sent. my-mail did not find it in Sent, but this server may not keep a copy." (where it keeps copies, §3.35's words for that) | Look in Sent again, Send again, It was sent, remove it |

Whoever didn't get it is named only for encrypted mail, where everybody in Bcc gets a letter of their own: a server that refuses one recipient of any
other mail takes it for nobody. The toast says it too: "Paul didn't get “Plan”: iCloud refused the address." with "Show". Such a message can't be edited,
as somebody has it. The name of the server is the one of §3.35 ("iCloud", or "the mail server"). With an address the server can't take, "Try again" is
not offered: it would end the same way.

Where the server's limit is known already, the same is said while writing, in a bar of the writing window: `warning` "mail.example.org can't send to
jörg@example.net: it doesn't take the letter “ö” in an address." with "Remove the address", and a `warning` sign on the name. Send stops there: it
sends nothing and moves the focus into the bar. The limit is known from the last mail that went there. Of a group only that person is left out; the chip
is read with "your mail server can't send to this address" ("… to somebody in it").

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
- **Opens**: `Ctrl+,`, the main menu (§3.1), or the palette ("Settings").
- **Closes**: `Esc`, the Close button, or `Ctrl+,` again. Below 740 `Esc` on a page goes back to the list of pages first (§3.44).
- Changes apply at once. There is no Save and no Cancel (GNOME and KDE convention), and anything
  that can be lost is undoable (§3.10).
- It reopens at the section last shown.

**The dialog frame** (shared with every modal dialog):
- **Window**: modal, inside the main window, on the scrim (§2.1 `scrimTint` + `scrim`).
- **Size**: `settingsWidth` × `settingsHeight` (880 × 600). In a smaller window it shrinks to the
  window size minus `dialogMargin` (24) on every side; below 740 minus 12, and the pages come first (§3.44).
- **Position**: horizontally centred, with its top at (window height − dialog height) / 2 − 10, so
  it sits 10 px above centre (top 90 in an 800 px window).
- **Look**: `pane` fill, 1 px `borderStrong`, radius 12 (`radiusLarge`), `shadowDialog` (§2.9).
- **Header** (`dialogHeaderHeight` 52, padding 0 10 0 20, `border` below): the title "Settings" in
  `textHeading` (16/600), then a 32 px Close icon button with the 12 px × glyph.
- **Navigation** (`settingsNavWidth` 200, padding 12 10, gap 2, `border` on its right), twelve pages: Accounts,
  Appearance, Mail, Rules, Calendar, Writing, Encryption, Automatic replies, Notifications, Import and export, Keyboard, About. It is as wide as its longest
  name needs, at most a third of the dialog, and scrolls when it is too low (2026-12-22).
  - Items: 32 tall (`control`), padding 0 10, radius 6, 14 `textSoft`.
  - Pointer: the `hover` overlay.
  - Selected: `selection` fill and `text`.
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

Appearance: §3.18. Mail: §3.19. Keyboard: §3.20. About: §3.21 and §3.47. Automatic replies: §3.22. Calendar: §3.31. Encryption: §3.41. Rules:
§3.42. Import and export: §3.43. An account's own page: §3.35.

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
| Line 2 (2 px below) | 12 `muted`, the kind: "Work · Microsoft 365" or "Personal · Outlook.com"; for the others with how it signs in: "Personal · Gmail · app password", "Work · Google Workspace · own client", "Personal · iCloud · app-specific password", "Personal · Yahoo · app password", "Personal · Fastmail", "Mail server · mail.example.org", "Mail server · on this computer". When the account signs in through its organisation's own app registration (§3.3), "· your organisation's own app registration" is added. |
| Line 3, only when the account needs signing in again (2 px more above) | A 13 px warning icon (`iconInline`), gap 6, then 12 `warning`: "Needs you to sign in again: its mail is not updating"; with a password "Needs a new password: its mail is not updating". |
| Sign in again ("Enter password") | Only on rows that need it. A small secondary button (`buttonSmall`: 32 tall, padding 0 12, 13/500). It opens the sign-in card for that account. |
| More | A 32 px icon button with three dots (radius 1.3), named "More for this account". `Menu`, `Shift+F10` or right-click on the row open the same menu. |

**The row's menu** (`menuWidth` 230, padding 6, gap 1, `raised`, 1 px `borderStrong`, radius 10,
`shadowPopup`; it opens under the More button, right edges aligned):
- **Account settings…** (first, since 2026-12-23): the account's own page, §3.35;
- **Sign in again**, or **Enter password again** for an account that has a password: always offered (it renews the sign-in even when nothing is wrong);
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
  - **Events written but not saved or not sent** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) are only on
    this computer (§3.29), so Remove asks about them too. They stand after the unsent messages: "2 unsent messages, 1 draft of an event and 1 change
    that hasn't reached the server would be lost. Everything else stays on the server." One is "1 draft of an event", more are "3 drafts of events",
    also when a draft changes an event that exists; that event stays on the server. When it is all there is: "1 draft of an event would be lost.
    Everything else stays on the server."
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

Nothing is left (2026-12-23): every screen of the product is drawn and approved. The last ones are in §3.1 (too many pictures), §3.27 (a shared
calendar), §3.29 (cutting a series), §3.34 (a server inside the user's network), §3.44 (narrow windows), §3.48 (the locked keyring) and §4.7 (the Mac's
keys). Four small parts were accepted without a drawing, built from approved parts only: §3.29 (who sends the invitations), §3.39 (signed for somebody
else; which key), §3.43 (labels from Google Takeout). What comes up later is listed here, and drawn and approved before it is built.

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
- **Few questions only**, for what cannot be undone: deleting permanently, emptying Junk Email or Deleted Items, removing an account that would lose
  something (§3.10); since 2026-12-23 also deleting a calendar or a label, removing a key of one's own (§3.41), the first change to the rules at
  Microsoft (§3.42), cancelling a meeting with people, for the message one may want to add (§3.29), and cutting a series that loses something,
  moving an event to another calendar when guests hear of it or something is lost, and who tells the others where a calendar server doesn't say it
  (§3.29, these three with a look and a focus of their own). 440 wide; the act in `negative`
  words, then Cancel, which has the focus. Everything else is undone.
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
- **The month**: the chosen day filled with `accentFill` (its number `accentOn`), today's number in `accent`, days gone by in `faint`
  and not to be chosen. One `Tab` stop: arrows a day or a week, `Home` and `End` the ends of the week,
  `Page Up` and `Page Down` a month, `Enter` confirms. For snoozing also a time: three usual ones, and a field
  that takes "8", "0800" or "8:00". What was chosen is written out beside the button.

- **Propose a new time** (approved without a drawing on 2026-12-23, from the parts above): the month and the
  time as for snoozing, starting at the meeting's own time; the length stays. Under them what the calendar has
  then, as on the invitation card (nothing while it is not known); **Your answer**, two chips, **Maybe** and
  Decline; a field "Note to the organiser (optional)"; and the time written out from start to end beside
  **Propose**. At the meeting's own time it says "It is Thursday 17 December, 14:00–15:00 now" and the button
  rests. Closed without proposing, it is as it was left when it is opened again for the same meeting. In a low
  window it scrolls. It is in the palette too.
  In the calendar it is the same panel (2026-12-25): from the quick look, which closes first, at the event; from the bar of its own window or of its
  page, at the button. Dragging somebody else's meeting opens it with the time already chosen (§3.29); a dragged edge proposes that length, and one
  dropped at a time that is over begins at the meeting's own time. What was written stays when the same meeting is dropped once more, and when
  my-mail couldn't take the proposal. The `Enter` that dropped the meeting never proposes, however long it is held, nor does one right after it: it
  has to be pressed anew. A meeting that is over has no other time, here and in a message, and one that the keys took back to its own time opens nothing.
- **Flagged and Snoozed by date** (board M4Pickers): the soonest first. Flagged is in "Overdue", "Today", "Tomorrow", "This week", "Later" and
  "No date"; Snoozed in "Back today", "Back tomorrow", "Back this week" and "Back later". A week is the calendar's. The sort menu says
  "Soonest first" and "Latest first" there.

### 3.14 Keyboard shortcuts (`?`, `Ctrl+?`, `F1`; M4, drawn and approved on 2026-12-22)

A dialog, 880 × 600: the keys of the core's command list in three columns, "Find a shortcut" in its header (by
name, other word or key), and a line at the foot that points to the palette. In a smaller window, or with
larger text, it has fewer columns and scrolls with `Up`, `Down`, `Page Up` and `Page Down`.

The keys of the calendar, the contacts and the rules (§4.4 to §4.6) have a group each after those of the commands, and those of the place that is
shown come first, at the top of the first column. Each key has its own line, in the words of those tables: "Earlier", "Later", "Move it a day on".
What moves, opens and closes everywhere (the arrows, `Enter`, `Esc`) is in no group. A Mac shows its own keys (§4.7).

### 3.15 The agenda and the next-meeting card (D1, drawn and approved on 2026-12-22)

The agenda is the calendar's fifth view since 2026-12-23 (§3.27): the view bar stands over it, each title has its calendar's shape before it, and what can be
done with an event is as in the quick look (§3.28). The agenda stands in the message list's place, the chosen event in the reading
pane's. Every time and countdown is the core's; the interface has no clock of its own.

**Eight days, moved by seven** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24). The agenda shows eight days from
the chosen one, "Today" the present day and the next seven. Earlier and Later go by seven, so the last day of one page is the first of the next and
nothing is skipped.

**The list** (384, `pane`): today and the next 7 days. Its own title line is gone, the view bar says "Agenda" and "From Tuesday 15 December":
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

**The details**: a 48 px toolbar ("Mail everyone", "Propose a new time" where it can be, "Open in its own window", More, with "Open in Outlook on the
web" for Microsoft's), then the title (22/600), when, where and how often (14 `textSoft` with a 16 px icon each), "Join" and "Copy the link",
"Mara Lindqvist invited 4 people" with a 32 px row for each and their answer, and the start of the
description (15/24, at most 600 wide). An answer is an icon and a word: Organiser, Accepted (`positive`), Maybe,
Declined, No answer yet.

**The card** (`pane`, `border`, radius 8, padding 10 12, gap 3), over the bottom bar in every view, for all accounts:
"Next · in 12 min" (12 `muted`) and "Today", the title (14/500), "10:00–10:15 · Online" (12 `muted`) and "Join" (the
same rule). A click opens the agenda at the meeting, "Today" at the present time. States: "Now · ends in 9 min";
further away "Next · 11:30"; "Supplier call overlaps"; "Nothing today" with tomorrow's first meeting; one line for "All day · Release week 2.4" and
"Nothing else today"; "As of 08:30, you're offline"; hidden while nothing is known. At a reminder's time it turns into the reminder (§3.28).

**The status bar** says "Today · 5 meetings, next in 12 min" in place of the folder and its counts while the calendar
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
  sender, the subject and the preview, which shows the part that matched. In unread mail sender and subject are 600 as a whole.
  They have the message menu of §3.12, and the commands are about the chosen one. A draft that only this computer has
  says so here too, and can be opened and deleted as in Drafts. One result is chosen at a time;
- a message that only the server has opens at once with its header, and while it is fetched and when that fails its text has the reading
  pane's states (§3.1), "Try again" among them; the buttons above it are off until it is here. Where its page isn't open a toast says why;
- at the end what was searched ("Searched the mail on this computer, back to 15 September.") and "Search on the server"
  (secondary, 32). What was found stays while it is searched ("Searching Microsoft…"); the rest comes under
  "On the server · 12". Offline there is no button, and the line says so.

**Servers of several accounts** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24). The approved "Searching
Microsoft…" stays the form: who is searched stands in it, never "the server".
- **Who**: the accounts that are asked, not all there are. All of them at Microsoft, or all at Google: "Searching Microsoft…", "Searching Google…".
  Otherwise by the accounts' names: "Searching Work…", "Searching Work and Personal…"; from three on "Searching 3 accounts…".
- **Afterwards** the line has one sentence for each thing that is so, in this order, each with the names of its accounts; from three on "3 accounts":

| When | The line |
| --- | --- |
| a server didn't answer | "Couldn't search the server of Personal."; several: "Couldn't search the servers of Work and Personal." (Try again) |
| it needs a new sign-in | "Personal needs you to sign in again before its server is searched."; several: "Work and Personal need you to sign in again before their servers are searched." (Try again) |
| a server can't look for what was asked | "The server of Work can't search for this. Only its mail on this computer was searched."; several: "The servers of Work and Personal can't search for this. Only their mail on this computer was searched." No button: asking again changes nothing |
| a server has more and doesn't give it | "Work gave only a part of what it found. Another word or a filter narrows it down."; several: "Work and Personal gave only a part of what they found. Another word or a filter narrows it down." |
| none of these | "Searched the mail on this computer and on the server."; several: "Searched the mail on this computer and on the servers." |

- **Together**: "Couldn't search the server of Personal. Work gave only a part of what it found. Another word or a filter narrows it down." with "Try
  again".
- **More that can still be had** comes by itself while one scrolls, so "only a part" isn't said for it; while it is fetched the line is "Searching
  Work…". Only when there is no row to scroll to is it said here too.
- **Nothing found**: these sentences take the place of the advice, but the last one doesn't: then "Check the spelling…" stays.

**Filters** (26 px pills like the list's chips, wrapping): From, Date and Folder open their choices, Unread, Flagged
and Has files go on and off. One that is set shows its value ("From Nadia Torres") on `selection` with a ×; a click on it clears it.
They combine. Typed filters (`from:nadia`) set the same ones. Date: Today, Last 7 days, Last 30 days, This year, "Between two
dates…". The last opens §3.13's month with "From" and "To" over it (*not drawn; built from the
approved month*): the first day chosen, it goes on to the last; days to come can't be chosen.

**Nothing found**: "No results for “bugdet”", "Check the spelling, try fewer words, or look further back.", and
"Search on the server".

**In the message** the words have a `selection` band behind them, in the subject and in the text. On a chosen result, what matched has a line under it (§2.1).

### 3.17 Settings → Notifications (D1, drawn and approved on 2026-12-22)

"New mail": the switch "Show notifications", "For new mail, and for a message that couldn't be sent." "Next
meeting": the switch "Show the next meeting", "A small card under the folders. The calendar keeps every meeting
either way." Both are on at first, apply at once and are rows as on the other pages (§3.9). With the first off
the choice below is disabled and keeps its value; with the second off the card is gone and leaves no gap. Since 2026-12-23 there are two more, on at
first: "Show reminders", "At the time each event asks for.", under the heading "Calendar" with "Show the next meeting"; and "Number on the Dock icon" on a Mac, "Number on
the taskbar icon" on Windows, "Unread mail in the inboxes, 10 now." (§3.45, §3.46; not on Linux). What notifications show holds for reminders too: with
"Only that there is new mail" a reminder says "An event starts in 15 minutes".

"What notifications show", between them, a choice that applies at once: "Sender, subject and first line" (the default),
"Sender only", "Only that there is new mail", each with a line that says when it is good (12 `muted`). A round 16 px
mark: a 1.4 px `muted` ring, `controlOn` with a 6 px `accentOn` dot when chosen. A switch and a check box that are on are `controlOn` too, with the knob or the
mark in `accentOn`.

### 3.18 Settings → Appearance (M7, drawn and approved on 2026-12-22)

**A setting** (all pages): its name 14 `text`, a note 12 `muted` under it, its control at the right edge, a `border` line below.
When less than 220 is left for the words, the control goes below them. A group starts with a 14/600 heading and a note.

- **Theme**: three pictures (132 × 54) of the app in it: System (half dark, half light), Light, Dark; the chosen one has a 2 px `accent`
  ring. Under them what System gives now: "Your desktop is dark now, and my-mail follows it."
- **Accent colour**: System (a wheel of four colours) and the eight of §2.3 as circles in their base colour, in the order Blue, Purple,
  Pink, Red, Orange, Yellow, Green, Graphite; the name of the chosen one beside "Accent colour". Whoever had one of the five that are gone finds the
  nearest chosen (§2.3).
- **Darken messages** (a switch, on): "In the dark theme. Each message has a button for the colours it was sent in." (Approved without a drawing, 2026-12-26.)
- **Density**, **Text size** (− 100 % +, 90 to 150), **Motion** (System, Reduced, Full), **Use the desktop's title bar** (Linux only; what
  stays in our header: §3.1).

Everything applies at once, in this dialog too.

### 3.19 Settings → Mail (M7, drawn and approved on 2026-12-22)

- **Reading**: Show as conversations, Show previews (switches), Mark as read ("When I open it", "After 3 seconds", "Only when I mark
  it"), and what opens after archiving, deleting or moving.
- **Focused and Other**: a switch for each account that has them. my-mail does the sorting into tabs itself, so it works offline too.
- **Pictures from the internet**: "Allowed senders" with their number and Show. That page has a way back, a search field once there are many,
  and for each sender the name, the address, the day and Remove (Undo in the toast). Without any it says how to add one.
- **Mail on this computer**: "Every message is in the list, always. The text and files of older ones come from the server when you open them." How long text and files are kept (1 month, 3 months, 1 year, everything; first 3 months), and what they take with Free up
  space. When the disk is nearly full a `warning` line says so. After Free up space only later mail is fetched ahead, so the note reads "Mail that came
  after you freed up space opens without a connection." until another time is chosen, or the freed mail is older than the time kept (2026-12-23).
- **Links to mail addresses**: "Show me how" (§3.23).

### 3.20 Settings → Keyboard (M7, drawn and approved on 2026-12-22)

A search field, then every command with a key, in the groups of §3.14 in one column. What is found is bold; when another word of the command
was found the row says it ("also: mark"). The sentence above leads to the palette, which has the commands without a key. The keys cannot be changed.

### 3.21 Settings → About (M7, drawn and approved on 2026-12-22)

The app mark (§2.11), the version with how it was installed ("Version 1.0.0 · Windows, installed") and Copy details; the row about new versions (§3.47); "**Nothing is
tracked.** my-mail has no server and sends no statistics or crash reports. It talks to your mail providers, and to others only for what you ask for: a sender's
pictures, a key, a new version." (corrected on 2026-12-23); the licence, the source code, a report, and what it is made
with. "Show their licences" has a list (250) with the text beside it; in a narrow dialog the text is below. The browser is opened by the core only.

### 3.22 Settings → Automatic replies (M7, drawn and approved on 2026-12-22)

- **Accounts** as tabs, with a dot where the replies are on; none with one account.
- **When**: Off, On, Between two dates. The dates open the pickers' month (days before today cannot be chosen), a time the half hours, where any
  other can be typed; the time zone opens a search.
- **What it says**: the writing window's editor without pictures, for "Your organisation" and "Everyone else"; a personal account has one text.
  For everyone else: who gets it (anyone, my contacts, nobody; "My contacts" has the link "Contacts" to them, §3.37) and "Copy the other text". With nobody a sentence takes the text's place.
- **Foot**: "Turn on" or "Save changes", Discard changes, and a line that says what is true at Microsoft now. This is the only page with a Save: other people
  read the text, and half of a sentence must not go out.
- **States**: getting them; couldn't get them, not allowed by the organisation (a page, never a form that may be wrong); offline (the form as it was,
  resting, with the time); couldn't turn on (the text is kept, Try again); nobody outside gets it; the end is before the start (the focus goes to the
  dates).

**At every provider** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24). One sentence for all wherever it is true
for all, at Microsoft too.

| Where | Microsoft, before | From now on |
| --- | --- | --- |
| the foot, with "Off" chosen | "Changes here are the same in Outlook." | all: "Every app that uses this account shows the same." |
| the foot, before they are turned on | "Each person gets it once, however often they write." | Microsoft: the same. Gmail: "Each person gets it once, and again if they still write after four days." |
| the note under "My contacts" | "Only people in your Outlook contacts" | all: "Only people in this account's contacts" |
| why something failed | "Microsoft is slow to answer", "Microsoft didn't answer as expected" | the name of the account's server, everywhere in my-mail where a reason is given: "Google is slow to answer", "iCloud didn't answer as expected", "mail.example.org didn't answer as expected"; "The server …" where none is known, or where the accounts it may be about have none in common. A calendar or an address book can be at another server than the mail, so there it is Microsoft, Google or "The server" |
| the organisation doesn't allow it | "Your organisation decides that. You can set automatic replies in Outlook on the web." · Open Outlook on the web | Gmail: "Your organisation decides that. You can set automatic replies in Gmail on the web. If another account opens, switch to alex@example.com there." (Google has no documented link that names the account) · Open Gmail on the web |

Gmail has one text for everybody, as a personal account has. Who gets it can be narrowed at Google only; my-mail keeps that and says so in one line
under the text (12 `muted`): "At Google it is set that only your contacts get this.", "… only people in your organisation get this." or "… only your
contacts in your organisation get this."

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

Double click, `Ctrl+O` or "Open in its own window". The reading pane under a title bar with the subject and the round
buttons (§3.1), without search and main menu; 900 × 680 at first, then as the last one was left; at
least 480 × 360. Several can be open; one that is open already comes to the front. `Ctrl+W` and `Esc` close it. After Archive, Delete or Move here it closes, and the
toast is in the main window (Undo brings back the message, not the window); when that happened elsewhere it stays and says so. Reply opens in it.

Its keys are those of what is done with a message, New mail, Undo and zoom. The palette (`Ctrl+K`) and the list of keys (`?`) open in it too and
have only what works there: the commands and "Move to Projects", not the folders, settings and search of the main window (2026-12-23).

### 3.27 The calendar and its views (drawn and approved on 2026-12-23, board Cal1Views)

In the same window as mail (`Ctrl+2`). It opens on today in the view used last, the first time in **Work week**. Another view keeps today, also on
a weekend, when the work week around it doesn't show it. `Ctrl+N` makes what is on screen: an
event here.

**The left pane** (240, as in mail), from top to bottom:
1. **New event** (36, primary, plus sign).
2. **The small month**: its name (13/600) with "Previous month" and "Next month" (28), the first letters of the days (11/500 `muted`), week numbers
   (11 `muted`), days in cells 28 × 26. The days on screen are one band in `selection`; today is 600 `accent` with a 2 px `accent` line under it; days
   of other months are `muted`. A click shows that day in the view that is open.
3. **The calendars**, a block for each account: chevron, name 14/600, provider 11 `muted`, then rows of 28: check box, the calendar's shape, name 14
   `textSoft` (`muted` while it is hidden), a lock when it can only be read. A colleague's calendar that they closed again has a `warning` sign
   there, with "No access to this calendar any more" for the pointer, the keyboard and screen readers; what was read of it stays. An account that needs signing in has the `warning` icon and its link here
   too. An account without a calendar isn't in the pane.
4. The next-meeting card (§3.15) and the bottom bar (§3.1).

**The menu of a calendar** (264): "Show only this one"; "Colour: teal" over eight of the category colours in a row, the one in use with a 2 px ring;
"Use for new events", "Rename…" (`F2`), "Delete calendar…" (`negative`; it asks: "Delete “Team events”? Its events are deleted too. This can't be
undone."). An account's menu has **"New calendar…"** (approved without a drawing, 2026-12-25), which opens a row with the name's field and "New calendar"
in it, and **"Open a shared calendar…"** for a colleague's calendar at a work account of Microsoft: only then, and never
before, the further permission is asked for in the browser.

**Deleting a calendar** (2026-12-23; the question's sentences and "Take out of my list" are approved, the rest is not drawn, approved by the owner,
2026-12-24). "Delete calendar…" or `Delete` on its row. The question of §3.12 (440): "Delete “Team events”?" (16/600), "Its events are deleted too.
This can't be undone.", then, 13/19 `textSoft`, only what is so:

| When | Added |
| --- | --- |
| something is still to come | "The next one is “Offsite”, Fri 18 December, 10:00." There is no number, as my-mail doesn't have every event |
| the user invited people to something still to come | "You invited people to “Offsite” and 2 more. They may not be told. Cancel those first if they should know." |
| changes in it haven't reached the server | "2 changes that aren't saved online yet are lost." |
| new events go there | "New events go to Work · Calendar from then on." |
| always, last, `muted` | "If you share it with others, they lose it too." |

- **The number of events** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24). It takes
  the place of "Its events are deleted too.", and "This can't be undone." follows as before. A series counts as one event.
  - *my-mail has the whole calendar*: "Its 214 events are deleted too."; one: "Its only event is deleted too."; none: "It has no events."
  - *It has only a part*, as at Microsoft, where it keeps a span of time, or before the first reading is done: "Its events are deleted too, at least
    214 of them.", with one "at least 1 of them". With none here the approved sentence stays: "It has no events" could be wrong.
- **Buttons**: **Delete calendar** (`negative` words), then **Cancel**, which has the focus; `Esc` cancels. An empty calendar asks too, because
  nothing brings it back. *Heard as*: title, all sentences, "Cancel, button".
- **Afterwards** "Deleted calendar", without Undo. Until the server has answered the row is `muted` with the sign of what waits. Refused: an error
  toast, "Couldn't delete “Team events”. It is still there with its events." (Try again). A new calendar and a new name wait in the same way. What the
  server didn't take has the `error` sign, and its menu begins with "Try again" and "Discard".
- **A name** (approved without a drawing, 2026-12-25) is typed in the row, as a folder's: "A calendar needs a name.", "That name is too long.", "There is
  already a calendar called Team events here."
- **Offline**, or while an event is being moved into it or out of it, the entry is off, with its reason under it (12 `muted`): "You're offline.", "An
  event is still being moved."

What may not be deleted:

| Calendar | In its menu | `Delete` on its row |
| --- | --- | --- |
| the main one of an account | "Delete calendar…" is there but off, under it "Invitations arrive here, so it can't be deleted." | a toast: "Invitations to Work arrive in “Calendar”, so it can't be deleted. You can hide it." (Hide it); hidden already, without the last sentence and the button |
| somebody else's, shared with the user | no "Delete calendar…"; "Take out of my list", here only, with Undo (below) | takes it out of the list: "Took “Mara Lindqvist” out of your list. Mara still has it." (Undo). While something in it waits: "2 changes in this calendar aren't saved online yet. Take it out of your list when they are." (approved without a drawing, 2026-12-25) |
| one's own that the server keeps | off, under it "Google doesn't allow it." | a toast: "Google doesn't allow “Birthdays” to be deleted. You can hide it." (Hide it) |

An entry that is off can still be reached with the arrows, and its reason is read with it. The main calendar is never offered for deleting, whatever
its server allows.

**"Open a shared calendar…"** (drawn and approved on 2026-12-23, board Last2SharedAndMac; in the palette too). A dialog (480, radius 12, padding 20
22): the title and Close; "Account" with a drop-down, only with two work accounts or more; "Whose calendar?", a field ("Name or address") with the
suggestions of the writing window (§3.38) and "Search Example Ltd for “ma”" at their end; until the permission is given a notice with the lock: "The
first time, Microsoft asks for one more permission in the browser: to read and change calendars that others share with you. my-mail uses it only for
those you open here."; **Open** (primary), Cancel; at the foot, 12 `muted`: "Other calendars that a colleague shares, beside their main one, come here
by themselves once you accept them in Outlook." The focus is in the field. What follows are dialogs of 364:

| Case | Title and words | Buttons |
| --- | --- | --- |
| the permission | "Finish in your browser" · "Microsoft asks there whether my-mail may also use calendars that others share with you. Come back here afterwards." · spinner, "Waiting for Microsoft…" | Cancel, "Open the page again" |
| only busy times are shared, often a company's default | "Only when they are busy" · avatar, name, address · "Mara shares only when they are busy. You would see blocks without titles or places." | **Show that**, "Ask Mara for more…" |
| not shared, or no such address; Microsoft doesn't say which | "That calendar can't be opened" · "Microsoft says no for paul.novak@example.com. Paul hasn't shared the calendar with you, or the address isn't right." | **Ask Paul…**, "Change the address" |

- "Ask Mara…" opens a mail, which the user reads and sends: "Could you share your calendar with me?", "Hi Mara, could you share your calendar with me?
  Reading is enough. Thank you."
- Refused in the browser: back to the first dialog, with what was typed. An administrator has to agree: the card of §3.3. Already in the list: it is
  switched on and its row takes the focus. Offline, under the field: "You're offline. A calendar can be opened when you're back."; an address without
  its end: "The end is missing: it looks like name@example.com."
- What else can be in the way stands under the field too (approved without a drawing, 2026-12-25): "Work has to be signed in again first.", "The
  keyring is locked. Unlock it and try again.", "Your organisation doesn't let my-mail open calendars of others.", "Microsoft doesn't answer. Try again
  in a moment.", "Couldn't save this on your computer. Try again."; under the field, and in place of the toast's Undo: "Changes in Mara's calendar aren't
  saved online yet. Try again when they are."
- While the server is asked, the dialog stays as it is, with the spinner and "Waiting for Microsoft…"; other letters in the field, another account or
  Cancel end that. The directory is asked only when its line is chosen, and answers in the list as in the writing window (§3.38). Where the user
  chooses it without the permission, the browser asks for it, and the dialog stays.
- Then the calendar stands under the account with a colour and a shape of its own, and a toast says "Mara Lindqvist's calendar is in your list. You
  can only read it." (Undo; the second sentence only where it is so). Its menu: "Show only this one", the colours · "Write to Mara", "Ask Mara for
  more…" (where little is shared) · "Take out of my list" (`Delete`), which removes it here only, with Undo. It has no "Delete calendar…" and no
  "Rename…".

**The view bar** (48, `window`, `border` below, over grid and all): **Today** (secondary, 32), "Earlier" and "Later" (32 icon buttons), the title
20/600 ("14–18 December 2026", "December 2026", "Tuesday 15 December 2026", "Agenda") and beside it 13 `muted` ("Week 51", "From Tuesday 15
December"); at the right **Day, Work week, Week, Month, Agenda** (outlined buttons 32 high, 4 apart, one radio group, the current one in `selection`
with an accent outline) and More. Where they don't fit, the five are one button with the current view's name and a menu. **More** (264): "Go to a
date…" (`Ctrl+G`) · "Taller hours" (`Ctrl` `+`), "Lower hours" (`Ctrl` `-`) · "Week numbers" (check mark), "Second time zone…" · "Calendar settings…".

**Day, Work week and Week.**
- A day's heading (44): number 20/600, weekday 13 `muted`; today in `accent` with a 2 px `accent` line over the column. All-day events are bars of 22
  in rows of 24 under it, across their days; "All day" (12 `muted`) stands in the column of the hours; more than three rows end in "2 more".
- Hours are `hourHeight` high with a `border` line; their names (12 `muted`, right-aligned, on the line) are in a 52 px column. Work hours and work
  days stand on `pane`, everything else on `window`. The day opens with the present time a third from the top, another one at the start of work.
- **Now**: the agenda's 2 px `accent` line in today's column, its time (12/600 `accent`) among the hours, in place of an hour it would cover.
- **At the same time**: side by side, as wide as the room allows, three at most and never under 60; what is left is "+2" (`accent`, outlined, at the
  right edge) and opens the day's list there. The 8 px at the right of each day always stay free for a click.
- **Short events** take the room of half an hour, for the overlaps too; the bar at their left has the true length. Under 40 px in height title and
  time share a line.
- A day needs `dayMinWidth` times `textScale`. When the days don't fit there are three, then one, and Earlier and Later go by as many.
- **A second time zone** is a second column of hours at the left of the first, `muted`, with the names of both places over them ("New York", "Berlin"
  11 `muted`). Not more than two.

**When the clocks change** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24). Every day is drawn with 24 hours, so
the hours of a week stay on one line. Only the day itself differs:
- **The missing hour** (in Berlin 02:00 to 03:00 on Sunday 28 March 2027) is there, empty, on `window`, with "Clocks go forward" (12 `muted`, cut at
  its end) in it. An event that goes on across it is drawn over it; its times are right, it only looks an hour longer. What is dropped or typed there
  becomes an hour later, and the form says so before saving: "02:30 doesn't exist on this day, as the clocks go forward. It becomes 03:30."
- **The double hour** (02:00 to 03:00 on Sunday 31 October 2027) is one row for both. "Clocks go back, this hour comes twice" (12 `muted`) stands in
  it while it is free. Events of the first and the second hour stand side by side where they would overlap, and their times name the zone: "02:30
  CEST", "02:30 CET". One that would end above its start is drawn as half an hour. The line of now goes through the row twice, with the zone beside
  its time. A time typed there is the first of the two, and the form says it: "02:30 comes twice on this day. This is the first one, CEST."
- *Heard as*: the day's heading ends with "Clocks go forward at 02:00" or "Clocks go back at 03:00"; an event in the double hour is read with its
  zone.

**Month.** Five or six weeks fill the height. Each day has its number (13/500; today `accent` and 600 with the 2 px line; "30 Nov", "1 Jan" where a
month begins or ends), bars for all-day events, then a line of 20 for each event: shape, time 12 `muted`, title 12. What doesn't fit is "+3 more"
(12/500 `accent`). Weekends and other months stand on `window`, the rest on `pane`. A click on the number opens the day, one on free room a new event.
**"+3 more"** opens the day over the month (264, floating): "Tuesday 15 December" 16/600, Close, all its events, "Open the day". `Enter` opens it,
`Esc` closes it.

**Agenda**: §3.15 under the view bar.

**Go to a date** (`Ctrl+G`; 264, floating): a field that reads "4 jan", "tomorrow" or "week 2", the day it understood written out under it ("Monday 4
January 2027", 13 `muted`), **Go**. What it can't read: "No date matches “xyz”".

**An event in the grid.** Radius 4, padding 4 5 0 8, a 3 px bar at the left in the calendar's colour, the fill of `eventTint`; the calendar's shape
and the title (12/500 `text`), then time and place (12 `textSoft`), each cut at its end.
- **The colour is the calendar's, never the category's.** The six shapes are square, diamond, triangle, ring, hexagon, cross; the seventh calendar
  begins again with another colour. A category is a dot and its name, in the quick look, the event's window and the form.
- **How the time is meant is said by form:**

  | | In the grid | A screen reader hears first |
  | --- | --- | --- |
  | busy | filled | – |
  | maybe, or marked tentative | stripes at 135° | "Maybe." |
  | not answered yet | no fill, 1 px dashed outline in the calendar's colour, no bar | "Not answered." |
  | free | no fill, 1 px outline, the bar | "Free." |
  | working elsewhere (it takes none of the user's time) | as free | "Working elsewhere." |
  | away | filled, sign `away` at the upper right | "Away." |
  | private | filled, lock | "Private." |
  | repeats | a circular arrow at the upper right | "Repeats" at the end |
  | over | `eventTintOver`, words `muted` | "Over." |
  | cancelled | no fill, 1 px outline, the title struck through | "Cancelled." |
  | not saved | filled, `negative` error sign | "Not saved." |
  | waits to be saved | filled, the offline sign | "Waiting to be saved." |
  | kept as a draft | dashed `muted` outline, pencil | "Draft, only on this computer." |

  Declined events are not shown. Hover: the `hover` overlay. Chosen: a 2 px `accent` ring. The signs are 12 px, `muted` unless said otherwise.
- Light and dark differ only in their tokens; the fill is mixed with the theme's own `pane`.

### 3.28 An event: quick look, window, series, reminders (drawn and approved on 2026-12-23, board Cal2Event)

**The quick look**: a click or `Enter` on an event. A floating panel, 360 wide, padding 14 16, beside the event and inside the window, over the grid.
The calendar's shape and the title (18/600), Close; a category as a dot and name; then rows of 14/20 `textSoft` with a 16 px icon, only those that say
something: when ("Today, 10:00–10:15 · in 12 min"), how often, where ("Online, Microsoft Teams"), "Overlaps with Supplier call" (`warning` icon), who
("Priya Raman and 5 people · 3 accepted", "Mara Lindqvist and 4 people · you accepted", "· you said maybe", "· you declined", "You invited 5 people ·
2 accepted"), "You are free then" (`positive`), "Reminder 15 minutes before" ("Reminder when it starts"), and the start of the description. Then what
one can do, the likeliest first:

| Event | Main buttons (32) | The foot, under a line |
| --- | --- | --- |
| an invitation without an answer | **Accept** (primary), Maybe, Decline, Propose a time | Reply · own window, More |
| from 15 minutes before to the end, with a link | **Join** (primary), Copy the link | Mail everyone · own window, More |
| one's own | – | Edit · own window, Delete, More |
| only to read | – | Copy to my calendar · own window |
| somebody else's calendar | – | nothing: "Busy" and "Mara Lindqvist shares only when they are busy." |
| cancelled by the organiser | Remove from calendar | nothing; the title is struck through, "Sam Lee cancelled this meeting at 09:12." |

**"Copy to my calendar"** (as built, 2026-12-26) makes the copy at once in the calendar for new events: "Copied “Christmas Day” to Work · Calendar"
(Undo). It is this one meeting, for the user alone: the title, the time, the place, the words and the link to join come along; the people, the files and
the reminders don't, and nobody hears of it. What is private stays private; where the calendar has no private events it is asked first: "Copy “Lunch” to
Work · Calendar?" with "It isn't private there" (**Copy anyway**, Go back). The button says so beforehand, under the pointer and to a screen reader: "Only for you: its people and
files don't come along." It isn't there where the user has no calendar that takes new events, for a cancelled meeting, or where only "Busy" is known.

"Propose a time" is there only where another time can be proposed (§7), as everywhere. Once the invitation is answered, "Propose a new time" stands under
More with Accept, Maybe and Decline; in its own window and beside the agenda's list or the results it is in the bar, before and after the answer.

Private: "Private: others see only that you are busy". `Esc` or a press elsewhere closes it and gives the focus back to the event.

**A change that stopped** (approved by the owner without a drawing, 2026-12-25) is a notice over the rows: what couldn't be done, "Couldn't save
“Design review”.", "Couldn't move “Design review”." or "Couldn't cancel “Design review”. It is still in the calendar.", then why, then the buttons.

| Why | Words | Buttons |
| --- | --- | --- |
| Changed elsewhere | "Somebody else changed it meanwhile." | "Take that over", "Keep mine" |
| The server may write to the others | "The server may tell the others." | "Save and tell them", for a deletion "Cancel and tell them", for an answer "Send my answer"; "Discard" |
| It would lose something | "Something of it would be lost." | "Go on", "Discard" |
| A proposed time went by meanwhile | "The time you proposed is over by now." The toast has no "Try again" either | "Discard" |
| No answer whether it was done | "Nobody can say whether it was saved."; for a deletion only "Nobody can say whether “Design review” was cancelled." | "Try again", "Discard" |
| Only the whole series can be changed | "It would be a change of the whole series." | "Go on", "Discard" |
| Called-off meetings | "Meetings that were called off would come back." | "Discard" |
| The series was moved | "The series was moved, and it isn't clear which meeting was meant." | "Discard" |
| The server didn't take it | the reason, as in its toast (§3.30) | "Try again", "Discard" |
| The server didn't take an answer, and would tell the organiser twice by another try (2026-12-25) | "Your answer goes out by mail." | "Discard" |

**An event in its own window**: double click, `Ctrl+O` or its button. A window like a message's (900 × 680, §3.26). A 48 px toolbar: Edit, Mail
everyone, Cancel the meeting; at the right Categories and More. Left (`pane`, padding 22 28): the title 22/600, the rows as above ("Every second
Tuesday until 30 March 2027"), Join and Copy the link, the description 15/24, files as cards (§3.1). Right (320, `window`): "You invited 5 people · 2
accepted", a row of 32 for each with a 28 px avatar and the answer (icon and word; "· optional" after the name), what they wrote under it in quotes,
"Remind those who haven't answered" (secondary); under a line Calendar, Shows as, Reminder, Category.
(2026-12-25, how it behaves:) every event has one window, which comes to the front when it is opened again. It stays after an answer or a change, and its
questions and "Move to a calendar…" open in it. It closes when the user took its event away; when somebody else did, it says "This meeting isn't in your
calendar any more." "Remind those who haven't answered" opens a mail to them, which the user writes and sends; it is there in one's own meeting until that
is over. More than 100 people, and those who can't be read, are counted in the last row ("23 more"). A reminder that comes only from the calendar's own
setting has no row. `Delete` works here too; a meeting with people is called off with its button only.

**A series asks once, at the act**: Edit, Delete and a drop open the same menu (320; 340 after a drag) at the button: "Which ones do you want to
change?" (after a drag "Move which ones to 11:00?"), then in rows of 44 **"Only this one"** (marked first; "Tuesday 15 December"), "This one and all
later ones" ("From 15 December on; the earlier ones stay") and "The whole series" ("Every second Tuesday since 6 October"); after a drag also "Leave
it where it was" (`Esc`).

**Series my-mail can't show in full** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24).
- **Very many meetings** (more than 5,000 in the time that is kept here): my-mail shows them up to a day. In the quick look and in the event's window
  under how it repeats, with the info sign: "This repeats very often. my-mail shows it only up to Tue 9 March." When days after that are on screen,
  also a bar under the view bar, like the one for signing in: "“Backup check” isn't shown after Tue 9 March, because it repeats very often." with
  "Show event"; several: "3 series aren't shown in full, because they repeat very often." with "Show which", a menu of their titles.
  Where a server's series has more changed meetings than my-mail keeps (1,000), only some between two days are missing, and no day is named
  (2026-12-25): "This repeats very often. my-mail doesn't show all of it.", and the bar, while such a day is on screen, "“Backup check” isn't shown in
  full, because it repeats very often." "Show event" and a line of the menu open the series in its window.
- **Only the first day is known**: my-mail can't work out how it repeats. In place of how it repeats, with the `warning` sign: "This repeats in a way
  my-mail can't work out. Only the first day is shown, and there are no reminders for the others." In the grid it has the sign for repeating. *Heard
  as*: "Repeats, only the first day is known." In the form the row Repeat says "Stays as it is" (`muted`) and can't be changed; the question which
  ones are meant offers only "The whole series".

**Another time proposed** (over the event, in its window and in the mail; a card, padding 14 16): "Priya Raman proposes another time", "Wednesday 16
December, 10:30–11:30", "instead of Today, 13:00–14:00", "You and 3 others are free then", "Moving it tells all 5 people.", **Move it** (primary),
Keep the time.

**Reminders** come while my-mail runs, or at its next start.
- *The notification*, drawn by the system: "Platform stand-up", "10:00–10:15 · in 15 min · Online", with Join (only with a link), "Snooze 5 min" and
  Open.
- *In the window* the next-meeting card turns into the reminder: 1 px `accent` outline, "Starts in 15 min" (12/500 `text`) and "Today", title, time,
  **Join** (primary, 30), **Snooze** with a menu (208: "5 minutes 09:50", "10 minutes 09:55", "When it starts 10:00"), and Done (a check, 30). It is
  announced once, politely.
  **How far it is** (approved without a drawing, 2026-12-25): for whole days "Starts tomorrow", "Today", "Starts on Thursday" (a week on with its date).
  An event with a time that begins in more than an hour: "Starts at 15:00", "Starts tomorrow at 10:00", "Starts on Thursday at 10:00". A screen reader hears
  "Opens the event in the calendar" of the card. An event on another day has the day in its line: "Tomorrow 10:00–10:15". Once it began it says what the card says: "Now · ends in 9 min".
- *After a start* there is one list (372, floating at the lower left, never several notifications): "3 reminders came while my-mail was closed"
  (16/600), a row for each with shape, title and time ("Now, until 10:15", "All day, until Friday"), Join where it is time, "Show the day" and **Got
  it**. What is over is left out. One alone: "1 reminder came while my-mail was closed" (approved without a drawing, 2026-12-25).
- *Where notifications don't show everything*, with "Sender only" too, a reminder says "An event starts in 15 minutes", "An event has started" or
  "Reminder of an event", each with "Open my-mail to see it" (approved without a drawing, 2026-12-25).
- *More than three within a minute* (after a sleep, or many birthdays at nine; approved without a drawing, 2026-12-25): the three that begin soonest
  have a notification each, and all others together one: "5 more reminders", "1 more reminder", with Open. It says the same whatever notifications
  show. Open, or a click on it, brings the window to the front with the list of them: the one of a start, with the notification's words as its title,
  Join, "Show the day" and **Got it**. If the list of a start is still there, it comes back after that.
- *Join without a link my-mail knows*, a toast (`negative`): "This meeting has no link that my-mail knows. Open the event to see its text." (approved
  without a drawing, 2026-12-25).
- **Hidden calendars** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24): one's own reminds also while it is
  hidden, as hiding only clears the view. A colleague's calendar or one that is subscribed to never reminds, hidden or not.
- At Microsoft snoozing and dismissing hold on every device; elsewhere on this computer.

### 3.29 Creating and changing events (drawn and approved on 2026-12-23, board Cal3Editing)

**Quick**: a click on free time (half an hour), a drag over it, `Enter`, or typing there. The new event stands in the grid as "(No title)" and beside
it a panel (340, padding 14 16): the title ("Add a title", 40 high, 15), when, the calendar ("Work · Calendar" with a menu), **Save** (32, primary),
"More options", the hint "Enter". `Enter` saves. Days and times are read wherever they stand in the title and shown in words before saving: "Lunch
with Sam fri 12:30-13:15" gives "Friday 18 December, 12:30–13:15", and the title will be "Lunch with Sam". Names never become invitations. `Esc`
throws it away when nothing was typed, otherwise with Undo.

**The form** ("More options", `Ctrl+Shift+Q`, Edit): a window like the writing window, 1040 × 760, its title the event's ("New event" while it has
none).
- *Action bar* (52): **Send** when people are invited, otherwise **Save** (36, primary; hint "Ctrl Enter"), Attach, **Private** (a toggle with a
  lock); at the right "Kept on this computer until you send it" (12 `muted`) and Discard. In "Send changes to 5 people" whoever is taken out counts
  too; where only a room is told it is **Send**. While it leaves, "Sending…" or "Saving…" stands beside Discard, which is off.
- *Rows* (44, label 64 wide 13 `muted`): **Calendar**; **Title** (15/600); **People** (chips as in §3.2, groups too, "Optional" at the right reveals a
  second row); **When**: date (field with the month), start and end with their menus of half hours, the length ("1 h" `muted`), below them the check
  box All day, the repeat ("Doesn't repeat") and the time zone ("Berlin time (UTC+1)"); **Where**: typed, with the rooms used before suggested, "Free
  then" (`positive`) when the account can ask, and at the right the switch "Teams meeting" (the kind the calendar has); **Shows as** (Busy),
  **Reminder** (15 minutes before), **Category**. Then the formatting bar without pictures and the text (15/24, padding 18 24).
- **"When everybody can"** (340, `pane`, `border` on its left): three suggested times as rows of 44 ("Wed 16 December, 11:00–12:00", "All free · Sam
  Lee isn't known", "Lena Fischer is away"), the chosen one in `selection` with an accent outline; then the day with "Previous day" and "Next day" and
  a column for each person (28 px initials over it, hours of 40; the initials are one `Tab` stop, "Whose column is whose", where
  `Left`, `Right`, `Home` and `End` go from person to person and the tooltip says the name, 2026-12-26). my-mail works the suggestions out of the free times itself, inside the working
  hours, times that suit everybody first. The event's own time lies over all columns as a frame of 2 px `accent` with its time in it; click or drag
  there changes it. In the columns: filled = Busy, stripes = Maybe, an outlined block with the sign = Away, "?" on `window` = not known (another
  organisation, or a service that doesn't say), nothing = free. Free time is never coloured. Without people the panel has one's own day; so too where
  the account can't ask, with "Personal can't show when others are free. This is your own day."
- **It warns and lets one go on**, under When: "Overlaps with Supplier call, 13:30–14:00", "Jonas Weber is busy until 14:30" (`warning` icons),
  "Mara Lindqvist may be busy until 16:00", "Outside your working hours" (`muted`). Until another day it has the day too: "Jonas Weber is busy until
  Friday, 09:00", a week on and later its date, "until Fri 25 December, 09:00". Each person has a line. In "When everybody can" up to two are named, more
  are counted: "Jonas Weber is busy until 14:30, Lena Fischer is away and 2 more can't", "3 aren't known". Those who only may be busy are counted by
  themselves: "Mara Lindqvist may be busy until 16:00, Priya Raman may be busy until 12:00 and 2 more may be busy" (approved without a drawing,
  2026-12-25). The chosen room says it at Where, in the place
  of "Free then": "Taken until 14:30" (`warning`), and then not under When as well. *Heard*, for a person's day: "Jonas Weber: busy 13:00 to 14:30, away
  all day.", "Jonas Weber: free.", "Sam Lee: not known."; for the event's time: "11:00 to 12:00: three free, one busy, one maybe, one not known."
  (approved without a drawing, 2026-12-25). Only these stop Send: "The end is before the start." and "Give the event a calendar." (`negative`; the focus
  goes there).
- **Changed elsewhere meanwhile**: a notice over the rows, "This meeting was also changed in Outlook, at 09:41: it is in Room 2 now." with "Take that
  over" and "Keep mine". Never overwritten in silence. Which program it was changed in isn't always known; then the sentence goes without it. Seen on
  another day it has the day in place of the time.
- **What stops or loses something else is said there too** (approved by the owner without a drawing, 2026-12-25), one notice at a time, in this order:

| When | Words | Buttons |
| --- | --- | --- |
| The event was called off or deleted while it was written to | "This event is gone. Somebody deleted it meanwhile." | "Save as a new event", "Discard" |
| "Save as a new event", when it had guests or was one meeting of a series | "This makes a new event. Everybody in it gets a new invitation." (without guests only the first sentence) | "Go on", "Go back" |
| Changed elsewhere, as above. What is different is said when all of it can be; another day only as "changed" | "…, at 09:41: it is at 14:00–15:00 now.", on another day "…: it is on Thursday 17 December, 14:00–15:00 now." (whole days: "Thursday 17 December, all day"), "…: it is called “Offsite in Bergen” now.", "…: its people are others now.", several: "…: its time, place and text are others now."; seen on another day: "This meeting was also changed, on 14 December: it is in Room 2 now." | "Take that over", "Keep mine" |
| The rest of the event can't be read from the server now; Save is off | "my-mail couldn't read all of this event yet, so nothing can be saved. It tries again by itself." | |
| Opened again after it was closed | "Your changes from 09:41 aren't sent yet."; from another day "from 14 December" | "Go on", "Discard" |
| The text has pictures, which my-mail doesn't write | "The pictures in this text would be lost when you change it." | |

- **What the calendar can't keep** stands under When: "Events in this calendar can't be private. Everybody who sees the calendar would see it."
  (`negative`; it stops Save, and the focus goes to the calendar), "This calendar can't keep the category.", "This calendar can't keep how the event
  shows you to others.", "This calendar has no online meetings.", several in one line: "This calendar can't keep the category, how it shows you to
  others and the online meeting." (`warning` icon; it is left out; approved without a drawing, 2026-12-25).
- **People who can't be read** (approved without a drawing, 2026-12-25): under People, 13 `muted`, "2 people in this meeting can't be shown here, so
  its people can't be changed."
- **In a toast** (`negative`; approved without a drawing, 2026-12-25): "The text is too long for an event. Make it shorter, or attach it as a file.",
  said as soon as it is too long (the text stays in the editor and nothing is sent until it is shorter),
  and when the window can't open at all "Couldn't open “Offsite”."; for one without a title "Couldn't open this event."
- **Beside Discard**, when what is typed can't be written to this computer: "Couldn't save" (`negative`), as for drafts of mail.
- **Closing** keeps what was written, on this computer only, and asks nothing: the event stands in the grid as a draft, and a toast says "Not sent
  yet. Kept as a draft." (Open). A calendar at Microsoft sends invitations the moment a meeting with people is saved there, so a draft can live only
  here. Opened again: "Your changes from 09:41 aren't sent yet." (Go on, Discard). A press on the draft in the grid opens it; its menu has Edit and
  Delete, and `Delete` throws it away with Undo, as Discard does.
- Files are attached before anybody is invited: at Microsoft people get them only with a later update. They are the cards of the writing window (§3.2), under
  the text, and Send and Close wait for them as there: "Will send when photos.zip is attached", with the clock, beside Discard. Attach is there only in
  calendars that can keep files, which are one's own at Microsoft.

**Repeat** (menu, 300): "Doesn't repeat" · "Every day", "Every weekday", "Every week on Wednesday", "Every month on the 16th", "Every year on 16
December" · "Something else…", which opens a panel (364): "Every 2 weeks", "On" with the seven days as toggles, "Until" a day ("Never ends", "After 10
times"), what it means in a sentence ("Every second Wednesday, 8 times, until 31 March 2027"), "Doesn't repeat" and **Done**.

**Dragging** moves an event, its lower edge resizes it, in steps of 15 minutes, 5 with `Shift`. The old place stays visible (`draggedOpacity`), the
new one has a 2 px `accent` ring, and a label beside the pointer says "Thu 17 December, **11:00–12:30**". `Esc` puts it back. In the month a drag
keeps the time; onto a calendar in the left pane it moves the event there. Every drag has its keys (§4.4). **Somebody else's meeting** can't be moved:
dropping it opens "Propose a new time" (§3.13) with the time already chosen, where it can be proposed; where not, it goes back and a toast says
"This is Priya Raman's meeting. Only they can change its time." (`negative`; approved without a drawing, 2026-12-25). Its reminder, category, privacy and "shows as"
are one's own and can be changed.

**With the keys, past the days that are shown**, the view goes along (2026-12-25): nothing is put down where nobody sees it. From a work week to its
weekend it becomes the whole week. Where the event is, and what it overlaps, is said when that day is there. `Enter` leaves the view there with the
event chosen; `Esc`, or "Go back" at a question, returns to the days and the view it was taken in.

**A new event that is closed before it is saved**: `Esc` or a press elsewhere takes the small panel away, and if something was typed a toast says
"Discarded “Lunch with Sam”" (Undo), which brings the panel back with the words, the time and the calendar. Closed while it was being saved, it says
so only when nothing came of it; with a reason it is "Couldn't save “Lunch with Sam”." and **Try again**, which brings the panel back too.

**Telling people** waits for the Undo send time (§3.8), as mail does: "Sending “Release retrospective” to 4 people in 10 s", "Telling 5 people about
the new time in 10 s" (with "Add a message"), "Telling 5 people about the change in 10 s" for anything else, "Cancelling “Design review”: 5 people are told in 10 s", "Declined “Q1 planning”. Priya Raman is told in
10 s", each with Undo. **Add a message** stands before Undo and opens a new mail to everybody who is told, with the meeting's title as its subject; the
toast goes on counting without that button, and Undo stays (as built, 2026-12-26: no server takes words along with another time). With Undo send off it goes at once and there is no Undo. Without people: "Moved “Focus time” to Thu 17 December, 14:00",
"Deleted “Pick up the car”", "Saved “Lunch with Sam” for Fri 18 December, 12:30" (Undo). An event that is deleted while nobody was told of it yet goes to no
server at all: there is no invitation and no cancellation. An invitation whose fate is not known is never sent again by
itself: the calendar is asked first, then "my-mail isn't sure the invitation “Offsite” was sent." (Show). When Undo comes as the change is leaving:
"Too late to take that back: “Design review” is saved.", "… “Design review” is cancelled.", "… your answer to “Design review” is sent." (approved without a drawing, 2026-12-25).

**Cancelling a meeting with people is the one question**, because one may want to add something: a dialog (378, radius 12, padding 20) "Cancel “Design
review”?", "5 people are told, and it leaves their calendars.", "Message (optional)", then **Cancel the meeting** (`negative` words) and **Keep it**.
The focus is in the message; `Esc` keeps the meeting. `Delete` declines somebody else's meeting and deletes one's own without people, both with Undo.

**A server that doesn't say who sends the invitations** (CalDAV; accepted by the owner without a drawing, 2026-12-23). Some servers write to people as
soon as a meeting is saved, some never do, and a few don't say. my-mail asks such a server once more; if it still doesn't say, a dialog (480, padding
20 22) comes at Send, at a drop, on cancelling and on answering. Events without other people never ask.
- **Words**: "Who should tell the others?" (16/600), "This server doesn't say who sends the invitations: it or my-mail." Then two choice cards as in
  §3.41, **neither of them chosen**:

| At | The first card | The second card |
| --- | --- | --- |
| a new meeting, a change | "Invite by mail from my-mail" · "4 people get a mail from alex@example.net." (for a change "Tell them by mail from my-mail") | "Save without telling anybody" · "It is only in your calendar. You can still invite them later." (for a change "Save without telling anybody" · "The others keep the old time until you tell them.") |
| cancelling | "Tell them by mail from my-mail" · "4 people get a mail that it is cancelled." | "Cancel without telling anybody" · "It stays in the others' calendars." |
| one's answer to an invitation | "Answer by mail from my-mail" · "Priya Raman gets your answer." | "Save my answer without telling anybody" · "Priya Raman doesn't hear of it." |

- **What can't be promised is said**, 13 `muted` under the cards, where people are in the meeting already and the server wasn't told to leave them
  alone: "If the server writes to people by itself, they may hear of this from it as well." A new meeting is saved so that the server leaves its
  people alone, then and later; there, and at every later change to it, the line is missing.
- **"Always do this for Club"**, a check box, off. It holds for this account and can be changed on its page (§3.35, "Invitations").
- **Continue** (primary, disabled until a card is chosen; until then "Choose one first" stands over the buttons, 13 `muted`, and its
  room stays, so that nothing moves) and "Go back", which returns to the form, or puts a
  dragged event back.
- **Afterwards** as always: "Sending “Release retrospective” to 4 people in 10 s", or "Saved “Release retrospective”. my-mail told nobody." with Undo,
  also when the choice was remembered.
- **Chosen is whether people are told; who does it is found out again each time**, also when the choice was remembered. When the server says later
  that it invites by itself:
  - *"By mail"*: the server tells the people of new meetings and of those it holds, and no mail goes out beside it. **Meetings my-mail has already
    invited to by mail stay by mail**, as the server was told to leave their people alone. Only when somebody is added to one does the server take it
    over, and tells everybody in it.
  - *"Without telling anybody"*: new meetings, and those saved that way before, stay silent. **A change to a meeting the server holds isn't made**,
    because the server may tell people of it. A question comes instead (378, like the one before cancelling): "The server may tell the others", "This
    server now says that it writes to people itself, and it has this meeting already. If the change is saved, the others may hear of it. Nothing was
    changed yet." **Save and tell them**, "Go back" (focused; `Esc`). On cancelling the button is **Cancel and tell them**, for an answer **Send my
    answer**, with "If your answer is saved, Priya Raman may hear of it." The Undo time follows as always, and the remembered choice stays. One's own
    reminder, category and "shows as" are saved without a question, and an invitation can be deleted silently.
- **Keys**: the focus starts on the first card without choosing it; `Up` and `Down` move, `Space` chooses, `Enter` chooses too and never goes on by
  itself; `Ctrl+Enter` is Continue once a card is chosen; `Esc` goes back. *Heard as*: title and sentence, then "Invite by mail from my-mail. 4 people
  get a mail from alex@example.net. Not chosen, 1 of 2."
- **Below 740** it keeps 12 at each side; the cards stand below each other there as here.

**The mails others get** (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small3), where my-mail tells them and not the server. Plain text
beside the invitation itself, always English, clear without my-mail and without its name, no signature. First who did what, then a note or message in
quotes, then the title and the lines "When: Thursday 17 December 2026, 14:00–15:00 (Berlin time, UTC+1)" and "Where: Room 4" (not in answers).

| Mail | Subject | Text |
| --- | --- | --- |
| An answer | "Accepted: Q1 planning", "Maybe: …", "Declined: …" | "Lena Fischer accepted.", "Lena Fischer said maybe.", "Lena Fischer declined." |
| With another time | "Maybe: …" or "Declined: …" | "Lena Fischer said maybe and proposes another time:" ("declined and proposes…"), the time, then the title and "Now: " with the present one |
| An invitation | "Invitation: Q1 planning" | "Alex Morgan invites you to a meeting." · the description as it was written · "You can answer in your mail program, or simply reply to this mail." |
| A reminder to answer | "Reminder: Q1 planning" | "Alex Morgan is waiting for your answer." · as an invitation |
| A change of the time | "Changed: Q1 planning" | "Alex Morgan changed this meeting. The time is new, so please answer again." · under "When" the line "Before: Thursday 17 December 2026, 14:00–15:00" · the last sentence of an invitation |
| Another change | "Changed: Q1 planning" | "Alex Morgan changed this meeting. The time is the same, so you don't need to answer again." · "Before: Room 4" under what changed |
| Called off | "Cancelled: Q1 planning" | "Alex Morgan cancelled this meeting."; one day of a series "Alex Morgan cancelled this meeting on one day. The other days stay." |
| Somebody uninvited, to them alone | "No longer invited: Q1 planning" | "Alex Morgan took you off the guest list of this meeting. You don't need to come." |
| "Keep the time", to the one who proposed | "Time stays: Q1 planning" | "Alex Morgan keeps the time of this meeting and doesn't take the one you proposed." |

**Saved, but nobody knows whether the others were told** (`Told::Unknown`, CalDAV; 2026-12-23, not drawn, approved by the owner, 2026-12-24, built
from approved parts). The answer to the saving was lost, and what the server has doesn't show whether it wrote to people. The meeting is saved;
my-mail sends nothing more by itself, because they could be told twice.
- **At once** the toast "my-mail isn't sure the invitation “Offsite” was sent." with **Show** (for a change "…the change to “Offsite” was sent.", for
  an answer "…your answer to “Offsite” was sent.", for a cancellation "…the cancellation of “Offsite” was sent."). The event keeps the `warning` sign until the user decides, also after a restart.
- **Show** opens the event in its own window. A notice stands over its rows (§2.16, `warning` icon): **"Were the others told?"** "“Offsite” is saved,
  but the server's answer was lost. It may have told the 4 people already, or not. If one of them has answered, it has." (the last sentence only for a
  new invitation; answers to an earlier one prove nothing) The answers stand at the right as always. For an answer of one's own: "Your answer is
  saved, but the server's answer was lost. Priya Raman may have it already, or not." The quick look has the same notice.
- **Two choices**, both secondary, because neither is surely right:

| Button | What it leads to |
| --- | --- |
| "Send it by mail" (tooltip and description: "They may get it twice.") | a mail from my-mail to everybody in it, after the Undo send time: "Sending “Offsite” to 4 people in 10 s" (Undo, which brings the notice back) |
| "Leave it" (tooltip and description: "If the server didn't tell them, they don't know.") | nothing is sent; the notice and the sign go. "Mail everyone" stays in the event's toolbar |

- When nobody is in the meeting any more, because all were uninvited, the notice says "It may have told them already, or not."
- **When the mail can't be written or stored**, nothing goes and the notice stays: the error toast "Couldn't write the mail about “Offsite”." with
  **Try again**. It doesn't say that nobody was told, as the server may have done it.
- The choice is for this one time and is never remembered. Closing the window decides nothing.
- **Keys**: `Tab` reaches the two buttons before the rows; no key of their own. *Heard as*: the toast politely, the notice when the window opens, and
  the event in the grid as "Not sure the others were told. Offsite. …", its state first.
- **Below 740** the buttons stand under the words.

**Saved, and certainly somebody was not told** (not drawn, approved by the owner, 2026-12-25). A toast says it once, without a button; nothing is left to
decide. Two of these are one toast, one sentence after the other.

| When | Toast |
| --- | --- |
| Some guests have no mail address, and my-mail tells the guests; the others get their mail | "2 people have no mail address and weren't told."; one: "1 person has no mail address and wasn't told." Rooms are not counted. |
| The server says whom it couldn't tell, and my-mail couldn't write to them either | "2 people couldn't be told of “Offsite”."; one: "1 person couldn't be told of “Offsite”." |
| The mails to everybody couldn't be written | "Saved “Offsite”. my-mail told nobody."; for a meeting that was called off "Cancelled “Offsite”. my-mail told nobody." |

**Saved, and its files may be others** (not drawn, 2026-12-25). A file the user took out could not go, or the guests could not be told of the files:
"Saved “Offsite”, but its files may not be as you wanted." with **Show**, which leads to the event, where its files are listed. Once, as above, and in one toast with what
stands there. This is so also when a file was taken out for the whole series that only the one meeting has, and when a file of a new event was refused after somebody
had changed the event elsewhere: then it stays, and where it has guests "my-mail isn't sure the invitation “Offsite” was sent." comes first. When it was a guest who was refused, that sentence
stands alone, as its files are there; not when somebody else changed the event itself.

**Somebody who is marked "Always encrypt" was not told** (approved by the owner without a drawing, 2026-12-25; the rule is in §3.40). The mails my-mail
writes to guests by itself go to everybody else. A toast names who got none, and why. It is said in turn (§3.8) for each event,
and comes again at each start until the user has decided; the event itself has no sign in the calendar.

| When | Toast |
| --- | --- |
| A new event, a change | "Mateo Silva wasn't told of “Offsite”. You always encrypt to them, and mails about meetings can't be encrypted." · **Send anyway** |
| It was called off | "Mateo Silva wasn't told that “Offsite” is cancelled. …" |
| One's own answer | "Priya Raman wasn't told of your answer to “Offsite”. …" |
| Several | "Mateo Silva and Lena Fischer weren't told of “Offsite”. …"; more than three "Mateo Silva, Lena Fischer and 2 more weren't told of …" |
| my-mail can't find out whether they are marked | "… my-mail can't find out whether you always encrypt to them, and mails about meetings can't be encrypted." |

- **In the event's window** and its other places the same sentence is a notice with "Send anyway" and "Leave it", which sends nothing and ends it. Whether the
  others were told (above) is asked first.
- "Send anyway" asks nothing more: the sentence beside it named the people. The mails have the time for Undo, which brings the notice back.
- Several changes of one event are one notice.

**"The whole series" at Microsoft** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24). When the time of a series
or how it repeats is changed, Microsoft puts back every meeting that differs from the others. So my-mail counts them and asks first, in the dialog of
"This one and all later ones" below, also when that was chosen from the first meeting on, which changes the whole series. When none differs, or only
the title, the place or the words are changed, nothing is asked. Google and CalDAV servers keep what differs, so they never ask.
On a CalDAV server a meeting that differs takes on what is changed for the whole series, or for this one and all later ones, where it had nothing of its
own: a meeting that was only moved keeps its time and gets the new title, and nobody who was taken out stays invited to it. Nothing is lost by that, so
nothing is said.
- **Words**: "Change the whole series?" (16/600) · "When the time of a series or how it repeats changes, Microsoft sets all its meetings back to the
  same. This goes:" · the lines · **Change them**, **Go back**.
- **The lines**, in the form of those below:

| Icon | Title | Words |
| --- | --- | --- |
| pencil | "3 meetings lose what is different in them"; one: "1 meeting loses what is different in it" | a row for each day, as below; past days count too and stand last, `muted` |
| `warning` | "2 called-off meetings may come back"; one: "1 called-off meeting may come back" | "Tue 12 January and Tue 26 January. The people in them could be invited again." Only until a live run shows what Microsoft does; if they never come back, the line goes |

- *How many can't be found out* (offline, or Microsoft doesn't answer): nothing is changed, and the form stays open with "my-mail can't see yet which
  meetings differ, so nothing was changed. Try again when you're online."

**"This one and all later ones"** ends the series and starts another, at every provider. **Something can be lost by that**, and then a question comes
first (drawn and approved on 2026-12-23, board Last1Questions, there for Google; the same dialog at every provider since the model was settled that
day), after Save, Send or a drop. **With nothing lost nothing is asked**; nor from the first meeting on, which changes the whole series (at Microsoft
that has the question above), nor when all later ones are deleted, which only ends it. A dialog (480, radius 12, padding 20 22): "Change this one and
all later ones?" (16/600), "Google can't do this inside one series. my-mail ends the old one before Tuesday 15 December and starts a new one that day.
This doesn't come along:" (14/21 `textSoft`), with the provider's name in place of Google ("Microsoft", "iCloud"; "This server" where it has none),
then a line for each thing that goes, only where there is some, in this order. A line has a `border` above it, padding 10 0, an icon (16 `muted`), a
title 14/500 and words 13/19 `textSoft`:

| Icon | Title | Words |
| --- | --- | --- |
| pencil | "3 later meetings lose what is different in them" | a row for each day (13, the day 122 wide, what goes in `muted`): "Tue 29 December" "other time, other place"; "Tue 12 January" "its own description, Paul Novak invited, 2 answers to this day only"; "Tue 26 January" "another way to join, and something else" |
| people | "4 people are asked again" | "Their answers go: 3 had said yes, 1 maybe."; when somebody wrote words or brings guests, a row for each person instead: avatar 24, name, answer, "“I'll be five minutes late”", "brings 2 more" |
| video | "There is a new Meet link" ("Teams link") | "The old link and phone numbers don't lead to the later meetings."; at Microsoft also "Its chat and notes stay with the old one." |
| `warning` | "The later meetings have no way to join" | "The link and the phone number are from Zoom, and my-mail can't make new ones there. Go back to type a link under Where." with the service's own name |
| attachment | "2 files don't come along" | "agenda.pdf and budget.xlsx stay with the old series. Attach them to the new one if they are needed." |
| info | "Something my-mail doesn't know goes too" | "1 reminder of an unknown kind, 1 unknown field", under it Google's names for them (12 `mono`, `muted`) |

Which lines can come where:

| | Microsoft | Google | CalDAV |
| --- | --- | --- | --- |
| Later meetings that differ | yes | yes | no, they come along |
| People asked again | yes | yes | yes |
| A new link, or none | yes | yes | no, the link is text and comes along |
| Files | yes | no, they come along | no, they come along |
| Something unknown | no | yes | no |

**Called-off meetings** stay called off everywhere, so there is no line for them. At Microsoft my-mail has to call them off again in the new series.
**Where that can't be done, the change isn't made**, and a dialog (378, like the one before cancelling) takes the place of the question: "This can't
be changed from here on", "2 later meetings were called off: Tue 12 January and Tue 26 January. At Microsoft they would come back in a new series, so
nothing was changed.", "You can change only this one. Or open the first meeting after Tue 26 January and change it with all later ones." **Go back**
(focused; `Esc`), with the change still in the form, and "Change only this one", Only what is possible is advised: a change to how the series repeats
has no "only this one", and there may be no meeting after the last called-off day. With neither: "You can end this series and make a new one." More
than three days are "5 later meetings were called off, the last on Tue 26 January." A screen reader hears title and words, then the focused button.

Lists show three rows and "Show all 14"; a long dialog scrolls and its buttons stay. **Change them** (primary, 32) has the focus, because the Undo
time still follows; **Go back** and `Esc` return to the form with the change in it. If somebody changed the series meanwhile, nothing is done and the
question comes again, with a notice on top: "This series was changed meanwhile, so nothing was done yet. This is how it is now." For one meeting:
"This meeting was changed meanwhile, so nothing was done yet. This is how it is now." Where a series can't be cut at all: "This series can't be changed
from one meeting on. Change only this one, or the whole series." (both approved without a drawing, 2026-12-25).

*Afterwards*, what is said depends on what can be proved. This was drawn for Google, which has no condition for both series together. At Microsoft and
on CalDAV servers a change made meanwhile is looked for before the old series ends; there these words come only where the same is true:
- nothing else was changed: no word;
- it can't be told: a toast without a sign, 10 s, "“Design review” has a new series from 15 December. A change that somebody made in the same moment
  may be missing." with "Look them over", which shows the later meetings. Until a live run shows what Google lists after a cut, there this comes in
  the usual case too;
- something was changed: a bar under the view bar (44, `pane`, `border` below, `warning` icon), "“Design review” was changed by somebody else while
  the series was split.", "Show what", Dismiss. It stays until it was read or dismissed. "Show what" opens a dialog (480) "Changed while the series
  was split", "The new series starts on Tuesday 15 December. It doesn't have this:", with lines as above, each only where there is some: "The old
  series has a new title and another place" ("“Design review, long” · Room 7"); "2 meetings were called off, but are in the new series" (their days,
  "Cancel them there…", the question about cancelling below); "1 meeting is gone, perhaps called off" ("Tue 9 February. It is in the new series."); "1
  meeting was changed or answered on its own" ("Tue 23 February. In the new series it is like the others."); "Lena Fischer and Sam Lee answered
  meanwhile" ("They are asked again."). At the end, 13 `muted`: "There may be more: look over the later meetings." (only where that is so) "my-mail
  changes none of this by itself, because people would be told." **Show the new series** (primary), Got it.

**Earlier meetings changed by the server** (`put_back`, `came_back`; Microsoft; 2026-12-23, not drawn, approved by the owner, 2026-12-24, built from
the bar and dialog above). When the old series ends, also by deleting all later ones, the server may set back meetings *before* that day. Nobody else
did it, so the bar has words of its own: "“Design review”: Microsoft changed earlier meetings when the series ended." with "Show what" and Dismiss; it
stays until it was read or dismissed. "Show what" opens the dialog (480) "Earlier meetings changed", "Microsoft did this when the old series ended
before Tuesday 15 December. This is in your calendar now:", with these lines, each only where there is some:

| Icon | Title | Words |
| --- | --- | --- |
| `warning` | "1 meeting that was called off is back" | "Tue 17 November. It is in your calendar again, and perhaps in the others'. Microsoft didn't let my-mail call it off. Try it in Outlook." |
| pencil | "1 meeting is like the others again" | "Tue 1 December: its own title and time are gone. Open it to change it again." |

- A press on a day opens that meeting; more than three days as above. At the end, 13 `muted`: "my-mail changes none of this by itself, because people
  would be told." (only with the second line). **Show the old series** (primary, focused), Got it.
- If somebody else changed something in the same moment, there is one bar, the one above, and its dialog has these lines at the end under "Microsoft
  changed earlier meetings too:".
- Days that were called off again without trouble aren't mentioned. *Heard as*: the bar once, politely; each line as one.

*As built, with the words the boards don't show* (2026-12-25, written by the same rules):
- **Several meetings in a line**: what is true of all of them stands once under the title, and the days below it. "2 meetings are gone, perhaps
  called off" "They are in the new series."; "2 meetings were changed or answered on their own" "In the new series they are like the others.", each
  day with what is different in it; "2 meetings that were called off are back" "They are in your calendar again, and perhaps in the others'. Microsoft
  didn't let my-mail call them off. Try it in Outlook."; "2 meetings are like the others again" "Open them to change them again." For what is gone:
  "Its own title and time are gone.", "Its own place is gone.", and where nobody knows what it was "What was different in it is gone."
- **The old series** can also have "a new description", "another time", "another way to repeat", "other people", "another way to join" and "something
  my-mail doesn't know". Where the day is unknown the dialog begins with "The new series doesn't have this:", and the toast says "“Design review” has a
  new series. A change that somebody made in the same moment may be missing."
- **"Cancel it there…"** ("Cancel them there…") stands under its line and leads to the question about cancelling, which names the meeting: "Cancel
  “Design review” on Tue 22 December?" It is only there when every one of the meetings was found in the new series
  for certain: by the time it was planned for, or, where the series goes on at another time of the same day, as the only
  one planned for that day. Another meeting that was moved to the day is never cancelled in its place; a press on the day still shows it.
- **A press on a day** opens its meeting; when nobody finds it any more, the calendar shows that day.
- The dialog waits while another question is open. "Got it", `Esc` and every other way out of it count as read; the bar goes then.

A screen reader hears each line as one: "3 later meetings lose what is different in them. Tuesday 29 December: other time, other place."

**Moving an event to another calendar** (2026-12-23; **approved by the owner without a drawing**, built from the dialog above, the pickers, toasts and
notices). Three ways: a drag onto a calendar in the left pane; "Move to a calendar…" in the event's More and menu (`Ctrl+Shift+V`), with the picker of
§3.12 listing the calendars by account; the row Calendar of an event that is saved already, which acts at once, too. While the form has other changes
that row is off: "Save your other changes first." (As built, 2026-12-26: the question about it is asked in the form's window, which stays open and
follows the event to its new calendar. Until its Undo time is over and it is there, the row rests and says "Still being moved.": it can't be opened, and the keyboard stays on it. A form that is closed meanwhile
stops nothing: the toast with Undo comes, and what has to be asked is asked in the calendar.)
- **Only calendars that can take it** light up or are listed. Somebody else's meeting stays in the calendar it came to, unless its server moves it as
  it is (CalDAV, inside one account).
- **A series goes as a whole**: one meeting of it can't be moved alone. The label beside the pointer says "Move the whole series to **Personal**", for
  a single event "Move to **Personal**".
- my-mail first reads what would come along. The event stays where it is meanwhile, and the status bar says "Checking what comes along…". Offline
  nothing is moved: "You're offline. An event can be moved to another calendar when you're back."
  (The words stand in the status bar while the calendar is shown, and go when the question comes, the move begins or fails; as built, 2026-12-25.)
- Google and CalDAV servers move an event inside one account themselves, and it stays what it is. **Everywhere else, and always at Microsoft, it is
  made anew there and deleted here.**

| The event | What comes |
| --- | --- |
| nobody else in it, nothing lost | no question: "Moved “Focus time” to Personal · Calendar" (Undo); for a series "Moved the series “Focus time” to Personal · Calendar" |
| moved by the server itself, also with guests | no question, the same toast. my-mail asks the server to tell nobody, as nothing changes for the guests (to try at Google) |
| made anew, with guests or with something lost | the question below |

**Undo keeps its promise because nothing was done yet**: the event stands in the new calendar at once, but the first request leaves only when the
toast has gone, or when my-mail quits. Moving it back afterwards would make it anew a second time. Later there is no Undo; it can be moved back like
any event.

*The question* is the dialog above (480): "Move “Design review” to Personal · Calendar?" ("Move the series “Design review” to Personal · Calendar?"),
then "Microsoft can't move an event from one calendar to another. my-mail makes it anew there and deletes it here.", or between two accounts "Personal
is another account. my-mail makes it anew there and deletes it here." With guests the first line is always:

| Icon | Title | Words |
| --- | --- | --- |
| people | "4 people get two mails" | "An invitation to the new meeting, and the cancellation of this one. They are asked again: 3 had said yes, 1 maybe." (the last sentence only when somebody had answered; words and guests as above) |
| people | "2 people only get a cancellation" | "They were invited to single meetings, which don't come along." (its own line, approved without a drawing, 2026-12-25) |

Then "This doesn't come along:" and a line for each thing that goes, only where there is some:

| Icon | Title | Words |
| --- | --- | --- |
| pencil | "3 meetings lose what is different in them" | the days, as above. With guests everything of its own goes, as each would be one more mail to everybody |
| video | "There is a new Meet link" | "The old link and phone numbers don't lead to the new meeting."; from Microsoft also "Its chat and notes stay with the old one." |
| `warning` | "The new meeting has no way to join" | "The link is from Zoom, and my-mail can't make a new one there. Go back to type a link under Where: it comes along." |
| attachment | "2 files are deleted with the old event" | "agenda.pdf and budget.xlsx. Go back to save them first if they are needed." |
| `warning` | "It isn't private there" | "That calendar has no private events. Whoever can see it sees what this is." |
| info | "Some things are different there" | a row for each, as for the days: "Text" "without formatting"; "Categories" "none"; "Reminders" "only the one 15 minutes before" ("none"); "Shows as" "not “Away”; the calendar decides"; "Time" "always Berlin time, not the time where you are"; "Short months" "left out" ("on their last day") |
| info | "Something my-mail doesn't know goes too" | as above |

(As built, 2026-12-25: a server says that something is lost, not always how much. Then the rows say "Reminders" "not all of them", "Shows as" "the
calendar decides", "Time" "in one fixed time zone", "Short months" "left out, or on their last day"; and for what is too long for that calendar "Title"
and "Place" "cut short".)

- **Buttons**: **Move and tell them** (primary; without guests **Move**) and **Go back**, which leaves the event where it was. The main button has the
  focus, because the Undo time follows. With guests and Undo send off there is no Undo, so there **Go back** has it. `Tab` changes between them,
  `Enter` presses, `Esc` goes back.
- **Afterwards**: "Moving “Design review”: 4 people are told in 10 s" (Undo), without guests the toast of the table above.
- **Where a server doesn't say who tells the others**, "Who should tell the others?" (above) comes first, with "Tell them by mail from my-mail" and
  "Save without telling anybody" · "It stays in the others' calendars." After the second choice the first line is "4 people aren't told", "The old
  meeting stays in their calendars, and they don't know of the new one.", and the button is **Move**.
- **Changed by somebody meanwhile**: the question comes again with the notice on top, as above.
- **It can't be moved at all**, an error toast: "“Design review” can't be moved: my-mail couldn't read all of it." or "“Stand-up” can't be moved:
  my-mail can't repeat it the same way there."
- *Heard as*: title and sentence, each line as one, then the focused button. **Below 740** it keeps 12 at each side.

*When the move doesn't end at once.* Making it anew takes several steps, and the old event is deleted last: it can be in both calendars for a while,
never in none.

| What happened | What shows |
| --- | --- |
| **half-way**: a connection or a server failed. my-mail goes on by itself, also after a restart | no toast. The event stands once, in the new calendar, with the sign of what waits, and the status bar says "1 change waiting". The quick look: "Still being moved. Other devices may show it in both calendars. my-mail goes on by itself." Edit and Delete are off until it is done |
| **still not done after a day** | an error toast, "“Design review” may be in both calendars. my-mail couldn't finish moving it yet." (Show). The notice in its window: **"Not moved completely"** "my-mail keeps trying. To end it yourself, delete the one you don't want in the provider's own app." |
| **called-off days would come back** (`WouldComeBack`) | an error toast, "“Stand-up” wasn't moved: 2 called-off meetings would come back." (Show). The notice: **"This series wasn't moved"** "Tue 12 January and Tue 26 January were called off, and Personal · Calendar would bring them back. The series is still in Work · Calendar, as it was." More than three days as above |
| **refused for good** | an error toast, "Couldn't move “Design review”. It is still in Work · Calendar." (Show, Try again). The notice: **"This event wasn't moved"** "Google refused it. It is still in Work · Calendar, as it was. Nothing of it is left in Personal." For the first sentence also "It is too large for that calendar.", "There is no room left in Personal.", "You may not add events there." |
| **changed by somebody during the move** | an error toast, "“Design review” was changed by somebody else, so it wasn't moved." (Show, Try again) |
| **deleted by somebody during the move** | a toast, "“Design review” was deleted by somebody else. There was nothing to move." |
| **moved, but not quite as agreed** | a toast, "“Stand-up” was moved, but something is different there. Look it over." (Open) |

- **With guests** the notice of the third, fourth and fifth row ends with "The 4 people may have got an invitation and its cancellation. This meeting
  still takes place." and has **Mail everyone** beside **Got it**: they can have been invited before it stopped, and the answer doesn't say so.
- **The notice** (§2.16, `warning` icon) stands over the rows of the event's own window until **Got it**; the event keeps the `warning` sign as long.
  **Try again** begins anew, with the question. Not sure whether they were told: "Were the others told?" above.
- *As built, with the words the table doesn't show* (2026-12-26). **Who should tell the others** is asked first, as what the move comes to depends on
  it. **Not begun yet**, the event says "Still being moved. my-mail goes on by itself." **Refused by one of two providers**, where nobody can say by which:
  "The server refused it." **Changed by somebody**: "Somebody else changed it while it was being moved. It is still in Work · Calendar. Nothing of it is
  left in Personal." **Where nobody knows which days would come back**: "Some of its meetings were called off, and Personal · Calendar would bring them
  back."; a single one "… was called off, and Personal · Calendar would bring it back." **When nobody can say how far it came**: the toast "“Design
  review” may be in both calendars. my-mail couldn't find out how far the move came." (Show, Try again) and the notice **"Not moved completely"**
  "my-mail couldn't find out how far the move came, so it may be in both calendars. Try again, and my-mail goes on from there. To end it yourself,
  delete the one you don't want in the provider's own app."; here Try again goes on with the same move and asks nothing. Show and Open lead to the
  event's own window, where the notice is. After a day the toast says it once, also over a restart; the notice stays until **Got it**,
  which ends the notice, not the move. **When somebody changed the new one while it was being moved**, neither is deleted: the toast "“Design review” is
  in both calendars: somebody changed the new one while it was being moved." (Show, Try again) and the notice **"Not moved completely"** "Somebody
  changed the new one while it was being moved, so my-mail deleted neither, and it is in both calendars. Delete the one you don't want, then try
  again, and my-mail goes on from there." Try again never makes a third one. **Within one account** the calendar that has nothing left is named, not
  the account: "Nothing of it is left in Work · Team." What a search finds says "Still being moved." and "Wasn't moved." too. **When nobody can say whether the later
  meetings are gone**: "Nobody can say whether “Design review” was cancelled." with Try again, never "It is still in the calendar."
- **Keys**: `F6` reaches the toast, Show has the first place in it; in the window `Tab` reaches the notice before the rows. *Heard as*: the toast at
  once, as every error; the event in the grid with its state first: "Still being moved. Design review. …", "Wasn't moved. Design review. …".

**Later meetings that are let go, when guests may already have got mail** (approved without a drawing, 2026-12-24). Said only
when the store knows for certain that an invitation or a cancellation was handed out for this change.

- "This one and all later ones", let go: "The 4 people may have got an invitation for the later meetings, and the old ones may
  have been called off. Nothing has changed in your calendar." **Mail everyone**, **Got it**.
- The same thing wished anew afterwards, before it goes: "The 4 people may get a second invitation." **Go on**, **Go back**.

**A change that later ones need** (2026-12-25, written by the same rules, from the approved confirmation dialog). A change that waits or stopped can
have others behind it that were made on top of it: they can't be sent without it. Letting it go, or taking over what somebody else saved, therefore asks
first when there are such changes, and only then: "Discard “Site visit”?" "1 later change to it goes too, as it needs this one." ("2 later changes to it
go too, as they need this one."), for a calendar "in it" in place of "to it". The button is "Discard both" ("Discard them all"), in red; with "Take over
what somebody else saved?" it is "Take that over". **Go back** has the focus, as nothing brings them back.

**Later changes that can't come along** (2026-12-25, written by the same rules, from the same dialog). "This one and all later ones" stopped, as it would
be a change of the whole series by now, and the later part was changed again since. After "Go on" and "The whole series": "Change the whole series?"
"1 later change can't come along, as it was made to this one and all later ones." ("2 later changes can't come along, as they were made to this one and
all later ones."). **Go on**, in red; **Go back** has the focus and leaves everything as it is. It is asked only when there are such changes, and again
when one more came. A deletion of "this one and all later ones" has none.

### 3.30 The calendar's states (drawn and approved on 2026-12-23, board Cal4States)

The grid is always there; blocks, notices and signs come over it.

| State | What shows |
| --- | --- |
| First load | the grid with static grey blocks (`selectionInactive`); status bar "Getting your calendars… · Work, 2 of 4": the second is on its way; without the numbers until they are known |
| Nothing planned | a line in the all-day row: "Nothing this week. Click a time to add something, or press Enter there." (a month: "Nothing this month. Click a day to add something, or press Enter there."; only the first sentence where no calendar takes new events, and in a narrow month, where a day opens its list); status bar "Nothing this week" ("Nothing this month") in place of today's meetings |
| Offline | everything known is there and can be changed; what waits has the offline sign; "Offline · changes are kept and sync when you're back" and "1 change waiting" |
| Couldn't be saved | the event keeps its red sign; an error toast "Couldn't save “Site visit”. Microsoft didn't answer." with Open and Try again; "1 change not saved" in the status bar. In place of the second sentence also (approved without a drawing, 2026-12-25): "Sign in again in Settings.", "There is no room left for it.", "This calendar can't keep that.", "Others keep changing it.", "my-mail couldn't check it, so it may be there all the same." (it was refused halfway, and the server let my-mail neither look at what is there nor take it back), "You aren't invited by name.", "The server refused it.", "my-mail's copy of an attached file is damaged or gone. Attach the file again." |
| What was decided about a change that stopped came too late (2026-12-25) | a toast: "Too late to take that back: “Site visit” isn't waiting for you any more." after Let it go, "“Site visit” isn't waiting for you any more, so nothing was done." after the other buttons; without a title "Too late to take that back." and "That change isn't waiting for you any more, so nothing was done." |
| What was decided couldn't be stored on this computer (2026-12-25) | an error toast: "Couldn't save “Site visit”." ("Couldn't save that change.") with Try again, which does the same once more |
| Saved, but not quite as wished (2026-12-25) | a toast: "“Offsite” is saved, but the server keeps something about it in another way." with Show; for a calendar "Your calendar is saved, but …" |
| Why something can't be done (2026-12-25) | the reason after "Couldn't save “Site visit”." and its like, one sentence: "It isn't there any more.", "Its calendar isn't there any more.", "Its calendar can only be read.", "It is somebody else's meeting.", "This is somebody else's meeting. Only they can change its time.", "It is an invitation: decline it instead.", "It is the account's main calendar.", "my-mail can't change this one.", "my-mail hasn't read all of it yet. Try again in a moment.", "This calendar can't do that.", "It can't repeat like that. Choose again how it repeats.", "That calendar has no private events.", "One of its files isn't there.", "One of its files is still being copied.", "my-mail's copy of it is damaged or gone. Try again to read it anew.", "A newer my-mail stopped it and knows why." Of calendars: "That calendar isn't there any more.", "That calendar can't do that.", "Changes in this calendar aren't saved online yet. Try again when they are." |
| The calendar's server doesn't answer before the first load (2026-12-25) | the page "Your calendar isn't on this computer yet": "The calendar server of Work doesn't answer.", Try again |
| A calendar can't be brought up to date (2026-12-25) | status bar, while the calendar is shown: "Work needs you to sign in again", "Unlock your system's keyring to update Work", "Work doesn't let my-mail use its calendar: your organisation decides that", "Couldn't update the calendars of Work". The most pressing of mail and calendar is said, of two alike the calendar's |
| A colleague's time that is only known as taken | a double click and `Ctrl+O` show the quick look: there is nothing to fill a window with |
| An account needs sign-in | a bar under the view bar: "Sign in again to keep the calendars of Work up to date. This is as of 08:30." with Sign in; the other accounts go on |
| Offline before the first load | a page: "Your calendar isn't on this computer yet", "It loads when you're back online.", Try again |
| No account has a calendar | a page: "None of your accounts has a calendar", "Mail works as before. A calendar comes with a Microsoft 365, Outlook.com or Google account, or from a CalDAV server.", **Add a calendar account** |
| Only to read | a toast on trying: "Holidays in Germany can only be read." with "Copy to my calendar", which copies it at once and says "Copied “Christmas Day” to Work · Calendar" (Undo) |

**Search** (`Ctrl+E`): the box looks for events while the calendar is shown. The results stand in the agenda's list: "Results for “planning”" and
their number, the filters Calendar and Date, **Coming up** (soonest first), then **Earlier** (latest first), what matched in 600; at the end "Searched
one year back and ahead, in every calendar that is on." The status bar says "Esc goes back to the week".

As built (2026-12-25): at most 200 are shown; then the end says "There are more. Type another word, or choose fewer days." (approved by the owner without
a drawing, 2026-12-25), and the number has a "+". With a filter set, the sentence about the year is not there. Date offers "Today", "Next 7 days", "Next 30
days", "This year" and "Between two dates…", where a year back and ahead can be chosen. "Esc goes back to" names the view behind: the day, the week, the
month or the agenda. Another view, "Today" or a day in the small month ends the search and goes there.

**What an account can't do** isn't shown, and is said only where one would look for it:

| | Microsoft work | Outlook.com | Google (own client) | CalDAV | When it is missing |
| --- | --- | --- | --- | --- | --- |
| Changing (per calendar) | yes | yes | yes | by rights | lock, "Copy to my calendar" |
| When others are free | yes | no | yes | some servers | one's own day and one line |
| A link for an online meeting | said by each calendar | said by each calendar | Meet | no | no switch; a link can be typed under Where |
| A message when cancelling | yes | yes | no | by server | the question without the field |
| Proposing a time | yes | no (§7) | no | by server | not offered; Reply |
| Categories | yes | yes | no | words without colour | the field isn't there |
| Shows as | five kinds | five kinds | Busy, Free | Busy, Free | only what there is |
| Reminders | one | one | up to 5 | several | the others are kept, the first is shown |

There is no list of the company's rooms anywhere: it would need an administrator. The columns for Google and CalDAV are to be checked against the
services before they are built.

**A small window.** Below `folderPaneAutoHide` the left pane hides and opens over the grid with its button or `Ctrl+B`; the views become a menu. At
150 % text at 800 × 560 there are three days, and hours and rows grow along. Below 740, with marks in the month: §3.44.

**With a screen reader.** An event is one sentence, its state first: "Not answered. Design review. Tuesday 15 December, 13:00 to 14:00. Room 4 and
online. Overlaps with Supplier call. Repeats. Work, Calendar." Free time: "Tuesday 15 December, 15:00. Free. Enter for a new event." A day on entering
it: "Wednesday 16 December, 4 events, 1 all day." While it moves: "Thursday 17 December, 11:00 to 12:30. Overlaps nothing. Enter to move it there,
Escape to put it back." A calendar is a check box, "Team events, Work, shown"; a day of the small month "Tuesday 15 December, today, week 51". In the
form "Jonas Weber: busy 13:00 to 14:30." and for the chosen time "11:00 to 12:00: three free, one not known." Shapes and stripes are never read, only
what they mean.

**The organisation forbids it** (approved without a drawing, 2026-12-24): "Work doesn't let my-mail use its calendar: your
organisation decides that." It covers reading and changing, and follows the status bar's sentence for mail.

### 3.31 Settings → Calendar (drawn and approved on 2026-12-23, board Cal4States)

Between Rules and Writing. Rows as in §3.18, applied at once: "Week starts on" ("As on your desktop: Monday"); "Working days", seven toggles, "Work
week shows these."; "Working hours" 08:00 – 17:00, "The lighter part of the day; suggested times stay inside."; "Week numbers"; "Second time zone", "A
second column of hours beside yours."; "New events go to"; "Remind me", "For new events. The calendar's own reminders stay."; "Online meeting", "Added
when people are invited, where the account has one." Working hours and the time zone come from the mailbox where it has them; week numbers are on at
first where the desktop's week starts on Monday. Not settings: the length of a new event (30 minutes, or what was dragged), the height of the hours
(its keys), colours (the calendar's menu).

As built (2026-12-25): the second time zone is found in the zones' picker, where "None" stands over one's own. A day the week begins with that was set
elsewhere is in the list beside Monday, Saturday and Sunday. The last working day can't be taken off. Hours whose end is before the start have the
red border with "The end is before the start." and are not kept. Under the working hours stands "From your mailbox, me@example.com" while the user set
none. "Remind me" offers "None", "When it starts", "5 minutes before", "10 minutes before", "15 minutes before", "30 minutes before", "1 hour before" and
"1 day before" (these words approved by the owner without a drawing, 2026-12-25).

### 3.32 Adding any account (drawn and approved on 2026-12-23, boards Acc1Adding and Acc2Servers)

One card, as in §3.3: 540 wide, 480 high or more, padding 32 36, gap 14, Back at the top left, buttons at the bottom, the primary one first. Focus
starts in the address, then in the password. `Enter` presses the primary button, `Esc` is Back and closes on the first card. Results are announced
("Incoming mail, signed in"), and an error takes the focus to its field. What was right stays filled in.

**The address.** One that can't be right is said under the field when Continue is pressed, and the button stays: "The end is missing: it looks like
name@example.com." (12 `negative`, the field's border `negative`). Looking starts with Continue, never while typing.

| The address, or a kind that was chosen | What comes |
| --- | --- |
| Microsoft's, or a domain with its mail there | the browser, with the address filled in (§3.3): "example.org is a Microsoft address. Its sign-in opens in your browser." |
| Gmail, or a domain at Google Workspace | "How do you want to connect Gmail?" (§3.33) |
| Yahoo, AOL, iCloud, GMX, Web.de | the app password card with that provider's steps (§3.33) |
| Fastmail | the browser card in Fastmail's name; at the bottom also "Use an app password instead" |
| another provider my-mail knows | its password (§3.34) |
| anything else | **Looking**: "Looking for the mail settings of example.org…" with the spinner, "my-mail asks only example.org itself, and never sends your address or a password for this.", Cancel, "Enter the servers myself" |

**Kept only when it works.** An account is added when both servers have let one in; until then nothing is written. Passwords go into the system's
store like sign-ins, never into a file. **There is no connection without encryption**, and no "continue anyway".

**What a kind of account can do**, for the builders; what is missing isn't shown for that account, and with several selected messages an action is
there only when every one can:

| | Microsoft | Gmail, app password | Gmail, own client | Any other server |
| --- | --- | --- | --- | --- |
| Mail, flags, search | yes | yes | yes | yes |
| Focused and Other; a date on a flag | yes | no | no | no |
| Categories or labels | yes | yes | yes | some |
| Deleting for good | yes | yes | no | most |
| Automatic replies | yes | no | yes | no |
| Calendar, contacts | yes | no | yes | when CalDAV and CardDAV are built |

### 3.33 App passwords and one's own Google client (drawn and approved on 2026-12-23, board Acc1Adding)

**"How do you want to connect Gmail?"** Two choice cards: **"With an app password"** (chosen at first), "The simple way: one page at Google, one
password to copy."; "With your own Google client", "A few more steps, done once. Needed for the calendar and contacts." Under them a table (13, rows
of 30) with the columns "App password" and "Own client": Mail, labels and search (both), Calendar and contacts (own client only), Automatic replies
(own client only); a check in `positive` or "–", read as "yes" and "no". **Continue**, and the text button "Why isn't it one click?", which opens a
note under it (326, floating): "Google lets an app sign in with one click only after it has checked it. That check takes weeks and is renewed every
year." "my-mail hasn't been checked yet. Both ways here are Google's own and safe; they only take a few more steps." A Workspace address gets the same
card.

**The app password card** is one card for all: a title, why, numbered steps (§2.16) in the provider's own words, one password field, **Add account**
and Cancel. Spaces are taken out of what is pasted. With a password that is known to be the usual one: "Yahoo wants an app password", "The password
was your own Yahoo password. Yahoo keeps that for its own pages and gives apps one of their own.", "What you typed wasn't kept.", **Show me how**.

| Provider | Title and why | Steps | Below |
| --- | --- | --- | --- |
| Gmail | "Gmail needs an app password" · "It is a password for my-mail alone. Your own Google password stays between you and Google." | 1 "Open Google's app password page" (Open; "Sign in with the same Gmail address if it asks.") · 2 "Type the name **my-mail** and press Create" · 3 "Copy the 16 letters and paste them here" | "No such page? Turn on 2-Step Verification first. With a work account or Advanced Protection there may be none: use your own Google client." (two links) |
| Yahoo; AOL with its own names | "Yahoo needs an app password" · "It is a password for my-mail alone, and you can take it back at Yahoo whenever you like." | 1 "Open Yahoo's Account Security page" (Open; "In the browser you usually read your mail with.") · 2 "Under External connections, press Create app password" ("Name it **my-mail**, then press Generate password.") · 3 "Copy it and paste it here" | placeholder "16 letters, spaces don't matter"; "Yahoo doesn't offer it to every account, and sometimes only after some days in the same browser. my-mail can't change that." |
| iCloud | "iCloud needs an app-specific password" · "It is a password for my-mail alone. Apple gives one only with two-factor authentication turned on." | 1 "Open your Apple Account" (Open; "account.apple.com") · 2 "Go to Sign-In and Security, then App-Specific Passwords" ("Generate one and name it **my-mail**.") | field "App-specific password", placeholder "xxxx-xxxx-xxxx-xxxx"; "Changing your Apple password ends all of these. my-mail then asks for a new one." |
| GMX and Web.de | "Allow my-mail at GMX first" · "GMX keeps access for mail apps switched off until you allow it. This is done once." | 1 "Open your GMX mailbox" (Open; "Go to E-Mail-Einstellungen, then POP3/IMAP.") · 2 "Turn on “POP3- und IMAP-Zugriff erlauben”" · 3 "Type your GMX password here" ("With two-factor sign-in, make an application-specific password at GMX instead.") | "GMX turns it off again when no app has used it for a long time." |

The names inside Google's app password page ("Create") are to be checked there before this is built, and every step of every provider with a test
account.

**One's own Google client** (650 high): "Make your own Google client", "Google wants every app registered. You register my-mail for yourself: free,
for this one account, with no waiting." Steps: 1 "Open Google's page for personal use" (Open; "Sign in with the same address: only it can use the
client.") · 2 "Choose **Desktop app**, accept the terms, press **Continue**" · 3 "Press **Download JSON**" ("Google shows it only this once.") · 4
"Turn on the Gmail API" (Open; "On its page, press Enable. The same for Calendar and People, if you want them.") · 5 "Give my-mail the file": the drop
field, and "Paste the id and the secret instead", which opens a card with two fields ("Paste your Google client", "Both stand in the window Google
shows after Continue, each with a copy button.", "Client ID", "Client secret"). my-mail reads the file and keeps its values in the system's store, not
the file.

Then **"Your Google client is ready"**: the client's id with a check and Change; "In your browser, Google now asks whether my-mail may:" "read, sort
and send your mail, so that you can do it here", "change your automatic reply", "read and change your calendar and contacts"; "Leave every box ticked;
what is unticked won't work here. Everything stays between Google and this computer: there is no server of ours, and nobody else reads it." **Sign in
with Google** opens the browser card.

| It didn't go as expected | Title and words | Buttons |
| --- | --- | --- |
| a box was left unticked (info) | "Google didn't allow everything" · "Your mail works. The calendar and contacts were left unticked, so they stay empty here." | Go to my mail, Ask Google again |
| the wrong file | "That file isn't a desktop client" · "my-mail needs the file Google gives for “Desktop app”. This one is for a web application. Go back to Google's page and choose Desktop app." | Choose another file…, Open Google's page |
| a part isn't turned on | "The Gmail API is still off" · "You are signed in, but Google doesn't let your client read mail yet. Open the page, press Enable, wait a minute and try again." · "Nothing is lost: the client and the sign-in are kept." | Open the page, Try again |
| the other account | "That client belongs to another Google account" · "Your client was made by a different Google account, and Google lets only that one in. Sign in with it, or make a client for this one." | Make a client, Sign in again |
| the organisation has to allow it | "Your organisation needs to allow my-mail first" · "Only an administrator can do this. Nothing is wrong with your account. Send this to your IT team:" · a message: "Hello, I would like to use my-mail, a free and open-source mail client, with my work account. Please mark this client as trusted under Security, API controls, App access control:", the client's id, "Thank you." | Copy message, Try again |
| mail was left unticked (`warning`; drawn 2026-12-24, approved by the owner, 2026-12-24, board Small2, with the next three) | "Google didn't allow your mail" · "The box for mail was left unticked, and without it my-mail can't show this account. Sign in once more and leave that box ticked." · "The account wasn't added. Your Google client is still here." | Ask Google again, Cancel |
| declined at Google (info) | "The sign-in was declined" · "Google says that somebody pressed Cancel or No on its page. If that was a mistake, sign in once more." · "The account wasn't added. Your Google client is still here." · "Use an app password instead" | Sign in with Google, Cancel |
| a pasted id or secret that can't be one | on the card "Paste your Google client", under the field in `negative`: "This isn't a client ID. One ends in “.apps.googleusercontent.com”.", "This can't be a client secret: it has no spaces. Copy it once more." The other field stays as typed | Continue, Cancel |
| a service account's key in place of the file (info) | "That file is a service account's key" · "It is made for programs that run without a person, and it can't open your mailbox. my-mail needs the file Google gives for “Desktop app”." · "my-mail kept nothing from it. Whoever has this file can use that service account: if you don't need it, delete the key at Google." | Choose another file…, Open Google's page |

### 3.34 Mail servers (drawn and approved on 2026-12-23, board Acc2Servers)

- **A provider my-mail knows**: "Your password for example.org", "my-mail knows this provider's servers. Nothing else is needed.", the field "Password
  for alex@example.org", "With two-factor sign-in, most providers want an app password here: look for that word in your account's security settings.",
  the note with the lock "The password stays in your system's keyring and goes only to example.org, always encrypted." **Add account**, Cancel,
  "Change the servers".
- **Found at the domain itself**: what a domain says could be forged, so the name is shown before a password is typed. "Is this your mail server?",
  "example.org says that its mail is at **example.net**. Go on only if you know that name: your password goes there.", a box with Incoming and
  Outgoing, the domain in 600 and "Encrypted" with a lock (`positive`), then the password.
  When the two lie at different domains, both are named (approved by the owner without a drawing, 2026-12-24): "example.org says that its mail is at
  **example.net** and **example.com**. Go on only if you know both names: your password goes to both."
- **Nothing found** (info): "No settings found for example.org", "example.org doesn't publish them. Two ways go on:" "Ask Thunderbird's public list"
  ("Its server learns the name example.org and your internet address. Your mail address isn't sent.") with **Ask**; "Enter the servers yourself"
  ("They stand in your provider's help, under IMAP and SMTP.") with **Enter…**; Try again.
- **Checking**: "Checking example.net…", "The account is added only when both servers have let you in.", four lines: Encrypted connection, Incoming
  mail, Outgoing mail, Your folders, each with a check, the spinner or a dot, and its state at the right ("signed in", "signing in…"). Cancel.
- **By hand** (600 high): "Your mail servers"; "Incoming mail (IMAP)": Server, Port (993), Encryption ("From the start"; the other choice, STARTTLS,
  has no drawn words yet, and there is no third), User name, Password; "Outgoing mail (SMTP)": Server, Port (465), Encryption, the check box "Same
  user name and password"; "There is no choice without encryption: a password never travels in the open." my-mail tries the other usual port and says
  what it found, under the field: "Nothing answers there. Port 587 does." It changes nothing by itself.
- **Folders without a role**, once at the end and only when the server doesn't say: "Which folder is which?", "The server doesn't say. These are
  my-mail's guesses; nothing is moved before you have looked.", a drop-down each for Sent mail, Drafts, Deleted mail, Junk and Archive ("Make a new
  one: Archive"), **Looks right**.

| It didn't work | Sign | Title and words | Buttons |
| --- | --- | --- | --- |
| Wrong password | – | "example.net didn't accept the password" · "Check it and try once more. If you use two-factor sign-in, it may want an app password instead of your usual one."; under the field "Not accepted for this user name"; Details | Try again, Cancel |
| No encrypted connection | negative | "This server doesn't offer an encrypted connection" · "my-mail doesn't send passwords in the open, so it stopped before sending yours. Ask your provider for the encrypted address of the server." Details | Change the servers, Cancel |
| No answer | warning | "mail.example.org didn't answer" · "The name exists, but nothing answers on port 993. The server may be down, or this network may block it." Details | Try again, Change the servers |
| A certificate for another name in the same domain | warning | "The server has another name" · "You entered mail.example.org, but the server proves to be host7.example.org. That is usual where many share one server." · "The new name is used from now on, and only that one." Offered only while setting up | Use host7.example.org, Change the servers |
| A certificate nobody vouches for | negative | "my-mail can't be sure this is your server" · "Its certificate was signed by “Example Ltd Root”, which this computer doesn't know. If that is your company, ask your IT team to install it on this computer." Details · "Nothing was sent." | Try again, Change the servers |
| A mail program on this computer | lock | "Trust the mail program on this computer?" · "127.0.0.1 is this computer: Proton Mail Bridge or something like it. It made its own certificate, so compare this with the one in its window:" the fingerprint with Copy · "my-mail then accepts only this one. If it changes, you are asked again. For servers elsewhere this isn't offered." | Trust it, Cancel |

**A server inside the user's own network** (on the same card; drawn and approved on 2026-12-23, board Last1Questions). A domain can name a server that
leads to a private address: a company's own, or a trap. my-mail can't tell them apart, so it never goes there on a domain's word, and the card has no
"continue anyway". The way in is to enter the server oneself.

| Where | Title and words | Buttons |
| --- | --- | --- |
| Looking found it (info) | "This mail server is inside your network" · "example.org says that its mail is at these names. Here they lead to a computer in the network you are in now, not on the internet." · a box with Incoming and Outgoing, the names in 600 and "your network" · "In an office, over a VPN or with a server of your own, that can be right. In a café or a hotel it can be a trap, and my-mail can't tell the two apart. So it asks you to enter the server yourself." · 13 `muted` "Nothing was sent to it, neither your password nor your address." | **Enter the servers**, Try again, Cancel |
| The check found it for one of the two (info) | "The outgoing server is inside your network" · "Incoming mail works. For outgoing mail example.org names **smtp.example.org**, and here that leads to a computer in the network you are in now." · the box, "checked" beside the other one · "If this is your company's server, enter it yourself. If not, leave it: a stranger's network can answer with any name." · "Your password went to neither server." | **Enter the server**, Try again, Cancel |

- **Enter the servers** opens "Your mail servers" (620 high), filled in only now, with a notice above the fields: "Compare these names with what your
  company gave you. my-mail goes into your own network only for servers that you entered."
- **An account that is already there**: the approved bar over the list (`selectionInactive`, `warning` icon), "mail.example.org now leads into the
  network you are in. my-mail tries again by itself. No password was sent." with "Server settings", which opens the fields; saving them there allows
  this server in this network. For a provider my-mail knows the bar has no button ("Fastmail's server leads into the network you are in. …"): it is on
  the internet, so somebody else is answering here. The status bar says "Club: the server leads into this network". In the Outbox: "Waiting: “Winter
  training plan”", "mail.example.org leads into this network. It is sent as soon as the server answers again."
- A network that asks for a sign-in of its own is asked about first.
- **Refused as everywhere**: a connection without encryption, a certificate nobody vouches for, a private address for a provider my-mail knows, and
  pictures in mail from the user's own network.

Being offline and an account that is already here are §3.3's states.

### 3.35 An account's own page, a new password, mail nobody can vouch for (drawn and approved on 2026-12-23, board Acc3Living)

**Account settings…** in the menu of a row or of an account opens a page inside Settings → Accounts: the way back "Accounts" above the title, the
account's name (20/600), a line 13 `muted` ("club@example.org · Mail server · mail.example.org"), then rows as in §3.18:
- *any account*: "Your name" ("What others see as the sender."; my-mail fills it in once from the mail the user has sent, when the server doesn't say it), and **"What works with this account"** (14/600), two columns of lines with a check or
  a dash ("Mail, folders and flags", "Search on the server", "New mail at once" · "Focused and Other", "Automatic replies", "Calendar and contacts")
  and "What isn't there is what the server doesn't offer. my-mail leaves those parts out for this account." Where the account has contacts, a switch
  "Contacts", under it "Show this account's contacts in my-mail. When this is off, they stay on the server." (written with the owner's agreement,
  2026-12-24);
- *a calendar server that doesn't say who sends the invitations* (§3.29; not drawn): "Invitations" ("This server doesn't say who sends them.") with a
  menu: "Ask each time", "By mail from my-mail", "Tell nobody". If the server says later that it sends them, the row stays while a choice is
  remembered, and its line says what the choice means now: "This server now sends them itself. Meetings you invited to by mail stay by mail.", or with
  "Tell nobody" "This server now sends them itself. New meetings are saved without telling anybody. Before a change to one it already has, my-mail
  asks." If it says that it sends none, "This server now says that it sends none."; while it is being asked or doesn't answer, there is no line under
  a choice that is remembered;
- *a mail server*: "Servers and password" ("imap and smtp at mail.example.org, encrypted") Change…; "Folders" ("Sent mail in Gesendet, deleted mail in
  Papierkorb") Change…; "A copy of what you send" with "Put one into Sent" ("my-mail found out that this server keeps none.");
- *Gmail*: "Sign-in" ("With an app password") Change…; "Labels in the folder list" ("14 labels, 12 shown") Choose… (its panel: a field "Find a label", the labels
  with their boxes, and under them "Show all" and "Hide all" for those that are listed, disabled where they would change nothing); without an own client a notice:
  "Your own Google client adds the calendar, contacts and automatic replies. Your mail here stays as it is." with "Set it up…". It opens the five
  steps; the account keeps its mail, labels and place, and if it doesn't work out the app password stays.
  - **When the account has a calendar or contacts at a server of its own** (approved by the owner without a drawing, 2026-12-25), the confirmation
    dialog of §3.12 asks before the steps: **"Your other calendars leave my-mail"** "This account's calendars and contacts come from dav.example.org.
    With your own Google client they come from Google. Nothing is deleted at dav.example.org, but my-mail doesn't show it in this account any more."
    The buttons are **Set it up anyway…** (`negative` text) and **Cancel** (focused; `Esc` too). With only one of the two there (written by the same rules, not yet seen by the owner), title and words name
    that one ("Your other contacts leave my-mail", "This account's contacts come from …"); at two servers "This account's calendars come from
    dav.example.org, and its contacts from cards.example.net. … Nothing is deleted at dav.example.org and cards.example.net, …". Stars that only this computer keeps go with those contacts, and the
    text ends with them when there are some: "2 stars that are only on this computer go with them." ("1 star that is only on this computer goes with
    them."; approved by the owner without a drawing, 2026-12-25). A server or a star that came
    after the answer is asked about at the end of the steps, on a card with the same words (`warning`; Cancel first and focused, no primary button).
  - **When the change has to wait** (approved by the owner without a drawing, 2026-12-25): my-mail tries by itself for half a minute while the card
    says that it is looking at Gmail. Then the card (`info`): **"Not just yet"** "A mail is still on its way, or a change hasn't reached Gmail yet.
    my-mail changes nothing until that is done." and under it "Nothing was changed. Your app password is still used." The buttons are **Try again**
    (with the same sign-in) and **Cancel**. A change to the account's own calendars or contacts that hasn't reached their server waits in the same way, and
    the card names that server: "A change to your calendar or contacts hasn't reached dav.example.org yet. my-mail changes nothing until that is done."
    (approved by the owner without a drawing, 2026-12-25).

**Calendar and contacts beside a mail server** (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small2). After such an account was added,
my-mail looks for both by itself, without the address and without a password. It asks only when a password would go somewhere new. One toast, once,
when a server was found that needs a yes: "Rowing club may have a calendar and contacts" (Show). The cards have the size of §3.32's.

| Card | Title and words | Buttons |
| --- | --- | --- |
| A server the domain names | "Are your calendar and contacts here?" · "example.org says that they are at **dav.example.net**. Go on only if you know that name: the password of your mail goes there." · a box with Calendar and Contacts, as in §3.34 · "Nothing was sent there yet. Your mail works either way." | Use dav.example.net, Don't use it, "Enter another server" |
| It doesn't take the mail's password | "dav.example.net wants its own password" · "It didn't accept the password of your mail. Some providers want an app password for the calendar and contacts: look for that word in your account's security settings." · User name, "Password for dav.example.net" · with the lock "The password stays in your system's keyring and goes only to dav.example.net, always encrypted." | Connect, Not now, "Change the server" |
| Typing a server | "Your calendar and contacts" · "The names stand in your provider's help, under CalDAV and CardDAV." · "Calendar server (CalDAV)", the check box "Contacts are on the same server" (without it the same fields for contacts), User name, Password (placeholder "The one of your mail": empty means that one) · "There is no choice without encryption: a password never travels in the open." | Connect, Cancel |
| The server sends on to another | "The server names another one" · "dav.example.org sends my-mail on to **cal.example.com**. Go on only if you know that name: your password goes there too." · the box · "Nothing was sent to cal.example.com yet." | Use cal.example.com, Don't use it, "Enter another server" |

If only one of the two was found, title, words and box name that one ("Is your calendar here?", "example.org says that it is at …"). A password
entered for one is used for the other when both are on that server.

On the account's page each has a row, **Calendar** and **Contacts**. What it says, and its button: "Looking at example.org…"; "None found at
example.org" (Enter a server…); "Asking dav.example.net…"; "At dav.example.net, with a password of its own", or "with the password of your mail"
(Change…); and with `warning` "example.org names a server for them. Is it yours?" ("for it" for the calendar; Look at it…), "dav.example.net wants its
own password" (Enter password), "dav.example.net didn't answer. my-mail tries again by itself." (Try again); "You chose to have none here" (Enter a
server…).

**"Which folder is which?" wasn't answered** while adding (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small2): a notice (info) at the
top of the account's page, until the user has looked: **"Which folder is which?"** "The server doesn't say. my-mail guessed for sent mail, drafts,
deleted mail and junk, and nobody has looked at it yet." · Look at them…, which opens the card of §3.34. The row Folders says meanwhile "Guessed: sent
mail in Gesendet, deleted mail in Papierkorb".

**A password that stopped working** is shown in four places: the `warning` icon and "Enter password" in the folder pane; the bar over the list,
"iCloud needs a new password to keep up to date." with Enter password; one toast, "iCloud needs a new password"; the status bar. The card says why
this happens at that provider: "Your iCloud account needs a new password", "Apple no longer accepts the one my-mail has. This happens when you change
your Apple password: it ends all app-specific passwords.", the steps, the field, "Your mail is still here. What you changed meanwhile waits and goes
to the server afterwards.", **Continue**, Cancel. For other providers there is only the field. One's own Google client: "Google needs you to sign in
again", "The permission for my-mail was taken back, or it ran out. Your own client is still there: signing in once is enough.", **Sign in with
Google**, Cancel, "Use an app password instead".

**Mail nobody can vouch for.** When the connection breaks after a message was handed over, my-mail looks in Sent by itself at once, after 10 s, 1 min
and 5 min. The Outbox shows meanwhile "Finding out if this was sent…", "The connection to mail.example.org broke at the last moment. my-mail is
looking in Sent; it does so for five minutes before it asks you." Then it moves to "Needs you": **"We don't know if this was sent"**,
- when the server may keep no copy: "The connection to mail.example.org broke at the last moment. my-mail did not find it in Sent, but this server may
  not keep a copy. Sending again could deliver it twice." The three buttons are all secondary, because looking may prove nothing;
- when it keeps copies: "… my-mail did not find it in Sent, where example.net keeps a copy, so it was probably not sent. Sending again could still
  deliver it twice." "Look in Sent again" is primary.

Two ends that are certain: "Sent. The copy is missing.", "It was sent, but mail.example.org didn't take the copy for Sent. This one is on this
computer only." with "Try the copy again"; and the error toast "Couldn't send “Winter training plan”. mail.example.org refused
lena.fischer@example.org: no such address. Nobody received it." (Open).

### 3.36 Gmail in the main window (drawn and approved on 2026-12-23, board Acc3Living)

- **Folders** in Gmail's own words, as the server gives them: Inbox, Drafts, Sent, All Mail, Spam, and "Bin" or "Trash", whichever the server says.
  my-mail's own sentences call them the same. Under them the heading "Labels" (12/500 `muted`), then the labels with their dot (`categoryDot`), nested
  ones indented.
- **A label is a category on a message**: dot and name, "+1" in the list, chips with × in the reading pane ("Remove the label Family") and a chip
  **Label** with a plus sign. A label and a category never appear together. The picker is §3.13's with the other word: "Find or make a label", "New
  label…" (with "Inside", whose field says "Find a label"), "Manage labels…", where a label that the folder list leaves out has "Hidden in the folder
  list" (12 `muted`) behind its name. Deleting asks: "Delete the label Receipts? Its 48 messages stay in All Mail."
- **Colours**: the nearest of the 25 to Gmail's own, `categoryGrey` without one. With an app password Google doesn't tell them, so they are chosen
  here and stay here.
- **Archive** takes a message out of the Inbox; it is in All Mail. **Move to…** a label adds it and leaves the Inbox, and other labels stay: "Labelled
  Travel/Norway, out of the Inbox" (Undo). It leaves Snoozed, Spam and the bin too, and the toast names them as the folder list does: "Labelled
  Travel/Norway, out of Spam", "…, out of the Inbox and Bin". The picker's list has "All Mail, out of the Inbox". Dragging to a label does the same.
  Labels are offered only for messages of one account; if one of another account is among them all the same, it stays as it is: "Couldn't move 1 of
  2 messages. The label is in another account. They're back in Inbox." In a label's own list the message menu has "Remove the label".
- Not there: Gmail's five tabs. "Delete permanently" is missing with one's own client, which would need a wider permission.

### 3.37 Contacts (drawn and approved on 2026-12-23, boards Con1People and Small1Corrections)

The third place beside Mail and Calendar (`Ctrl+3`), in the same window with the same three panes: where, list, person. The search box says "Search
contacts".

**The left pane**: **New contact** (36, primary), then rows as folders: "All contacts", "Favourites", "Written to, not saved" (people one wrote to who
are in no contacts; nobody is ever saved without being asked), each with its number; then a block for each account: "Contacts", its groups (people
icon) with their numbers, and the company's directory under the company's name with the search icon ("Example Ltd"; work accounts only). The
next-meeting card and the bottom bar as everywhere.

**The list** (384, `pane`): title (20/600) and number, "Select contacts", "Sort" ("Sort by first name", "Sort by last name"); then the people under
their letters (headings, 12/500 `muted`), rows of 52: avatar 32 (`textSoft` initials, never a picture), name 14, job and company or address 12
`muted`, the star at the right (`warning`) for favourites. Selected and hovered as in the message list. **One person is one row**, also when two
accounts have them: they are joined on screen when an address is the same, and nothing is written for that.

**The person** (`pane`): toolbar (48) Edit, "Groups…" · Delete, More ("Find duplicates…", and at Microsoft the sentence "Outlook's contact lists
can't be read by other apps."). Then avatar 72, name 22/600 with the star ("In Favourites" / "Add to Favourites", 28), "Platform lead · Example Ltd"
13 `muted`; **Write mail** (primary, 36), "New meeting", "Mail with Lena" (searches). Then the fields, label 92 wide 13 `muted`, value 14, rows 36
apart: Email (a link that writes), Phone, Address, Birthday ("Show in calendar"), Notes; each address and number with Copy and its kind behind it
("Work", "Mobile"). **No kind behind an email address at Microsoft**, which keeps none. Under a line **"Lately"** (14/600): the last three messages,
meetings and files with this person, read from this computer. At the foot "Work · Contacts, and Personal · Contacts. Shown as one." with "Separate"
("Lena Fischer is shown as two again", Undo).

**Favourites** are the stars, first in the suggestions too; once an `@` is typed, an address that begins with what was typed goes before them. Where the account has no place for them the list ends with a notice: "The stars of people
in Work stay on this computer. Microsoft has no place for them, so your phone doesn't show them." Setting one says "Lena Fischer is in Favourites, on
this computer" (Undo; without the last words where the account keeps stars); the tooltip is "Take out of Favourites" and "Kept on this computer".

**A group** (a contact group at Google, a category on contacts at Microsoft): the toolbar has Rename, "Delete the group", More; the page the group's
icon (72), its name, "11 people · Work", **Write to all 11** (primary), "New meeting", "Add people…"; a notice "A message to the group goes to each
person in it. They see each other's addresses, unless you use Bcc."; when somebody has no address a `warning` one, "Rosa Duarte has no email address,
so mail to the group doesn't reach them." with "Add an address", and "no email address" in the list. Deleting a group keeps its people: "Deleted the
group Board" (Undo).

**The company's directory** gives names and addresses only: "Found at Example Ltd", Email with Copy, **Write mail**, "Save as a contact", "The
company's directory gives a name and an address. A job, phone or department would need an administrator's approval." It is asked only when its row or
its line (§3.38) is used, and so is its permission, once, in the browser. An address book one can only read has a lock, "only your company can change
it", and "Copy to my contacts".

**New and Edit**: a dialog (560, radius 12, padding 20 22): "New contact" and at the right "Keep in" (Work · Contacts); First name, Last name,
Company, Job title in two columns; **Email** and **Phone**, a line each with its kind (a drop-down, 110) and ×, with "Add an address" and "Add a
number" under them (the second approved without a drawing, 2026-12-25); then chips with a plus sign that add a field: Postal address, Birthday, Nickname, Website, Notes, Group. **Save**, Cancel, "Ctrl S".
- At Microsoft an address has no kind, and after the third the line for another gives way to "Microsoft keeps three addresses for a person." When
  "Keep in" changes, the kinds appear or go; what was typed stays. Phones keep their kinds.
- Somebody in two accounts: "This person is in Work and in Personal. Changes go to both; an address or number stays where it is."
- Changed elsewhere meanwhile: "Changed on your phone meanwhile: the mobile number is now +49 30 5550 0177." with "Take that over" and "Keep mine".
- Mistakes under the field ("The end is missing: it looks like name@example.com."; "Give the contact a name or an address."). `Esc` and Cancel ask
  nothing: "Changes discarded" (Undo). Fields my-mail doesn't know are kept as they are at the server.

**States.** First load: circles and bars, "Getting your contacts… · Work". None: "No contacts yet", "Add somebody, or open a message and press the
sender's name.", New contact. No account with contacts (such as Gmail with an app password): "None of your accounts keeps contacts", "my-mail still
suggests the people you write to. They come from your mail on this computer.", "Add a contacts account". Offline: everything can be changed, the
offline sign on what waits, "Offline · changes are kept" and "1 change waiting". Not saved: the red sign on the row and "Couldn't save Mateo Ortiz.
Google didn't answer." (Try again). Deleting asks nothing: "Deleted Oskar Falk" (Undo). An account from before contacts: a notice in the list, "Your
contacts are not here yet", "my-mail needs one more permission from Microsoft to show your contacts. Your mail goes on as before.", **Allow
contacts**, "Not now" (gone until the account's page is opened).
An account that needs its sign-in: the same notice with "Sign in again to keep the contacts of Work up to date." and Sign in, as over the calendar;
without any contacts yet it is the page.

**With a screen reader**: "Lena Fischer, Platform lead, Example Ltd, favourite, 1 of 214"; "Group, Platform team, 11 people"; the letters are
headings.

What the providers do is in §7; Google's stars, both directories' permissions, and groups and stars on CardDAV servers are to be checked before they
are built.

### 3.38 A person anywhere, groups while writing, duplicates (drawn and approved on 2026-12-23, board Con2Everywhere)

**The small card**: a click or `Enter` on a sender's name or picture, on a recipient, or on somebody in an invitation. Floating, 340 wide, padding 14
16, 8 px under the name. Avatar 44, name 16/600, job and company 13 `muted`, the star (28). Rows of 14 with an icon: address, phone, "Next together:
Q1 planning, Thu 14:00". **Write mail** (primary, 32), "New meeting"; under a line "Open the contact" and More. For somebody new: "Not in your
contacts. First mail from them: 3 December.", **Write mail**, "Add to contacts" (at once, with name and address: "Added Mateo Ortiz to Work", Edit),
and "Mail from Mateo". It has their keys too, where there are any (§3.41). `Esc` gives the focus back to the name.

**While writing** the suggestions (§3.2) are contacts and groups first, by how often and how lately one wrote to them, then people only known from
mail. A group is "Platform team", "Group · 11 people · Work". The last line, under a separator, is "Search Example Ltd for “p”": the directory is
asked only when it is chosen, because typing must not send names anywhere. "Searching Example Ltd…", "Nobody at Example Ltd matches". Whom it finds
stand where its line was, with the company at the far edge. The sentences for a permission that is missing, a directory that is closed or doesn't answer
are those in the tables below, with "Try again" at the far edge. What comes late never puts somebody else under the mark, and with
two companies never the other one's line: the mark goes to the first person that the asked one found. Whoever types on while the browser asks for the
permission sees the line again, with the new words; they were never meant for the directory. The guests of an event (§3.29) are
suggested in the same way; there a group becomes its people at once, a chip each, as each of them answers on their own; whoever is
invited already stays in the row they are in.

**A group in To** stays one chip, "Platform team · 11" with the people icon, and becomes its people when it is sent; they count in "This goes to 24
people". Its menu (250): "Show the 11 people", "Leave somebody out…", "Open the group" · Remove (`Delete`). A screen reader hears "Platform team,
group of 11, chip 1 of 2"; with Encrypt on also "everybody can read this encrypted" or "somebody has no key and can't read this encrypted". The people open
under the chip in the panel of "Add people…": "The 11 people in Platform team" to read, or "Who in Platform team gets it" with a box for each, "Leave 2
people out" and "Write to everybody". "Leave somebody out…" isn't there for a group of one, and nobody can leave everybody out: that is Remove.

**Duplicates** in one account are offered under More, "Find duplicates…", never made one by themselves. A dialog (560): "Are these the same person?",
"1 of 3 · the same address, and names that match", the two as cards side by side, "Together: Sam Lee, one address, one number, the birthday. Nothing
is dropped.", **Make them one**, "Leave them apart", Later. "No duplicates found" is a toast.

**Small panels and sentences** (approved without a drawing, 2026-12-24). The panels "Groups…" and "Add people…" are built from
the approved category picker (§3.13), nothing new in the look.

| When | Words |
| --- | --- |
| A new group in "Groups…" | "New group", "Name of the group" |
| The button of "Add people…" | "Add 1 person", "Add 3 people" |
| More than three in a group have no address | "4 people have no email address, so mail to the group doesn't reach them." |
| Before the last one leaves a group at Microsoft | "The group goes with the last person in it." |
| A field that can't be changed | "Google sent only a part of this, so it can't be changed here." |
| Changed elsewhere, found out while saving | "Changed somewhere else meanwhile: the mobile number is now +49 30 5550 0177." |
| The company directory before a search | "Type a name and press Enter." |
| The directory has more than it gives | "There are more. Type more of the name." |
| The directory's permission was not given | "my-mail may not search Example Ltd yet." **Try again** |
| Two cards become one, and one holds what my-mail doesn't know | "Some details that my-mail can't show are only on the card that goes. They are deleted with it." |
| A change that failed is given up | "Discard this change", in More |
| Undo came too late for a deletion | "Oskar Falk is already deleted at Google." |

**The other sentences of the contacts** (approved by the owner without a drawing, 2026-12-25), in the places drawn for §3.37 and this section,
nothing new in the look.

| Where | Words |
| --- | --- |
| Toasts | "Lena Fischer is no longer in Favourites", "2 people are no longer in Favourites", "Took 1 person out of Platform team", "Changed who is in Platform team", "Made the group Platform team", "The group is called Platform team now", "Lena Fischer is one contact now" |
| Something can't be done | "That contact is not there any more.", "This address book can only be read.", "This account has no groups.", "There is already a group called Board here.", "Give the group a name.", "That is no email address.", "The account can't keep this.", "my-mail couldn't write this on your computer.", "They are already deleted at Google." |
| A change that stopped | "Couldn't find out if this was done: delete Oskar Falk. Google didn't answer.", "Couldn't save Mateo Ortiz. The address book is not there any more.", "Changed somewhere else meanwhile: the note is another one." |
| Empty places | "No favourites yet" with "The star beside a name puts somebody here."; "Nobody is in this group"; "Nobody here" with "Everybody you wrote to is in your contacts."; "Your contacts come when you're back online."; when the server doesn't answer "Your contacts come when it does." |
| The directory | "Example Ltd doesn't let its directory be searched.", "Example Ltd's directory didn't answer." (Try again) |
| A page | "From Work · Rowing club. This address book can only be read.", "What stands here is from 3 December. Google didn't give this contact since then."; the star's tooltip "Take out of Favourites. Kept on this computer" |
| The form | "Write the day like 2 February or 2 February 1990.", "Microsoft keeps no birthday without its year.", "Microsoft has no room for another number.", "Microsoft doesn't keep this kind. Choose another one.", "This is no email address: it looks like name@example.com.", "None of your accounts keeps contacts."; the fields "Street", "Postcode", "City", "Region", "Country" |
| The panels | "No group matches “x”", "Everybody is in this group already." |
| Duplicates | "There is no room for everything. The card that goes takes with it: the nickname and the note." |
| Menus | "Copy the address" |
| Heard, not seen | "1 person found", "chosen for some of them", "not chosen", "getting the contacts", "changes are waiting to be saved", "Directory, Example Ltd" |

The offline sign and "changes are waiting to be saved" are there only while an account can't save. What is held back for Undo, or on its way, has none.

### 3.39 Reading signed and encrypted mail (drawn and approved on 2026-12-23, board Sec1Reading)

**Words.** "Encrypted", "signed", "key" and "certificate" are the only ones; "S/MIME" and "OpenPGP" stand only in the details. my-mail chooses which
of the two is used.

**In the list** a protected message has a lock with the other marks. One that has not been opened and hides its subject says "Encrypted message" and
"Open it to read it" (`textSoft`). It is opened (decrypted) only when it is read.

**The marks**: under the sender row, in line with the name, one or two text buttons (28, 13/500 `textSoft`, 14 px icon, chevron). What is in order has
no colour; `warning` is for "look at this"; `negative` only for a signature that belongs to somebody else. A press opens what it means: a floating
panel (380, padding 14 16) with a title (15/600), rows with an icon, the kind at the foot (12 `muted`) and a link to the certificate or key:
"Encrypted, and signed by Priya Raman", "Only you, Lena Fischer and Priya can read the text and the files.", "It comes from priya.raman@example.com
and wasn't changed on the way.", "Who wrote to whom, and when, can still be seen by the mail servers.", "Certificate from Example Ltd, until 4 March
2028 · S/MIME", "Priya's certificate".

| Case | Marks | A notice over the text (§2.16) |
| --- | --- | --- |
| In order | lock "Encrypted"; check "Signed by Priya Raman" (either or both) | none |
| A key seen for the first time | key "Signed, key not checked" | key icon: "This is the first signed message from Mateo. Compare the key once, and my-mail tells you if it ever changes." · Compare the key…, Later |
| Another key than before, after it was compared | `warning` "Signed with a new key" | **"Mateo's key has changed"** "Until 3 December Mateo used another key, which you had compared. Ask them, by phone and not by answering, before you trust this message." · Compare the key…, Show both keys |
| Changed on the way | `warning` "Signature doesn't match" | **"This is not exactly what was signed"** "The message was changed after Nadia signed it. A mailing list that adds a footer does that, and so does somebody who tampers with it." · What does this mean? (Nadia is named only when the key that is said to have signed bears her address; otherwise "after it was signed": a signature that does not fit proves no signer.) |
| Signed by somebody else | `negative` "Signed by somebody else" | **"The sender and the signature don't match"** "It says it is from Priya Raman, but the signature belongs to p.raman@example.net. Don't answer, pay or open files before you have asked Priya." · Move to Junk, Show the certificate |
| One's key is locked (only for those who chose to be asked) | "Encrypted" | **"Unlock your key to read this"**, "Passphrase of your key", **Unlock**, the check box "Keep it unlocked until my-mail closes" |
| No key for it here | "Encrypted" | **"This message can't be read here"** "It was encrypted for a key that isn't on this computer. If you used encryption on another computer or in another program, bring the key here from its backup." · Bring in a key…, Ask Mateo to send it again |
| Encrypted for a part of one's key that is kept elsewhere (2026-12-23, not drawn, approved by the owner, 2026-12-24) | "Encrypted" | **"This message can't be read here"** "It was encrypted for a part of your key that is kept somewhere else, perhaps on a smart card. Read it in the program that has that part, or bring in the whole key." · Bring in a key… |
| Pictures from the internet | as above | "Pictures from the internet are never shown in encrypted mail. Attached pictures are." There is no button for it and no "always" |
| Only a part is protected | "Partly encrypted" | the protected part in its own frame (1 px `borderStrong`, radius 6) headed "Encrypted part · not signed" (12 `muted`). What is outside is never shown as protected |

**Further cases** (2026-12-23, not drawn: built like the table above. The owner accepted the first and the hidden recipients below; the others were
approved by the owner, 2026-12-24):

| Case | Marks | A notice over the text | In the details |
| --- | --- | --- | --- |
| Signed for other readers | `warning` "Signed for somebody else" | "Mateo signed this for somebody else, not for you. Somebody may have passed it on, so don't take it as written to you." · What does this mean?, Show the key | "The signature fits, but it names the keys it was made for, and none of them is yours." |
| One compared the key, and it isn't the sender's | `negative` "Not Mateo's key" | **"This isn't Mateo's key"** "You compared it, and it wasn't the one Mateo has. Somebody else may be writing in Mateo's name. Don't answer, pay or open files before you have asked Mateo." · Move to Junk, Compare again… | "You found that this key isn't Mateo's." |
| Perhaps withdrawn, and it can't be checked | `warning` "Key may be withdrawn" | **"Mateo's key may have been withdrawn"** "Somebody Mateo allowed to withdraw it seems to have done so. Their key isn't on this computer, so my-mail can't check it: it may be true, or made up. Until then this signature doesn't count. Ask Mateo, by phone and not by answering." · Add a key from a file…, Show the key | "Withdrawn in somebody else's name, not checked." |
| Seen before, never compared | key "Signed, key not checked" | none; the first message asked already | "The same key as in earlier messages from Mateo. That it is Mateo's only comparing shows." Compare the key… |
| A certificate in order, not looked up whether it was withdrawn: **the usual case, and no warning** | check "Signed by Priya Raman" | none | "Whether the certificate was withdrawn wasn't looked up, because opening a message asks nobody." Look it up |

- With a certificate the words say "certificate" in place of "key".
- **"Mateo signed this…" may be said only when the key bears the sender's address.** If it bears another one, "Signed by somebody else" comes first;
  if my-mail can't tell, the sentence is "This was signed for somebody else, not for you."
- A key that wasn't compared stays so in these cases too: the details add "Nobody has compared this key yet."
- "Look it up" asks the authority that issued the certificate, only on this press. It can then tell that somebody looked; the tooltip says so: "Asks
  Example Ltd's authority over the internet." Afterwards: "Not withdrawn, looked up today at 09:41." A file that isn't the authority's, or is older
  than the one my-mail has, is no answer: then it says that it couldn't be checked, as without a connection, and "Look it up" stays. If the certificate
  was withdrawn, my-mail remembers that: it is said of every message from then on, without another press.
- **The subject is the one that was signed.** A server can write another one on a message, and beside "Signed by Priya Raman" it would be taken
  for hers. So with a good signature, and in every encrypted message, the subject inside is shown: in the reading pane and the title of its
  window, in the list, the search, the notifications and the undo toasts, in answers and in the names of saved files. Nothing is explained,
  and "Encrypted message" stands in its place only where the sender had hidden it. If the key is compared later, the subject changes at that
  moment. With any other mark the one outside stays. (2026-12-26)
- **An answer goes to those the message names inside**, where it says that, and has the subject that stands there. Whoever a server wrote in outside
  isn't in the answer. Nothing is asked or explained: the people are in To and Cc of the answer, as always.
- *Heard as*: "Signed for somebody else. Button, opens details", "Not Mateo's key. …", "Key may be withdrawn. …", "Signed, key not checked. …",
  "Signed by Priya Raman. …". The last one is without "in order", which is said only when everything was looked up.

**When a signature doesn't show who wrote it** (2026-12-24; not drawn, approved by the owner, 2026-12-24). Each of these is told in the details, and
all but the last two end with "Treat it like a message without a signature."

| Case | Marks | In the details |
| --- | --- | --- |
| The key isn't here | key "Signed, key not known" | "my-mail doesn't have the key this was signed with, so it can't tell who signed it." · Find a key… (§3.40) |
| Too weak | `warning` "Signature can't be checked" | "It was signed in an old way that can be forged today." |
| A way my-mail doesn't know | the same | "It was signed in a way my-mail doesn't know." |
| Damaged | the same | "The signature is damaged." |
| Too large | the same | "The message is too large for my-mail to check its signature." |
| Nothing can be checked on this computer | the same | "Encryption doesn't work on this computer, and without it no signature can be checked." · Encryption settings… (§3.41) |
| The key had ended | `warning` "Signed with a key that had ended" | "Mateo's key ended on 1 December, and this was signed after that. If it matters, ask Mateo, by phone and not by answering." |
| The key was withdrawn | `warning` "Signed with a withdrawn key" | below |

- **A withdrawn key has a notice too**: **"Mateo's key was withdrawn"** "It was withdrawn on 2 December. Somebody else may have it, so this signature
  doesn't count. Ask Mateo, by phone and not by answering." · Show the key. When its owner only replaced it: "It was withdrawn on 2 December, because
  Mateo no longer uses it, and this was signed after that. Ask Mateo, by phone and not by answering." Without a date the first sentence is "Mateo has
  withdrawn it." and the second begins "It was withdrawn, because".
- With a certificate the approved sentences stay ("The certificate was withdrawn by Example Ltd on 2 December.").
- **Signed, and pictures from the internet are shown** (never in encrypted mail): from the moment they are loaded the mark is "Signed, without the
  pictures", with the info icon in place of the check. In the details: "Priya signed the text. The pictures came from the internet just now and aren't
  part of it, so anybody could have changed them." A mark that warns stays as it is; it is the worse one.
- **Another sender is named inside**: under the sender's address, a `warning` icon and "Inside, this message names another sender:
  p.raman@example.net." The sender stays the one outside. The same is said where the server shows another sender than the message names. An answer
  then goes to the one who is shown, and quotes nothing that came encrypted.
- *Heard as*: "Signed, key not known. Button, opens details", and so on, never with "in order".

**Which key?** (accepted by the owner without a drawing, 2026-12-23). A sender can hide whom a message is for. When it may be several of one's keys,
the message stays closed behind a notice with the key icon: "This message doesn't say which of your keys it is for. Which one should my-mail try?"
- **The choices**: a round button and two lines for each key that is possible: "Club · alex@example.net", under it 12 `muted` "Made on 3 December
  2026", "Older key, until 1 May 2026"; where two would read alike, the last two groups of the fingerprint too (`mono`). The key of the account that
  got the message is first and chosen.
- **Try this key** (primary). One key at a time, only on a press, never one after the other by itself; a locked one asks for its passphrase first, in
  the notice of the table above.
- **It didn't open**: the key is marked "Tried", the next one is chosen, and above the choices stands "It didn't open with this key. It may be for
  another one, or damaged." After the last: "None of these keys opened it. It may be damaged." with "Bring in a key…"; the choices stay. A wrong
  passphrase isn't a try: "That isn't the passphrase of this key."
- **It opened**: the key is remembered for this message on this computer, so that it asks once.
- **Keys**: `Tab` reaches the choices as one stop, `Up` and `Down` choose, `Enter` tries. The notice doesn't take the focus from the list. *Heard as*:
  the notice, then "Club, alex@example.net, made on 3 December 2026, 1 of 3, chosen"; what came of it is announced.
- **Below 740** the button stands under the choices.

**When it stays closed** (2026-12-24; not drawn, approved by the owner, 2026-12-24). The mark is "Encrypted", and a notice stands where the text would
be. Subject, sender and date are shown as they are outside. The message counts as read.

| Case | The notice |
| --- | --- |
| The system's keyring is locked | lock: **"Unlock your keyring to read this"** "Your system's keyring keeps the passphrase of your key, and it is locked." · Unlock… (the system's own window). Closed without unlocking: "Still locked. The message stays closed until you unlock the keyring." |
| No keyring runs (Linux only) | **"This message can't be opened now"** "The passphrase of your key is in your system's keyring, and none is running. Start GNOME Keyring, KWallet or KeePassXC." · Try again |
| The keyring is open, but the passphrase isn't in it | `warning` **"Your key can't be unlocked"** "Its passphrase is no longer in your system's keyring. Bring the key in again, from its backup or from another program that has it. Without one of them its messages stay closed." · Bring in a key… |
| Encryption doesn't work on this computer | `warning` **"This message can't be opened now"** "Encryption doesn't work on this computer. The message itself is unchanged." · Try again, Encryption settings… |
| Nothing would show that it was changed | `warning` **"This message can't be opened"** "It was encrypted in an old way that doesn't show whether somebody changed it. Opening it could give its text away. Ask Mateo to send it in a newer way." · Ask Mateo to send it again |
| Encrypted with a passphrase, not for a key | **"This message can't be opened"** "It was encrypted with a passphrase, and my-mail opens only what is encrypted for your key. Ask Mateo to use your key." · Ask Mateo to send it again |
| Only GnuPG reads it | **"This message can't be opened"** "It was made in a way only GnuPG reads. Save it as a file and open it there, or ask Mateo to send it in another way." · Save as file…, Ask Mateo to send it again |
| Another way my-mail doesn't know | **"This message can't be opened"** "It was encrypted in a way my-mail doesn't know. Open it in the program that Mateo suggests, or ask for it in another way." · Save as file…, Ask Mateo to send it again |
| Too large | **"This message can't be opened"** "It is too large for my-mail to open safely. Ask Mateo to send it in parts." · Save as file…, Ask Mateo to send it again |
| Encrypted inside of encrypted, too often | `warning` **"This message can't be opened"** "It is encrypted many times over, one inside the other. Ordinary mail isn't made like that, so be careful with it." |

- The icon is the info icon where none is named. "Ask Mateo to send it again" opens a new mail with the words filled in and sends nothing by itself.
  "Save as file…" saves it as it came, still encrypted. A subject that is hidden inside stands in neither: the mail says "Re: Encrypted message",
  and the file is "Encrypted message.eml".
- There is no "Open anyway", in none of these cases.
- When the keyring is unlocked or encryption works again, the open message opens by itself, once.
- **Encrypted text in an ordinary mail** is a frame headed "Encrypted part" with the button **Open it**. What comes out stays in the frame, "Encrypted
  part · not signed" or what is so of it. In a frame that can't be opened stands the sentence of the table above, without its title.

Files that came encrypted say so ("48 KB · encrypted too") and are written to the disk readable only when they are saved or opened.

**With a screen reader** a mark is "Encrypted. Signed by Priya Raman, in order. Button, opens details". What a notice says is read as soon as the
message opens, before its text. The marks are `Tab` stops after the sender.

### 3.40 Writing signed and encrypted mail (drawn and approved on 2026-12-23, board Sec2Writing)

**Encrypt** stands beside Attach (`Ctrl+Shift+Y`): a toolbar button with a lock and a chevron; on, it has the `selection` fill and an accent outline.
It signs too. A press switches it, its chevron opens the menu (300): "Encrypt and sign", "Sign only", "Neither" (check mark) · "Always encrypt to
these people" · "What does encrypting do?", "Encryption settings…". An account without a key of its own has no such button (not drawn, approved by the
owner, 2026-12-24; it follows from what an account can't do not being shown).

**The bar** under the tools (44 or more, `pane`, `border` below, 13 `textSoft`, icon, text buttons at the right) says what is going to happen; it is
announced when it changes:

| When | Icon and words | Buttons |
| --- | --- | --- |
| On, everybody has a key | lock "Only Priya, Lena and you can read the text and files. The subject stays readable on the way." (the second sentence with a certificate; with a key the subject is hidden) | – |
| Off, everybody has a key; once for each message | lock "Mateo and Nadia can both read encrypted mail." | Encrypt, × ("Don't encrypt this message") |
| An answer to an encrypted message, switched off | warning "The message you answer was encrypted. Its text is below yours and would now go out readable." | Encrypt, Remove the quote |
| Somebody has no key | warning "my-mail has no key for Paul Novak, so Paul couldn't read this." | Find a key…, Send without encryption |
| Bcc | lock "All 8 can read it. Priya gets a separate copy, so nobody sees that Priya got it." | – |

- The chips have a lock, or a `warning` sign; read as "Paul Novak, no key, can't read this encrypted".
- **Never by itself**, with two exceptions: the answer to an encrypted message, and people marked "Always encrypt".
- **Nothing goes out readable by accident**: while a key is missing, Send sends nothing and moves the focus into the bar. "Send without encryption" is
  a decision of its own.
- **Mails about meetings can't be encrypted** (approved by the owner without a drawing, 2026-12-25): the programs that read them expect them open. So
  none goes by itself to somebody marked "Always encrypt". Where the user answers an invitation by mail, or presses "Send it by mail", nothing is sent
  before a dialog (as the other confirmations): **"Send this without encryption?"** · "You always encrypt to Mateo Silva, but mails about meetings can't
  be encrypted." · "Send anyway" (`negative`), **Don't send**, which has the keyboard; `Esc` is Don't send too, and the answers have the
  keyboard again. It stands where it was asked for: over the
  reading pane, in the message's or the event's own window. Several people: "… to Mateo Silva and Lena Fischer, but …", more than three "… to Mateo Silva,
  Lena Fischer and 2 more, but …". When nobody can find out whether they are marked, they count as marked: "my-mail can't find out whether you always
  encrypt to Mateo Silva, and mails about meetings can't be encrypted." The yes is for these people and this mail alone. For a moment after it opened
  "Send anyway" does nothing, so that a double click on Accept can't answer it. What my-mail would have written by itself is in §3.29.
- Drafts of such a message are saved encrypted for oneself, here and at the server; so is what was sent. On another computer with the same key such a
  draft opens for writing as any other, with Encrypt on. At Microsoft one that is larger than about 3 MB stays on this computer, as its save state says;
  so does one that is only signed.

**Further bars** (2026-12-24; not drawn, approved by the owner, 2026-12-24). All have the `warning` sign, and Send stops at each but the last two: it
sends nothing and moves the focus into the bar.

| When | Words | Buttons |
| --- | --- | --- |
| Some have only certificates, the others only keys | "Priya has a certificate and Mateo a key. One message can't be encrypted for both, so write to them separately, or find a key for Priya." (named is the side with fewer people; more than one: "Priya and Lena have certificates, Mateo has a key. …") | Find a key…, Send without encryption |
| The same, with oneself | "Priya has a certificate, and your account has a key. One message can't be encrypted for both." | Find a key…, Send without encryption |
| A key that took the place of a compared one, or came by itself with a mail where another key was already: whoever writes a mail chooses the key in it | "Mateo has a new key that nobody has compared. If it isn't Mateo's, somebody else could read this." | Compare the key…, Encrypt with it anyway |
| Too large at Microsoft; said while files are added | "Too large to encrypt: Microsoft takes about 2 MB of files in an encrypted message." | Remove a file (the focus goes to the files), Send without encryption |
| The keyring is locked, or one's key | "To encrypt, my-mail needs your system's keyring, and it is locked." · "To encrypt, unlock your key." Encrypt stays off until it is | Unlock… (one's key: the passphrase as in §3.39) |
| No keyring runs | "To encrypt, my-mail needs your system's keyring, and none is running." | Try again |
| Encryption doesn't work on this computer | "Encryption doesn't work on this computer, so this can't be encrypted." | Encryption settings…, Send without encryption |
| The draft can't be saved encrypted | "Your latest changes aren't saved: my-mail can't encrypt this draft now, and doesn't save it readable. They are only in this window, so keep it open." The save state says "Couldn't save"; it is tried again by itself | Try again |
| A readable version is still at the server, after Encrypt was switched on | "An earlier version of this draft, not encrypted, is still in Drafts at Microsoft. my-mail removes it as soon as it can." | – |

**The quote in an answer** to an encrypted message (2026-12-24; the first case drawn 2026-12-24, approved by the owner, 2026-12-24, board Small2; the
others not drawn, approved by the owner, 2026-12-24), as a notice above it:

| Case | Words | Buttons |
| --- | --- | --- |
| Nobody signed it; once, and the answer is encrypted | `warning` **"Is this from Mateo?"** "Nobody signed this message, so it isn't certain that Mateo wrote it. Your answer shows its text to whoever sent it. If you aren't sure, leave out the quote." | **Leave out the quote**, Keep it |
| It isn't certain whose signature it is, another sender is named inside, or only a part was encrypted | info "The encrypted text was left out of your answer. It isn't certain that Mateo wrote it, and the answer could show it to somebody it wasn't written for." | – |
| The answer can't be encrypted, as the account has no key | info "The encrypted text was left out, because this answer goes out readable." | – |

**More of these sentences** (2026-12-25; not drawn, approved by the owner, 2026-12-25):

| Case | Words |
| --- | --- |
| Many can read it, off | "Mateo, Lena and Priya can all read encrypted mail." · "All 5 can read encrypted mail." |
| Several in Bcc | "… Priya and Lena get separate copies, so nobody sees that they got it." |
| Several without a key | "my-mail has no key for Paul Novak, Lena Fischer and 2 more, so they couldn't read this." |
| Several new keys | "Mateo and Lena have new keys that nobody has compared. …" · Encrypt with them anyway |
| One's own account has the certificate | "Mateo has a key, and your account has a certificate. One message can't be encrypted for both." |
| The account's only key is gone | "This account has no key, so this can't be encrypted." |
| One's own key is over | "Your certificate ended on 1 December, so this can't be encrypted." ("was withdrawn on …", "may have been withdrawn", "isn't for mail") · Encryption settings…, Send without encryption |
| Only signed | the same with "To sign, …" and "signed"; the button is "Send without signing" |
| Too large anywhere but at Microsoft | "Too large to encrypt." |
| The chip of somebody who can | read as "Priya Raman, can read this encrypted" |
| In the Outbox | "Someone this goes to can't get encrypted mail at the moment" "A key changed or ended after you pressed Send. Edit shows whose it is." · Edit, Try again |
| In the Outbox | "Not sent: your key or certificate has ended" "It was to go out signed or encrypted. Get a new one, or send this without it." · Edit, Encryption settings… |
| Under "Unlock your key to send this" | "It was to go out encrypted. Once your key is open, the message goes by itself." |
| Short, in the Outbox | "your system's keyring is locked" · "no keyring is running" · "your key is locked" · "your key can't be unlocked" · "your key or certificate has ended" · "someone this goes to can't get encrypted mail at the moment" · "encryption doesn't work on this computer" |
| "Always encrypt" wasn't kept | toast "Couldn't change who you always encrypt to." |

**"What does encrypting do?"** (dialog, 404, padding as the other small ones; not drawn, approved by the owner, 2026-12-25): "Only the people it goes to, and you, can
read the text and files. It is signed too, so they see that it is from you and that nobody changed it.", then "What it can't do" with the limits of
§3.41, and Close.

In a narrow window Encrypt is the lock alone with its chevron, and the lock's tooltip has its name and keys.

**An answer to a message that hides its subject** says "Re: Encrypted message" (or "Fw:") wherever others could read the real one: without Encrypt, and
with S/MIME. It has the real subject as soon as it goes in a way that hides it, too. What the user types there while it can be read is kept.

**While my-mail can't find out whether somebody is marked "Always encrypt"**, Encrypt goes on by itself and Send waits, with the bar that says what is wrong.

**my-mail was closed while Send still waited to know whether a mail goes encrypted** (approved by the owner without a drawing, 2026-12-25): the mail
isn't sent and is a draft again. At the next start a toast with the warning icon says so, once, and stays until it is answered: "“Lunch” wasn't sent:
my-mail was closed before it knew whether to encrypt it. It is in Drafts." · **Open**. Without a subject: "A message wasn't sent: …". Of several, one is
told at each start, as a toast takes the place of the one before.

**A draft that another program encrypted** isn't opened for writing (approved by the owner, 2026-12-25): "This draft was encrypted by another program, so my-mail
can't open it for writing.", as an error toast. One that another program signed is opened as a copy, and the original stays.

**"Find a key…"** (dialog, 540, padding 20 22): "Find a key for Paul Novak", "Asking tells these places that you are looking for
paul.novak@example.com.", three rows: "Messages from Paul" ("Looked through: no key"), "example.com, and keys.openpgp.org" ("Their own mail server
first, then the public list") with **Look**, "A file they gave you" ("Key or certificate: .asc, .gpg, .cer, .pem") with **Choose…**; at the foot "Ask
Paul for the key" and Close. **Nothing is asked anywhere before "Look" is pressed.** Then "Found a key for Paul Novak at example.com" with "Use it",
or "No key found. Ask Paul for it.", which is said only when every place answered (below). The mail that asks has the subject "Your key for encrypted
mail" and the text "Hi Paul, I'd like to write to you encrypted. Could you send me a signed message, or your public key as a file? My own key comes
with this message."

**A place that doesn't answer is not "no key"** (2026-12-23; not drawn, approved by the owner, 2026-12-24). The row says so with the info icon, in
`textSoft`; **Look again** takes the place of Look, and "Ask Paul for the key" stays. It is announced.

| Case | Words |
| --- | --- |
| One didn't answer, the other has none | "keys.openpgp.org has no key for Paul. example.com didn't answer, so there may still be one." (or the other way round) |
| Neither answered | "Neither example.com nor keys.openpgp.org answered. There may still be a key for Paul." |
| Asked too often | "keys.openpgp.org was asked too often. Look again in a few minutes." |
| An answer that is none | "example.com sent an answer my-mail can't use. There may still be a key for Paul." |
| A key was found, one place didn't answer | the offer as above, and under it "example.com didn't answer." |

**A key was found, but it is over** (2026-12-23; not drawn, approved by the owner, 2026-12-24). It is never offered. The row says so with the info
icon in `textSoft`, and "Ask Paul for the key" is the way on:

| Case | Words |
| --- | --- |
| It has ended | "Paul's key at example.com ended on 1 December. Ask Paul for a newer one." |
| It was withdrawn, at one place at least | "Paul's key was withdrawn on 1 December, says keys.openpgp.org. Ask Paul for the new one." (without the date when there is none). No other copy of this key is offered |
| It isn't for encrypting | "Paul's key at example.com can't be used for encrypted mail. Ask Paul for another one." |
| It ended at the domain, and the list has the same key renewed | **the renewed copy is offered**: "Found a key for Paul Novak at keys.openpgp.org", under it "Renewed until 1 December 2028. The copy at example.com is older and ended on 1 December." · Use it |
| The same, but it can't be told which copy is newer | "Paul's key at example.com ended on 1 December. keys.openpgp.org has a copy that hasn't ended, and my-mail can't tell which is newer. Ask Paul." Nothing is offered |

- A renewal is signed with the key itself, so where it was found doesn't matter, only that it is the later word. A withdrawal counts wherever it
  stands.
- A renewed key is the same key: one that was compared stays compared. One that is known already and is over shows it in People's keys ("Ended on 1
  December").

**It didn't work**: the message stays, whole and unsent, with a notice over its text: "Not sent: your certificate has ended" ("Your certificate for
alex.morgan@example.com ended on 14 December. Get a new one from your company, or send this without signing.", Bring in a certificate…, Send without
signing); "Mateo can't get encrypted mail at the moment" ("Mateo's key ended on 1 December. my-mail asks for a newer one before you send.", Look for a
newer key). Toast: "Couldn't find a key for Paul Novak. The message is kept in Drafts." (Open).

**It waits in the Outbox** (2026-12-24; not drawn, approved by the owner, 2026-12-24), under "Needs you", never sent readable instead:
- "Unlock your system's keyring to send this" "It was to go out encrypted, and the keyring with the passphrase of your key is locked. Once it is open,
  the message goes by itself." · Unlock…
- "No keyring is running, so this can't be sent" "It was to go out encrypted, and your key needs the keyring. Start GNOME Keyring, KWallet or
  KeePassXC, and the message goes by itself." · Try again
- "Unlock your key to send this", with the passphrase as in §3.39, for those who chose to be asked.
- "Encryption doesn't work on this computer, so this can't be sent" "The message is kept as it is." · Try again, Edit
- "Your key can't be unlocked, so this can't be sent", with the words of §3.39 · Bring in a key…, Edit

### 3.41 Settings → Encryption, and keys (drawn and approved on 2026-12-23, board Sec3Keys)

**The page** (it scrolls): "Encrypted mail can be read only by those it is for. Each account needs a key of its own." A row for each account: "Work ·
alex.morgan@example.com" / "Certificate from Example Ltd, until 4 March 2028" (Manage); "Your own key, made on 3 December 2026 · backup saved"
(Manage); "No key yet: encrypted mail can't be written or read" (**Set up…**). *When writing*: the switch "Sign every message" ("Others see that it
comes from you. Some programs show a file “signature.asc”. Until it is sent, a signed draft stays on this computer.", off) and "Offer to encrypt when
everybody can read it" (on). With the first on, a message from an account with a key is signed by itself; the menu beside Encrypt says so ("Sign only"),
Encrypt itself is off and a second press goes back to signed, as "Send without encryption" does. When the key can't be used, Send stops at the bar with "Send
without signing", or "my-mail can't look at your keys now, so this can't be signed." (Try again, Send without signing). "Neither" in the menu counts for that
message. Mails about meetings are never signed. With the second off, the bar with "Encrypt" doesn't come; everything else stays. *On this computer*: "Ask for
the passphrase" (Never, After 15 minutes, When my-mail starts, Every time; "Otherwise the keyring of your computer keeps it"); the switch "Find
encrypted mail by its text" (off); "People's keys" with their number and Show.

**"What it can't do"** opens under "What does encrypting do?" and once with the first key: "Hide who wrote to whom, when, and how much. Mail servers
need that." · "Hide blind copies from your own mail server. The copy in your Sent folder can name them too." · "Hide the subject in every program. With a key it is hidden, with a certificate it isn't." · "Protect what the others do with it. They
can pass it on." · "Help when a key is lost. Without its backup, encrypted mail stays closed, for my-mail too." · "Be found by its text, unless you
allow that here." · "Be read on your phone or in the browser, unless your key is there as well." · "What you wrote before you switched Encrypt on may
stay on this computer's disk for a while, though my-mail deletes it." · "Mails about meetings, such as invitations and
answers, can't be encrypted." (the last two approved by the owner without a drawing, 2026-12-25)

**The first key**, three steps in a dialog (404 × 440, radius 12, padding 24, title 18/600, buttons at the bottom):
1. "Encryption for Club", "How do you want to start?", two choice cards: "Make a new key" ("For private mail. Ready in a moment, costs nothing.") and
   "I have a key or certificate" ("From another program, another computer or your company: .asc, .gpg, .p12, .pfx"); "Companies often use
   certificates. Ask yours before you make a key for work." **Continue**, Cancel. A key made here is OpenPGP, a company's certificate S/MIME.
2. "Save the backup", "Your key is ready. Save it now, on something other than this computer.", a `warning` notice "If this computer breaks and there
   is no backup, nobody can open your encrypted mail again.", "Passphrase for the backup" and "Again" ("At least 12 characters. Write it down on
   paper."), **Save the backup…**, "Later" (reminds after a week, then every month).
3. "Club can use encryption", "Backup saved as alex-club-key.asc", "Others need your public key to write to you encrypted. It is no secret.", the
   check boxes "Send it along with my messages" (on; "Unseen, in every signed or encrypted message from this account.") and "Put it on the public list" (off;
   "keys.openpgp.org: anybody who knows your address can find it. They ask you by mail first."), **Done**.

**A passphrase that is easy to guess** (2026-12-23; not drawn, approved by the owner, 2026-12-24). Where one chooses a passphrase, for the backup or
one's own key, being long isn't enough. The line under the first field then gives way to one in `negative` (12, like "At least 12 characters."), and
nothing is saved until it is changed:

| What was typed | The line |
| --- | --- |
| the same character or the same few again and again ("aaaaaaaaaaaa", "abcabcabcabc") | "Repeating the same characters is easy to guess. Use four or five words that don't belong together." |
| nothing but a plain run ("123456789012", "abcdefghijkl", a row of the keyboard) | "A plain run is easy to guess. Use four or five words that don't belong together." |
| a common word with digits or signs round it ("password1234") | "A common word is easy to guess. Use four or five words that don't belong together." |
| one's own address or name, and fewer than 12 characters beside it | "Your own address or name is easy to guess. Use four or five words that don't belong together." |
| digits alone, fewer than 20: a phone number, a date ("+90 532 748 19 62"; 2026-12-26) | "A number alone is easy to guess. Use four or five words that don't belong together." |

It comes when the field is left or the button is pressed, never while one types, and goes as soon as it no longer holds. The button then moves the
focus into the field. It is announced and is the field's description. Only these are looked for, on this computer; there is no meter, because my-mail
can't measure how good a passphrase is.

**A file from elsewhere**: "Bring in a certificate", the file with "Certificate with its key", "Password of the file" ("That isn't the password of
this file."; "Your company, or the program that made the file, gave you the password."), **Open**, Cancel.

**When a key file can't be used, or not all of it** (2026-12-23; not drawn, approved by the owner, 2026-12-24). What went wrong stands under the
file's name in `negative`, with **Choose another file…**; what was left out comes after the key was taken, as a notice with the info icon. Both are
announced.

| Case | Words |
| --- | --- |
| Damaged or altered | "This file is damaged, or was changed after it was saved. Save it again in the program it comes from." |
| Far too large, or its password would take far too long to try | "This file asks for far more than a key needs, so my-mail stopped. Nothing was taken from it." |
| A key of a kind my-mail can't use | "my-mail can't use this kind of key (DSA)." (without the brackets when the kind has no name) |
| A certificate file protected in an unknown way | "This file is protected in a way my-mail doesn't know. Save it again in the program it comes from." |
| The private key is kept elsewhere | "The private key isn't in this file. It is kept somewhere else, perhaps on a smart card." |
| Parts of a key left out | **"Your key is here, without one of its parts"** "my-mail can't use that part (ElGamal). A backup made here doesn't have it, so keep the old file." ("without 2 of its parts") |
| Keys in a certificate file left out | **"1 key was left out"** "Its certificate isn't in the file.", "Its kind isn't for mail (DSA)." or "It is damaged, or its length isn't right for a key." Then "Keep the old file." When nothing else was in it: **"No key could be taken from this file"** with the same reasons |
| The part for renewing is kept elsewhere | "This key can't be renewed or withdrawn here, because the part for that is kept somewhere else. Do it there, then bring the key in again." It stands in Manage too, where Ends has no Change |
| The part that opens mail is kept elsewhere, or one of several | **"Not all mail for this key can be read here"** "The part that opens it is kept somewhere else, perhaps on a smart card. my-mail doesn't give this key to others and doesn't use it for mail to you." · Bring in the whole key… In the account's row: "Key without the part for reading mail" (Manage) |
| The part that signs is kept elsewhere | "This key can't sign here, because the part for that is kept somewhere else." · Bring in the whole key… |
| A backup of a key that isn't all here | under "Save again…": "Not the whole key: one part is kept somewhere else." |

**Comparing**: "Is this Mateo's key?", "Call Mateo and read the ten groups to each other. They see the same in their program, under “fingerprint”.",
ten groups of four in two lines (`mono` 17), "Don't ask by mail: whoever sent a wrong key would answer that too." **They match**, "They don't", Later.
The groups are read letter by letter.

**A key of version 6** has sixteen groups (2026-12-23; not drawn, approved by the owner, 2026-12-24): "Call Mateo and read the sixteen groups to each
other. They see the same in their program, under “fingerprint”." They stand in **four lines of four groups** (`mono` 17), at every width, so that
nobody loses the line on the telephone; ten groups stay two lines of five. "Another program may group them differently. The letters and digits are the
same." (12 `muted`). In a narrow window and at 150 % text both forms fit without another break; only the buttons wrap. A screen reader reads line by
line: "Line 1 of 4: 3, F, A, 9. …". "Show the key" and "Show both keys" use the same lines.

**One's own key** (Manage): Made (Show the key), Backup (Save again…), Ends ("3 December 2028. my-mail renews it before.", Change), Older keys ("1,
for reading old mail", Show), **Remove…**, Close. **Removing asks**, as nothing can bring it back: "Remove the key for Personal?", "At least 214
encrypted messages can be read only with this key. There may be more that you haven't opened here. Without it they stay closed, on this computer and
everywhere else.", "A backup was saved on 3 December. my-mail can't see whether you still have it." **Keep the key** (primary, focused), "Save a
backup…", Remove (`negative` text).

**The number is never the whole one** (2026-12-26; it replaces the exact number of the board, and the words of 2026-12-24 for when not every message is on
this computer): a message that was never opened here doesn't say which key it needs, wherever it lies, so the question always says "At least". For one:
"At least 1 encrypted message can be read only with this key. There may be more that you haven't opened here. Without it, it stays closed, on this
computer and everywhere else." With none found: "my-mail found no message that needs this key, but there may be some that you haven't opened here."
Each key counts what was opened with it, older ones for themselves. The question is there at once and doesn't wait for the number: until it comes, or when
it can't be read, it says "Without its backup, encrypted mail stays closed, for my-mail too." When it comes only that sentence changes, the keyboard stays
on "Keep the key", and a screen reader hears the new sentence.

**The passphrase is gone from the keyring** (2026-12-24; not drawn, approved by the owner, 2026-12-24): in the account's row, with `warning`, "Your
key can't be unlocked: its passphrase is no longer in your system's keyring." · Bring in a key…

**Reminders** are bars over the list, one at a time: "There is no backup of your key for Club. If this computer breaks, encrypted mail is lost." (Save
the backup…, In a month: the first one comes a week after the key was made, and then one every month until there is a backup); "Your certificate for Work ends in 30 days. Ask your company for a new one. The old one stays, for old mail." (Bring in a
certificate…).

**"Find encrypted mail by its text"** shows its price when it is switched: "Off: search finds encrypted messages by sender, date and subject.", "On:
it finds them by their words too. Whoever can open your files on this computer could then read them.", "Switching it off deletes the kept text at
once."

**What it finds** (2026-12-24; not drawn, approved by the owner, 2026-12-24). Under "On:" stands also "Only messages you have opened since then are
found by their words." While it goes the switch is off and its line says "Deleting the kept text…"; when it can't be switched on it stays off, with
"Couldn't switch this on. The disk may be full. Try again." in `negative` (2026-12-25). When the kept text can't be
deleted, the switch stays on and says in `negative`: "Not all of the kept text could be deleted, so this is still on. The disk may be full. Try
again."

**People's keys** (a page inside this one, Back above its title): "Search people", "Add from a file…", a row for each: avatar, name, address, and at
the right the state: check "Vouched for by Example Ltd", "Compared on 9 November"; key "Not compared"; `warning` "New key, not compared", "Ended on 1
December". "Keys come here by themselves from signed messages. They are also on each person's card in Contacts." One person: "New key" ("First seen
today at 09:41", Compare…), "Older key" ("Compared on 20 October, used until 3 December", Show), the switch "Always encrypt to Mateo", "Until you
compare the new key, my-mail asks before it encrypts to Mateo.", "Save as a file…", Remove.

**Around People's keys** (2026-12-25; not drawn, approved by the owner, 2026-12-25). The list is one Tab stop: the
arrows, Home, End and the page keys move, Enter opens a person, Delete takes a company's trust back. Nothing on these pages asks a server.

| Place | Words |
| --- | --- |
| One key only | "Key" or "Certificate" in place of "New key" and "Older key"; with several certificates "New certificate", "Older certificate" |
| The row in Encryption | "1 person", "Nobody yet" |
| Nobody's key is here | "Nobody's key is here yet" |
| A search finds nobody | "Nobody matches “paul@example.com”."; for a whole address also **Find a key…**, which opens the panel of §3.40 |
| One person | **Find a key…** beside "Save as a file…", the same panel |
| A key that is over | "Withdrawn on 1 December", "Withdrawn", "May have been withdrawn", "Can't be used for encrypted mail" |
| A key that was refused | "Not Mateo's key" and "Compare again…", as in §3.39 |
| Removed, with Undo in the toast | "The key of Mateo Ortiz was removed", "The keys of Mateo Ortiz were removed", "Example Ltd is no longer trusted" |
| Added from a file | "The key of sam@example.org is here. Nobody has compared it yet.", "3 keys are here. Nobody has compared them yet.", "This certificate is trusted already."; whose couldn't be used stands under the field in `negative`, three reasons, then "And 2 more." |
| The refused key again | "You compared the key in this file, and it wasn't the one Mateo has." |
| Saved | "The key was saved", "The key couldn't be saved.", "The key couldn't be saved: the disk is full." |

"Remove" takes away every key of this person and leaves "Always encrypt to Mateo" as it is, so nothing goes out readable because of it.

**An answer belongs to the dialog that asked** (2026-12-25; the words of these toasts approved by the owner, 2026-12-25). What fails is said in
its own dialog. When that is closed, a toast says what it was, whatever is open by then: "It couldn't be saved that this isn't Mateo's key. The disk
is full.", "… that this is Mateo's key. …", "… that you trust Example Ltd's certificate. …". A key that was refused counts as refused until my-mail
ends, also when that couldn't be saved. "Trust Example Ltd's certificate?" never takes the place of an open dialog: it comes when that is closed.

**A damaged file with keys** (2026-12-25; not drawn, approved by the owner, 2026-12-25). When my-mail can't read all of the file its keys are in,
it goes on with what it could read and keeps the damaged file. It never deletes one by itself.

| Where | Words |
| --- | --- |
| On the page, as long as the file is there: a notice with the info icon, under the one below | **"A damaged file with keys is kept"** ("2 damaged files with keys are kept") "my-mail couldn't read all of it and went on with what it could. If a key is missing here, bring it in from its backup before you delete the file." · **Bring in a key…** · Show the folder · Delete the file… |
| Before it is deleted | **"Delete the damaged file?"** "If a key was only in this file, nobody can bring it back, and mail for it stays closed. Look first whether all your keys are here." **Keep the file** (primary, focused), Delete it (`negative` text) |
| It couldn't be deleted: in the same dialog, in `negative` | "The damaged file couldn't be deleted. Another program may have it open. Try again." |
| In place of the question before a key is removed, while such a file is there | **"The key can't be removed yet"** "It may also be in a damaged file that my-mail keeps. Delete that file first, then remove the key." **Show it** (to the notice, primary, focused), Close |
| A key that drafts, or messages waiting to be sent, are encrypted for, and no other key of the account can take its place (not drawn, approved by the owner, 2026-12-25) | after "Remove", in the same dialog: **"Remove this key?"** "2 drafts and messages waiting to be sent are encrypted for this key alone. Without it nobody can open them again, not even you." ("A draft or message waiting to be sent is encrypted for this key alone. Without it nobody can open it again, not even you.") **Cancel** (primary, focused), Remove anyway (`negative` text). When another one needs the key by then, it asks again with the new number and the keyboard on Cancel. While a draft is still being encrypted it isn't known what would be lost: the key stays, and "Try again in a moment." stands in the dialog. A draft that Undo still brings back counts. With another key of the account they are encrypted for that one, and nothing is asked. If the dialog was closed before the answer: the key stays, and a toast says "The key can't be removed yet." |

When the file was replaced, or another came or went, before the answer, nothing is deleted: "Try again in a moment." stands in the dialog, which then asks
about what is there now, with the keyboard on "Keep the file".

With several the same sentences speak of files: "Delete the 2 damaged files?", "Keep the files", "Delete them". Show and Delete work also
when encryption doesn't.

**When encryption doesn't work on this computer** (2026-12-24; not drawn, approved by the owner, 2026-12-24). At the top of the page a notice with the
`warning` sign: **"Encryption doesn't work on this computer"** "The part of my-mail that opens, signs and encrypts messages couldn't start. Your keys
are still here. Other mail works as always, and nothing is sent readable in place of encrypted." · Try again, and "Details", closed at first, with the
technical reason and Copy details. "Set up…" and what else needs that part rest until it works; Show and Remove stay.

**Trusting a company's certificate** (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small2). Where a signature says "Nobody known vouches
for this certificate.", its details have "Trust your company's certificate…", and "Add from a file…" on People's keys takes the same file. After the
file was chosen my-mail asks, as this counts for many people at once: **"Trust Example Ltd's certificate?"** "my-mail then trusts every certificate
Example Ltd has issued: who signed, and who can read what you encrypt. Do this only if your company gave you this file, and compare the groups with
the ones it tells you." Then the sixteen groups of its SHA-256 fingerprint, in four lines of four, as for a key of version 6. **Don't trust it**
(primary, focused), Trust it. It then stands on People's keys as "Example Ltd · Trusted by you on 24 December" with Remove, which can be undone. A
file that is no such certificate: "This certificate can't vouch for others. Ask your company for the one that does."

**Not in the first release**, and the page says so: smart cards and security keys; keys that live in GnuPG (bring them in from a file); Microsoft's
own encryption, which opens in the browser; certificates from a company's directory. At the foot of the page, 12 `muted`: "my-mail can't use smart
cards, security keys or keys that stay in GnuPG; a key saved as a file can be brought in. Microsoft's own encryption opens in your browser, and
certificates aren't looked up in your company's directory." (Written with the owner's agreement, 2026-12-24.)

### 3.42 Settings → Rules (drawn and approved on 2026-12-23, boards Rul1Rules and Small1Corrections)

Between Mail and Calendar. One account at a time (drop-down at the left), **New rule…** (primary, 32) at the right. **A rule is a sentence**: rows of
60 with the grip, the name 14/500, "From Green Line Travel · move to Travel" 12 `muted`, More (Edit, Run now on the Inbox…, Move up, Move down,
Delete) and a switch. The order counts and is changed by dragging or `Alt+Up` and `Alt+Down`. Under the list "From top to bottom, for each new
message. These run at Microsoft, also when your computer is off." and "Where do rules run?".
- A rule whose folder is gone has a `warning` line, "The folder Newsletters is gone. Mail stays in the Inbox."
- One made elsewhere that my-mail can't show in full has a lock in place of the grip and "On" in place of the switch: "Made in Outlook · forwards
  mail. It can be changed only there." my-mail makes **no forwarding rules**.
- None: "No rules for Personal", "A rule sorts new mail for you. The quickest way: right-click a message and choose “Always do this with such
  mail…”.", New rule….
- "You're offline. Changes to rules at Microsoft are sent when you're back." · "Your company doesn't allow changing rules from other programs. You can
  see them here." · "Google didn't take the rule Rowing." (Try again, Edit).
- At Microsoft, always: "Rules that are switched off in Outlook, or are for mail you send, aren't shown here. Changing a rule can delete them." with
  "Read more".

**Where rules run** (a note, 368): "Microsoft 365, Outlook.com", "At Microsoft. Always, and for your phone too."; "Gmail, Google Workspace", "At
Google. What Google can't do runs on this computer."; "Every other account", "On this computer, while my-mail is running. Mail that came meanwhile is
sorted at the next start."; "Rules look at new mail in the Inbox. Junk is sorted out before, and stays so."

**Rules at Google** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24). A filter there has no name, no switch and
no order.
- **The name** is kept on this computer beside the filter. Without one, the sentence takes its place ("From Green Line Travel · move to Travel",
  14/500), and there is no second line.
- **Switching off** deletes the filter at Google and keeps the rule here, off. Switching on makes it there again; if Google doesn't take it, the
  switch goes back to off with "Google didn't take the rule Rowing." While a rule is off, a line stands under the list (12 `muted`): **"Rules that are
  off are only on this computer. Switched on, they are made at Google again."**
- **Under the list**, in place of "From top to bottom, …": "For each new message. These run at Google, also when your computer is off." If some can't
  run there, their second line ends with "· on this computer", and under the list stands: "For each new message. Rules marked “on this computer” run
  only while my-mail is running, the others always, at Google." If all of them are such: "For each new message, while my-mail is running on this
  computer."
- **"Where do rules run?"** has for Google one sentence more: "At Google. What Google can't do runs on this computer. Names, and rules that are off,
  are only on this computer."
- **The editor** says "Runs on this computer, while my-mail is running." in place of "Runs on this computer.", for every account. The notice names
  what Google can't do; its button takes that line away (Remove this line):

| In the rule | The notice, each followed by "So this one runs on this computer, while my-mail is running." |
| --- | --- |
| a second label | "Google can give only one label in a rule." (approved; Take one label away) |
| words in the text | "Google can't look only in the text of a message." |
| a category, the importance, a kind of mail | "Google's rules don't know categories." · "… don't know how important a message is." · "… don't know kinds of mail." |
| only to me | "Google's rules can't tell whether a message is only to you." |
| anything else | "Google's rules can't do this." |

**The editor** (dialog, 580, radius 12, padding 20 22): "New rule for Work"; Name; "When a message fits" with "all of these" or "one of these", a line
for each condition (what, how, which; ×) and "Add a condition", "Add an exception" ("Except when"); "Do this" with a line for each action and "Add an
action"; the check box "Then no other rule"; a box "Also for the 18 messages already in the Inbox" (off at first) with "Show them"; **Save**
(`Ctrl+S`), Cancel, and at the right where it will run, which changes while one edits: a cloud and "Runs at Microsoft, also when your computer is
off.", or "Runs on this computer."
- Actions: move, copy, label or category, flag, mark as read, mark as important, delete (to Deleted, never for good).
- When the server can't do it: a notice with the reason and a way back, "Google can give only one label in a rule. So this one runs on this computer,
  while my-mail is running." (Take one label away). my-mail never moves a rule to this computer without saying so. At Google there is no order, so the
  grip and "Then no other rule" aren't there.
- What the user doesn't touch stays as the rule had it, to the last letter: **Save** without a change writes nothing, also where the rule has a
  mistake (it never fitted anything, and must not begin to), and a change writes that line alone. A rule on this computer that ended the others when it
  was opened keeps "Then no other rule" for a Google account too, so that it can be taken out.
- Mistakes under the line: "Write what the subject has, or remove the line." `Esc` leaves with "Changes discarded" (Undo).
- "Show them" lists what it would catch: "Fitting now: 18 in the Inbox", four of them, "and 14 more".

**From a message**: "Always do this with such mail…" in its menu opens a short form (404): "Mail like this one", the check boxes "From Green Line
Travel" (on) and "Subject has “booking”", "Move to", "And the 18 already here" (on: one just looked at such a message), **Make the rule**, "More…"
(the whole editor, filled in), Cancel. Toasts: "Rule made. 18 messages moved to Travel" (Undo takes back both), "Sorting 1,240 messages… 38%" (Stop),
"Sorted 1,238 messages. 2 couldn't be moved." (Show), "Deleted the rule Old newsletter" (Undo).

**Before the first change at Microsoft**, once for each account, at every way to change a rule: a question (480), "Rules in Outlook may be lost",
"Microsoft warns that changing rules outside Outlook can delete two kinds of rules. my-mail isn't shown them, so it can't keep them for you:" "rules
you switched off in Outlook on a computer", "rules for mail you send", "Never made rules in Outlook on a computer? Then this doesn't concern you.", a
notice "To keep them, save them in classic Outlook first: File, Manage Rules & Alerts, Options, Export Rules. The new Outlook can't save rules."
**Cancel** (focused) and "Change rules". Whether it really happens through Microsoft Graph is not documented and has to be tried; until then we warn.

**With a screen reader**: "Travel, rule 1 of 5, from Green Line Travel, move to Travel, on"; "Travel is now second of 5".

**Conditions the board doesn't show** (approved without a drawing, 2026-12-24). A rule made elsewhere can have them; the sentence
names them so:

| About | Words |
| --- | --- |
| Text | "sender has “…”", "recipients have “…”", "subject has “…”", "text has “…”", "subject or text has “…”", "headers have “…”" |
| To whom | "to me", "with me in Cc", "to me or with me in Cc", "only to me", "not to me" |
| Importance | "not important", "of normal importance", "important" |
| Privacy | "not marked as private", "marked as personal", "marked as private", "marked as confidential" |
| Kind | "requests for approval", "mail forwarded automatically", "automatic replies", "encrypted mail", "invitations", "answers to invitations", "mail that came back", "mail with restricted permission", "read receipts", "signed mail", "voicemail" |
| Size | "between 10 and 500 KB", "larger than 500 KB", "smaller than 500 KB", "of any size" |
| Other | "in category …", "with files", "flagged by the sender", "every message", ", except …", "then no other rule" |

**Words without a board** (approved by the owner without a drawing, 2026-12-25): the fields of the editor and the messages around it.

| Where, and when | Words |
| --- | --- |
| Editor, first field of a condition | From · To or Cc · Subject · Text · Subject or text · Category (Label at Google) · With files · Importance · To me · Kind of mail · Size · Headers · Privacy · Flagged by the sender |
| Editor, second field | is · has · have · at least · at most · between |
| Choices: importance | Important · Normal · Not important |
| Choices: to me | To me · With me in Cc · To me or with me in Cc · Only to me · Not to me |
| Choices: kind of mail | Invitations · Answers to invitations · Automatic replies · Mail forwarded automatically · Mail that came back · Read receipts · Requests for approval · Signed mail · Encrypted mail · Mail with restricted permission · Voicemail |
| Choices: privacy | Normal · Personal · Private · Confidential |
| Actions of a rule made elsewhere | Mark as of normal importance · Mark as not important |
| Hints in empty fields | name@example.com, another@example.com · One or more words, with commas between them · KB · 100 and 5000 KB · Choose a folder · Choose a category · Choose a label |
| Editor, no condition is left | Without a condition, the rule is for every message. |
| After Save, under an empty line | Write who it is from, or remove the line. · Write who it is to, or remove the line. · Write what the text has, or remove the line. · Write what the subject or the text has, or remove the line. · Write what the headers have, or remove the line. · Write how large it is, or remove the line. · Choose a category, or remove the line. · Choose a label, or remove the line. · Choose a folder, or remove the line. · Choose a folder. (short form) |
| After Save, "is" with something that is no address | Write a whole address, or choose “has”. |
| After Save, two actions that move or delete | A message goes to one place only. Remove one of the lines. |
| After Save, no action | Choose what happens with the message. |
| A rule this computer can't run, for an account whose server runs none | This computer can't do this, so the rule can't be saved. |
| Notice in the editor at Microsoft, before the approved "So this one runs on this computer, while my-mail is running." | Microsoft's rules can't do this. |
| Title of the editor for a rule that exists | Rule for Work |
| Under a rule: changed in Outlook at the same time | It was changed somewhere else at the same time. This is what it says now. |
| Under a rule: the server kept something else than was asked | Microsoft made something else of it. This is what it says now. |
| Under a rule: its folder is gone and nobody knows the name | Its folder is gone. Mail stays in the Inbox. |
| Under a rule: the server refused what it did to a message | The mail server didn't let my-mail change a message. |
| Under a rule: a text it needs could not be had | The text of a message couldn't be read, so it stayed where it was. |
| A rule made elsewhere, after "Made in Outlook · " | deletes mail for good · does something my-mail doesn't know |
| Toasts | That rule isn't there any more. · No message in the Inbox fits this rule. · Your company doesn't allow changing rules from other programs. · Couldn't change the rules. (and why) · 2 couldn't be read. |
| The page: reading, failed | Getting the rules of Work · Couldn't get the rules of Work |
| Under the list, Microsoft with some rules here | From top to bottom, for each new message. Rules marked “on this computer” run only while my-mail is running, the others always, at Microsoft. |
| Under the list, accounts whose server runs none | From top to bottom, for each new message, while my-mail is running on this computer. |
| Boxes while the number isn't known | Also for the messages already in the Inbox · And those already here |
| Only heard, with a screen reader: the lines of the editor, by number | Condition 1 · Exception 1 · Action 1 |
| Only heard: the menu and the list of rules, the note | Rule · Rules · Where rules run |
| After Save, a word or an address longer than 255 characters. Nothing is cut in silence, as a shorter word fits more messages | This is longer than 255 characters. Shorten it, or remove the line. |
| After Save, a size that could mean something else ("5.000" where the system writes 5,000; "1.5 MB"; "5 and 10 MB"), or that no message has | Write a number in KB or MB, like 5000 KB or 5 MB. |
| After Save, quotes that are not closed or keep spaces apart | Close the quotes, or take them away. |
| After Save, "has" for a person with something that is in no name and no address (a pattern, two addresses with a space between them) | Write a part of a name or of one address, like Green Line or @example.com. |
| Under a rule at Microsoft, as long as its folder lies in Deleted Items, at any depth | The folder Newsletters is in Deleted Items. New mail still goes there. Choose another folder, or switch the rule off. · Its folder is in Deleted Items. (where nobody knows the name) |

The messages after Save stand under their line in the red of every mistake there, and the rule is not saved until they are gone.

A rule that nobody can carry out: "Neither Google nor this computer can do this, so the rule can't be saved."

### 3.43 Settings → Import and export, and mail from files (drawn and approved on 2026-12-23, board Rul2Import)

**The page**, two boxes (`window`, `border`, radius 8, padding 16 18): "Bring in mail", "From Outlook (.pst), Thunderbird and others (.mbox), or
single messages (.eml)", **Choose files…**; "Save mail as files", "A copy that every mail program can read. Your mail stays where it is.", **Save
mail…**. "Now and before": what runs with a 3 px bar ("old-mail.pst to Work", "18,204 of 48,536 messages · about 2 hours left", Pause) and what is
done ("rowing-club.mbox to Personal", "12 December · 1,310 messages", Open the folder; `warning` "2 November · 9,871 messages, 3 couldn't be saved",
Show). Both are in the palette too.

**Bringing in**, three steps in dialogs (404 × 500, padding 24):
1. "What is in old-mail.pst", "48,536 messages from 2011 to 2024, 6.2 GB", the folders with check boxes and numbers, deleted mail and junk off;
   "Calendar, contacts and tasks in this file are not brought in." **Continue**.
2. "Where to?": Account, "In the folder" ("Imported from old-mail"; "A new folder. The folders of the file come below it."), "6.2 GB go to Microsoft.
   That takes hours, and room in your account: 31 GB are free.", "Everything comes in as read, with its old date. Rules and notifications leave it
   alone." **Bring in 48,536**. Only into an account: there is no place on this computer alone.
3. When it is done: "old-mail.pst is in", "48,210 messages are in Work, under “Imported from old-mail”.", "312 were there already and were left out.",
   "14 couldn't be read. The file is damaged at these places." with a list that names each ("Inbox · 3 March 2014 · text missing"), **Open the
   folder**, "Save the list…", Close.

**Labels from Google Takeout** (accepted by the owner without a drawing, 2026-12-23; approved parts only). Gmail writes its own labels in the language
of the account. Where my-mail isn't sure of them, a step comes before the first one, in the same dialog; where it is sure, nothing is asked.
- **Words**: "What do these labels mean?" (18/600); "This file is from Gmail, in a language my-mail doesn't know for certain. Its guesses are filled
  in. Please check them." (14/21 `textSoft`); then the notice with the `warning` icon: "Mail that was deleted or junk is left out, whatever other
  labels it has, unless you tick it in the next step. A wrong answer here can leave out mail you want."
- **The list**: a row for each label (padding 8 0, `border` between), the label 14/500 on one line, under it 12 `muted` "1,204 messages" or "12
  messages · my-mail doesn't know this one", at the right a button with the meaning and its menu. Labels guessed to be deleted mail or junk come
  first, then the most frequent. The order stays while one answers. A label is a stranger's text: shown plain, shortened, with its whole name in the
  tooltip.
- **The menu**, the guess marked and "(my-mail's guess)" behind it:

| Choice | What it does |
| --- | --- |
| "Ordinary folder" (also where there is no guess, and for the inbox) | a folder of this name |
| "Deleted mail", "Junk" | left out, unless ticked in the next step |
| "Sent mail", "Drafts" | a folder, known as what it is |
| "Starred", "Not read", "Only a sign" (opened, important, archived) | no folder; it only says how the message was |

- **Continue** (primary) and Cancel. The file is then looked through again ("Looking through the file again…"), and "What is in Takeout.mbox" follows,
  with "Labels…" at its foot to come back. The answers stay with this import: after a pause or a restart nothing is asked again.
- **Too many labels**: under the list, or on the next step when there is none to ask about, "There are more labels than can be shown. For the others
  my-mail goes by its guess; those it doesn't know become ordinary folders."
- **Keys**: the list is one stop and has the focus. `Up` and `Down` go through the labels, `Enter`, `Space` or `Alt+Down` open the menu, typing goes
  to a label; `Tab` goes on to Continue. `Esc` in the menu closes only the menu.
- **Heard as**: "Çöp Kutusu, 1,204 messages. Deleted mail, my-mail's guess. Left out unless you tick it in the next step. 1 of 6." After a choice, the
  new meaning and what it does.
- **Below 740** the dialog keeps 12 at each side (§3.44); at 150 % text the button stands below its label.

It runs behind everything else: new mail comes first, without a connection it waits and goes on by itself, after a restart it goes on where it
stopped, the file is only read. Progress is announced at a quarter, half, three quarters and the end.

**Saving**, two steps: "Save mail as files": the account, the folders, "From" and "to", "About 2.4 GB. Mail that isn't on this computer is fetched
first."; "As what?": "One file for each folder (.mbox)" ("Best for another mail program or a backup"), "One file for each message (.eml)" ("Best for
keeping or handing on single messages. Sorted into folders."), "Save in" with Choose…, "These files are readable for everybody who gets them.
Encrypted messages stay encrypted." **Save 9,874**.

**In the way**: "Not enough room: 2.4 GB are needed in Documents, 1.1 GB are free." (Choose another folder…); "Work is full. 21,300 messages are in,
26,910 wait." (Go on, Stop here); "old-calendar.pst has no mail in it."; "This file isn't a mail file my-mail knows: .pst, .mbox or .eml."

**What was still missing** (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small4). Where they differ, these words replace those above.

- **Files and folders**: the first box has two buttons, under its words: **Choose files…** and **Choose a folder…**, as no system's window for
  choosing offers both at once. Its words end with "A folder can be Thunderbird's profile, an unpacked Google Takeout, or one from Apple Mail."
- **Calendars and contacts** (this replaces the sentence "Calendar, contacts and tasks in this file are not brought in.").
  The boxes are then "Bring in mail, calendars and contacts" ("From Outlook (.pst), Thunderbird and others (.mbox), single messages (.eml), calendars
  (.ics) and contacts (.vcf). …") and "Save mail, calendars and contacts as files" ("A copy that other programs can read. Everything stays where it
  is.", **Save…**).
  - *What*: calendars ("1,204 events") and contacts stand below the folders with their own signs, and the sentence is **"Tasks, notes and the journal
    in this file are not brought in."**
  - *Where to*: "Mail into the folder “Imported from old-mail”", "Events into a new calendar of that name", "Contacts into a new group of that name",
    and a notice (info): "Nobody gets an invitation." At Microsoft it goes on: "Microsoft would write to the guests, so meetings come in without them;
    their names stand in the description." The button is **Bring in**.
  - *Saving*: "Save as files", with calendars and contacts below the folders; "Each calendar becomes one .ics file, the contacts one .vcf file. How
    mail is saved comes next."
- **Under the numbers** of the first step: "Compare the numbers with your old program."
- **On the second step**: "Messages that are in other folders of this account already come in again." For a .pst a notice: **"Close Outlook first"**
  "It would go on changing this file. If you need it open, copy the file and choose the copy."
- **When it takes days**, in place of the notice about hours, with the clock: **"This takes about 100 days"** "46 GB go to Google, and my-mail can
  bring in about 450 MB a day there. Mail works as usual meanwhile. my-mail goes on by itself whenever it runs." with "Choose fewer folders", which
  goes back a step. Counted in days from two days on; the row says "9,204 of 312,480 messages · about 97 days left". A dialog that needs more room is
  up to 570 high.
- **A password**: "old-mail.pst has a password", "Your company, or the program that made the file, gave you the password.", "Password of the file"
  ("That isn't the password of this file."), "my-mail doesn't keep it. After a restart it asks for it again." **Continue**, Cancel.

**Before old mail goes to Microsoft** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24). Microsoft takes old mail
with its old date only by IMAP, and that can be switched off. So after **Bring in** and Microsoft's permission my-mail signs in there once before it
sends the first message. If it is let in, nothing of this is seen. If not, the same dialog shows one of two cards, in the form of the app password
card (§3.33) without its field. The file, the folders and the account stay chosen.
- **Outlook.com**: "Outlook.com has to allow this first" · "Outlook.com takes old mail only by IMAP, and that is off until you switch it on. You do
  this once, on Outlook.com's own page." · the steps below · "Nothing has been brought in yet." · **Try again** (primary), Cancel.
  1. "Open Outlook.com's page “Forwarding and IMAP”" (**Open**; "Sign in as alex@example.com if it asks. You also find the page under Settings, Mail,
     Forwarding and IMAP.")
  2. "Under “POP and IMAP”, switch on “Let devices and apps use IMAP”" ("POP can stay off.")
  3. "Press Save there, then come back and press Try again"
  - *Still not let in*, a notice (info) above the buttons: "Outlook.com still doesn't let my-mail in" "Look whether the switch is on and saved. If it
    is, try again later. If you can't find the switch, choose another account for the old mail." with "Choose another account", which goes back to the
    second step.
  - *In the result*, once everything is counted: "my-mail needs IMAP at Outlook.com only for bringing old mail in and taking it out again. If you
    want neither any more and no other program uses it, you can switch it off."
- **A company or school**: "Your organisation doesn't allow bringing in old mail" · "Microsoft takes old mail only by IMAP, and your mailbox doesn't
  let my-mail in that way. Only an administrator can change this. Your mail in my-mail works as before." · "Nothing has been brought in yet." · "Send
  this to your IT team:" · the message · **Copy message** (primary), Try again, Cancel; at the bottom "Choose another account".
  - *The message*: "Hello, I would like to bring old mail into my mailbox alex@example.org with my-mail, a free and open-source mail client. It needs
    IMAP for that. Could you switch it on for my mailbox? In the Exchange admin center: Recipients, Mailboxes, my mailbox, General, Manage email apps
    settings, IMAP. If it is on there already, security defaults may be blocking it. my-mail signs in with Microsoft's own sign-in and doesn't see my
    password. Thank you."
- **No connection, or Microsoft is busy** is neither of the two: the import waits as in the table below, and nobody is sent to a settings page for it.
- **It is switched off while an import runs**: what is in stays in, and the row waits. At Outlook.com it says `warning` "Outlook.com no longer lets
  my-mail bring in mail" with "Show me how" (the card) and Stop here; at a company the row of the table below also gets "Details" (the card). In place
  of "Nothing has been brought in yet." the card then says "9,204 of 48,210 messages are in. The rest waits."
- **Heard as**: the title, the reason, then "Nothing has been brought in yet."; each step with its number. The focus stands on Open, at a company on
  Copy message.
- **Sources**, read on 2026-12-24: for Outlook.com Microsoft's help page ["POP, IMAP, and SMTP settings for
  Outlook.com"](https://support.microsoft.com/en-us/office/pop-imap-and-smtp-settings-for-outlook-com-d088b986-291d-42b8-9564-9c414e2aa040); Open goes
  to the address given there, `https://go.microsoft.com/fwlink/?linkid=875424`. For companies ["Managing email apps for user
  mailboxes"](https://learn.microsoft.com/en-us/exchange/recipients-in-exchange-online/manage-user-mailboxes/managing-email-apps-for-user-mailboxes).
- **To try with test accounts before this is built**: the names on both pages; how Microsoft answers when IMAP is off, as "authenticated but not
  connected" can also mean "later". Until the two can be told apart, the title of either card is "Microsoft doesn't let my-mail bring in old mail
  yet", and the text says "This is usually because IMAP is switched off."

| Can't be opened | Words | Buttons |
| --- | --- | --- |
| packed (.zip, .tgz) | info "This file is packed. Unpack it, then choose the folder." | Choose a folder… |
| Outlook's files can't be read here | `negative` "Outlook files can't be read on this computer. .mbox and .eml files can." | Details |
| Outlook's working copy | info "This is Outlook's working copy of an account (.ost). Export it in Outlook as a .pst file first." | – |

| It waits: the second line of its row | Buttons |
| --- | --- |
| "Waits for your permission: Microsoft asks for one more" | Allow… (the browser card of §3.3), Stop here (added 2026-12-25: whoever doesn't want to allow it had no way out; approved by the owner on that day) |
| `warning` "Your organisation doesn't allow bringing in old mail" | Stop here |
| "Waits until you sign in again" | Sign in |
| "Today's 450 MB at Google are used · goes on tomorrow at 09:40" | Pause |
| "Microsoft is busy · goes on at 14:20" | Pause |
| `warning` "Less than 2 GB are free on this computer · goes on when there is room" | Pause |
| "Waits for the password of the file" | Enter password… |
| "Comes after old-mail.pst" (another one runs) | Stop here |
| "Everything is sent · counting at Microsoft whether all of it arrived" | – |

Where there is only Pause, it goes on by itself. Two need a decision, as a notice with `warning`:
- **"old-mail.pst has changed"** "Another program wrote into it, so my-mail can't go on where it was. It can look through the file again; what is in
  already isn't brought in twice." · Look through it again, Stop here;
- **"The folder “Imported from old-mail” is gone"** "It was deleted or renamed in another program. 18,204 messages were in it, 30,332 wait." · New
  folder for the rest, Stop here. It is never made again unasked.

**The result** can have further lines: "3,120 had more than one label. They are in the folder of the first one."; "2 are in twice, because Google
showed the first ones too late."; `warning` "Google shows 9 messages fewer in Inbox than were sent. Keep your file until you have looked." The saved
list is plain text; what isn't a loss stands at its end under "Not missing, only noticed".

**Too slow, and not certain** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24), two more lines of the result:
- **Too slow**, after five tries: "3 didn't come in. The connection was too slow for them.", with one "1 didn't come in. The connection was too slow
  for it." Under it: "Bring the file in again on a faster connection. What is in already is left out." In the list: "Inbox · 3 March 2014 · the
  connection was too slow for it".
- **Not certain**, `warning`: "my-mail isn't sure whether 5 messages arrived." "Work has messages like them, but not exactly the same. They weren't
  sent again, so that nothing is in twice. Keep your file until you have looked." With one: "my-mail isn't sure whether 1 message arrived." "Work has
  a message like it, but not exactly the same. It wasn't sent again, so that nothing is in twice. Keep your file until you have looked." They are not
  counted among those that are in. In the list, among what is missing and not under "Not missing, only noticed": "Inbox · 3 March 2014 · not certain
  whether it arrived".

**The words for each loss** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24), in the result's list and in the
saved one. A row is the folder, the date, the name and the sentence, as far as they are known: "Inbox · 3 March 2014 · text missing". No full stop;
with nothing before it the sentence begins with a capital. No number in brackets: it stands in the sentence. In place of "Google" the provider's own
name, "the server" where it has none. The left column has the names of the code. Without a name before it, "this file" and
"this attached file" become "a file" and "an attached file".

*What the file as a whole lost.* When nobody can say how many, the last column, with ", my-mail can't tell how many" behind it, except in the last
four.

| Loss | One | Several | Unknown how many |
| --- | --- | --- | --- |
| Calendar | "1 event wasn't brought in" | "12 events weren't brought in" | "events weren't brought in" |
| Contacts | "1 contact wasn't brought in" | "12 contacts weren't brought in" | "contacts weren't brought in" |
| Tasks | "1 task wasn't brought in" | "12 tasks weren't brought in" | "tasks weren't brought in" |
| Notes | "1 note wasn't brought in" | "12 notes weren't brought in" | "notes weren't brought in" |
| Journal | "1 journal entry wasn't brought in" | "12 journal entries weren't brought in" | "journal entries weren't brought in" |
| OtherItems | "1 item that isn't mail wasn't brought in" | "12 items that aren't mail weren't brought in" | "items that aren't mail weren't brought in" |
| Files | "this file isn't mail" | "12 files aren't mail" | "some files aren't mail" |
| OutlookFiles | "bring in this Outlook file by itself" | "bring in these 12 Outlook files one by one" | "bring in the Outlook files one by one" |
| Links | "1 link to another place wasn't followed" | "12 links to other places weren't followed" | "links to other places weren't followed" |
| Unreadable | "this file couldn't be opened" | "12 files couldn't be opened" | "some files couldn't be opened" |
| DeletedBefore | "1 message had been deleted before" | "12 messages had been deleted before" | "some messages had been deleted before" |
| NotCounted | "my-mail can't say what became of 1 message" | "my-mail can't say what became of 12 messages" | – |
| Fewer | "Google shows 1 message fewer than was sent" | "Google shows 9 messages fewer than were sent" | – |
| MoreFolders | "1 folder too many: its messages are in the folder above it" | "12 folders too many: their messages are in the folder above them" | "too many folders: their messages are in the folder above them" |
| DamagedPart | "damaged here, there may have been more messages" | "damaged in 3 places, there may have been more messages" | "damaged here, there may have been more messages" |
| CutFolder | "breaks off here, there may have been more messages" | "breaks off in 3 places, there may have been more messages" | "breaks off here, there may have been more messages" |
| Rest | "the rest couldn't be read" | "the rest couldn't be read" | "the rest couldn't be read" |
| Something | "something is missing" | "12 things are missing" | "something is missing" |

*A message that didn't come in, or perhaps didn't:*

| Loss | Words |
| --- | --- |
| Damaged, Stopped | "couldn't be read, the file is damaged here" |
| NotMail | "this isn't a message" |
| TooLarge | "too large for this account" |
| TooMuch | "left out, the file gives more than it can hold" |
| TooSlow | "the connection was too slow for it" |
| Refused | "Google didn't accept it" |
| NoAnswer | "Google didn't answer, and it isn't there" |
| Unsure | "not certain whether it arrived" |
| Vanished | "Google accepted it but doesn't show it" |

*A message that is in, but not whole or not the same:*

| Loss | Words |
| --- | --- |
| Date | "date missing, it has the date of the file" |
| End | "not certain where it begins or ends" |
| Hole | "a part in the middle is missing" |
| CutMessage | "the end is missing" |
| Text | "text missing" |
| Look | "only the plain text is left, without its look" |
| Details | "sender, recipients, date or subject missing" |
| People | "a recipient is missing" |
| Address | "only the name is left, the address is missing" |
| File | "this attached file is missing" |
| FileEnd | "the end of this attached file is missing" |
| LinkedFile | "this file was only linked, it never was in the message" |
| AttachedMessage | "an attached message is missing" |
| Meeting | "details of the meeting are missing" |
| Doubtful | "may read a little differently than it did" |
| OtherDate | "has another date at Google" |
| NotRead | "shows as not read at Google" |
| Flag | "came in without its flag" |
| Labels | "came in without some of its labels" |
| Twice | "is in twice" |

*Under "Not missing, only noticed", with the number always:*

| Loss | One | Several |
| --- | --- | --- |
| Index | "1 list a mail program makes for itself" | "3 lists a mail program makes for itself" |
| ProgramSettings | "1 file with a mail program's settings" | "3 files with a mail program's settings" |
| SearchCopy | "1 copy that Windows makes for its search" | "3 copies that Windows makes for its search" |
| Hidden | "1 hidden file without mail in it" | "3 hidden files without mail in them" |
| OpenHeader, OpenLine, OpenParts, Short, NoEmptyLine | "the last message of 1 file ends in an unusual way, and may still be complete" | "the last messages of 3 files end in an unusual way, and may still be complete" |
| UnclearEnd | "1 line inside a message could be the start of another message" | "3 lines inside messages could be the start of other messages" |
| NearlyBegins | "1 line looks a little like the start of a message" | "3 lines look a little like the start of a message" |

*The saved list* begins "What is missing from old-mail.pst, brought in with my-mail". When there are more than it holds, it ends: "1 more is missing
and isn't in this list", "1,204 more are missing and aren't in this list".

**Removing it all again**: a finished or stopped import has "Details" in its row, which opens its result. For 30 days it says there "Until 23 January
you can take out what came in." with "Remove them…". It asks, as nothing brings the messages back: "Remove what came in?" "48,210 messages from
old-mail.mbox are deleted in Personal for good. Your file isn't changed." "What you moved to other folders stays." **Keep them** (primary, focused),
Remove them (`negative` text). Where the server can't delete exactly these, "… go to Deleted Items in Personal." (the folder by its own name). Then
the row says "Removing · 12,040 of 48,210" and "Removed on 24 December · 12 messages stay: you moved them, or my-mail wasn't certain of them" (Open
the folder).

**What stays because it isn't certain** (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24). The question has one
more sentence: "5 messages stay, as my-mail isn't sure that they came from this file.", with one "1 message stays, as my-mail isn't sure that it came
from this file." Afterwards the row counts the two reasons apart: "Removed on 24 December · 12 messages stay: you moved 7, and my-mail isn't sure that
5 came from this file"; what is 0 is left out. "Open the folder" stays.

**The account is removed while it runs**: the toast ends with "Bringing in old-mail.pst has stopped."; Undo brings both back. Where the question about
lost changes comes first (§3.10), it has the line "Bringing in old-mail.pst stops. What is in stays, and the file isn't changed."

**One message from a file**: a double click on an `.eml` opens it like any message in its own window, with all protection for untrusted mail; the
toolbar has Reply, Forward and "Copy to a folder…", and a notice says "This message is a file: offer-2014.eml. It is in none of your accounts."

**Dragging**: `.eml` and `.mbox` files onto a folder ("Bring 3 messages into Travel" beside the pointer, the folder outlined); up to 100 messages at
once, more opens the dialog. Messages dragged into a file manager become `.eml` files. Both have another way: this page, and "Save as file…".

**More words for saving** (approved without a drawing, 2026-12-25).

| When | Words |
| --- | --- |
| First step, under the size | "Drafts that are only on this computer aren't saved." (shortened when calendars and contacts could be saved too) |
| The status bar while it runs; what is brought in has the place first | "Saving mail · 38%" |
| The row: it runs or waits for another one, and it was stopped | "Personal to Documents", "Comes after Work to Documents", "Stopped. 120 of 300 messages" |
| The row: the server doesn't let my-mail in, or gives no message out | "Microsoft doesn't let my-mail in. 120 of 300 messages", "Microsoft refuses one message after the other. 120 of 300 messages" (Go on, Stop here) |
| Why a message isn't in the files | "too large to be saved", "the server didn't give it out"; without a known reason only folder, day and subject |
| "Open the folder" doesn't work | "Couldn't open the folder." |
| The account is removed: the toast, and the question before it | "Saving its mail as files has stopped."; "Saving its mail as files stops. The files that are there stay." |
| Messages let go outside the window before their files are there | "Nothing was saved: the files weren't ready yet. Hold them outside the window a little longer." |
| More than 100 of them | "Up to 100 messages can be dragged out at once. “Save…” in Settings saves more." |
| One can't be a file, or can't be fetched | "These messages can't be saved as files."; "Couldn't save the message." with the usual reason |
| The picker for "Copy to a folder…" (without "New folder…") | "Copy to a folder" |

Dragged messages go out together or not at all, so that nobody has a part of them without knowing.

**Calendars and contacts in files** (written 2026-12-25 from approved parts; the words approved by the owner on that day). "Rowing" is a calendar's name.
- **First step**: they stand below the folders with their own signs and checks, without a number, as nobody knows it before they are read. The user's own
  are checked at first. Under the size, the approved sentence about their files; when a day is chosen, "The days are for mail only. Calendars and
  contacts are saved whole." It goes on with nothing but calendars or contacts.
- **Second step**: the button is **Save** without a number when any is chosen. Without mail there is no kind of files to choose: the step is called
  "Save as files" again, asks for the place alone, and says only "These files are readable for everybody who gets them."
- **The row**: first the mail as before, then "1 of 2 calendars, contacts wait"; "Paused · 120 of 300 messages, 0 of 2 calendars, contacts wait";
  "Stopped. 120 of 300 messages, 1 of 2 calendars, contacts aren't saved" (Show). At the end "24 December · 1,310 messages, 1,204 events, 312
  contacts", with `warning` and Show "… · something is missing" when anything isn't in a file. In the status bar "Saving calendars", "Saving contacts".
- **The end** has a line for the mail, each calendar and the contacts: "Rowing: 1,204 events", "312 contacts", under it "2 events couldn't be read.",
  "4 things are missing."; "Rowing isn't saved", "The contacts aren't saved", under it why. The list names what is missing under the calendar's name.
- **The account is removed**: "Saving its calendars and contacts as files has stopped.", as for mail, with what is saved.

| Why there is no file | Words |
| --- | --- |
| It was deleted | "It isn't in the account any more." · "They aren't in the account any more." |
| Too slow, too large, not given out | "The connection was too slow for it." · "It is too large to be saved." · "The server didn't give it out."; for contacts "them", "They are" |
| The server doesn't have the calendar yet | "It is only on this computer: the server doesn't have it yet." |
| Stopped before its turn | "Saving was stopped before that." |

| What a file lacks | Words, after the event's or contact's name |
| --- | --- |
| File | "Plan.pdf · this attached file is missing" |
| MailReminder | "a reminder by mail was left out" |
| People | "1 person is missing, my-mail couldn't read who it is" · "3 people are missing, my-mail couldn't read who they are" |
| Answer | "your answer to the invitation is missing" |
| Zone | "its time zone couldn't be read, check the time" |
| Repeats | "only its first time is saved, as a file can't say how it repeats" |
| CalledOff | "1 meeting that was called off is in the file as if it took place" / "2 meetings that were called off are in the file as if they took place" |
| Detail | "what the server calls “locations” is missing"; of Google's contacts "the name each contact is filed under is missing" (approved by the owner, 2026-12-25) |
| OwnField | "the field “Shoe size” is missing" |
| Pictures | "The pictures of the contacts are missing, as the server doesn't give them out with the contacts" |
| EmptyGroup | "The group “Board” is missing, as nobody is in it" |
| Books | "2 address books are in one file, which doesn't say who was in which" |
| BookGone | "An address book was deleted meanwhile, contacts of it may be missing" |
| Unsent | "1 change you made is missing, as the server doesn't have it yet" · "3 changes you made are missing, as the server doesn't have them yet" |
| Something | "something is missing" |
| More than 10,000 in one file | "1,204 more are missing and aren't in this list" |

**More words for an import** (approved without a drawing, 2026-12-24). "Work" is the account's name.

- **Not certain, and nobody could look** (stopped before, offline, sign-in needed, no answer), after "my-mail isn't sure whether 5
  messages arrived.": "They were sent, but Work didn't answer, and my-mail couldn't look for them afterwards. They weren't sent
  again, so that nothing is in twice. Keep your file until you have looked."
- **Not certain, looked and not found**: "They were sent, but Work didn't answer and doesn't show them. They weren't sent again, so
  that nothing is in twice. Keep your file until you have looked." For one message both say "It was sent … It wasn't sent again".
  Several reasons in one import have a line and a number each. The row in the list stays "not certain whether it arrived".
- **Events and contacts that came in with a loss**, in the result's list and in the saved one:

| When | Words |
| --- | --- |
| The file breaks off inside it | "the end is missing" |
| Lines nobody can read | "1 line couldn't be read", "3 lines couldn't be read" |
| The file doesn't say who holds the meeting | "the file doesn't say who organizes this meeting, so you can't answer it" |
| The organizer has a name and no address | "the file has no address for Priya Shah, so you can't answer this meeting" |
| Reminders that would have come by mail | "1 reminder by mail was left out", "2 reminders by mail were left out" |
| The same event more than once, the newest came in | "1 older copy of it was left out", "3 older copies of it were left out" (under "Not missing, only noticed") |
| Its time zone can't be read | "its time zone couldn't be read, check the time" |
| More than a hundred attached files that don't come along: the first hundred by name, then | "1 more attached file is missing", "1,204 more attached files are missing" |
| More than twenty names of organizers without an address: twenty by name, then once | "the file doesn't say who organizes this meeting, so you can't answer it" |

- **What an event's description ends with**: a link or a person on each line, where they have no other place. At most 300 people and
  100 links; then "and 1 more person" or "and 1,204 more people", and the list of what is missing says "details of the meeting are missing".

- **An account whose server never says which message it was given**, a note under the account on "Where to", before it begins:
  "my-mail can't take this out again by itself: Work doesn't say which messages it was given." In a new folder it goes on "To undo
  it, delete the new folder.", in one that is there already "A new folder is easier to undo." "Take out again" isn't offered then.

**The last words for an import, for events and contacts, and for saving** (approved without a drawing, 2026-12-25). Where they differ, these words
replace those above. "Work" is the account's name, "Microsoft" the provider's; none of them says more than my-mail knows.

- **In, not in and not certain are three numbers**, and with what still waits they are all of the file. "Are in" counts what came in and what was there
  before. What isn't in follows, when there is any: "Work is full. 18,320 messages are in, 29,780 wait. 100 didn't come in. my-mail isn't sure whether
  10 messages arrived."; the same after "Stopped. …", after "… were in it, …" and in the card about IMAP, there before "The rest waits.". The ended
  row: "24 December · 48,190 messages, 20 didn't come in · my-mail isn't sure whether 5 messages arrived".
- **It waits**, more second lines of a row, both with `warning`, Go on and Stop here:

| When | Words |
| --- | --- |
| The server refuses one after the other, or never answers | "Microsoft isn't taking the messages just now · 18,320 of 48,210 are in"; "… the events …"; "… the contacts …" |
| The file can't be read | "old-mail.pst can't be read right now. Is the drive it is on still connected?" |

- **While it starts** the button says "Starting…" and nothing can be pressed. **While it stops** the row says "Stopping · 18,320 of 48,210 messages".
- **"Where to?"**, notices with `warning` under the account:

| When | Words |
| --- | --- |
| No connection | "You're offline, so my-mail can't ask Work whether old mail can come in." |
| The sign-in, or a locked keyring | "my-mail can't sign in to Work just now, so it can't ask whether old mail can come in." |
| No answer | "Work didn't answer just now. Try again later, or choose another account." |
| Events or contacts, the account couldn't be asked | "my-mail couldn't ask Work whether it takes events just now." ("… events and contacts …") |
| The account has no place for them | "Work has no place for events. They stay in your file." ("… events or contacts …"); with nothing else to bring in, the button is off |
| No account can take any of it | "None of your accounts can take this." |
| None is proposed, and one or more couldn't be asked | "my-mail can't ask your accounts just now whether they can take this." |

- **Events and contacts** are named wherever messages are: "24 December · 1,310 messages, 1,204 events, 312 contacts"; "120 of 1,204 events"; "Stopped.
  600 events and 400 contacts are in; they stay."; "1,204 events are in Work, under “Imported from old-mail”."; "312 contacts are in Work." (an
  account without groups); "2 messages and 3 events from old-mail.pst are deleted in Work for good."; in the status bar "Bringing in events · 38%",
  "Bringing in contacts · 38%". When no line above has the name: "Events into the calendar “Imported from old-mail”", "Contacts into the group
  “Imported from old-mail”". An account without groups: "Contacts into your address book" (approved without a drawing, 2026-12-25). A calendar or
  address book without a name in the file is "Calendar" or "Contacts".
- **Removing**: the question says "What you moved, flagged, answered, forwarded or put into a category stays."; with events and contacts "Events and
  contacts you changed stay.", each named only when there are any ("Events you changed stay."). Afterwards there are three reasons,
  and what is 0 is left out: "Removed on 24 December · 15 messages stay: you moved 7, you changed or answered 3, and my-mail isn't sure that 5 came
  from this file"; "1 message stays: you changed or answered it"; "2 events stay: you changed them".
- **The calendar or the group stays** when anything is in it or on its way there, and the row says so last: "Removed on 24 December · the calendar
  “Imported from old-mail” stays: something of yours is in it"; "the group “Imported from old-mail” stays: somebody of yours is in it". When some of
  what came in stays, that is the reason: "2 events stay: you changed them · the calendar “Imported from old-mail” stays with them" ("with it"). When
  the server refused or never answered, the row has the sign of a warning: "the calendar “Imported from old-mail” may still be there: my-mail couldn't
  delete it". Nothing is said when it is gone, whoever deleted it (2026-12-26, worded by the same rules, not drawn).
- **It can't be opened**: "This file isn't one my-mail knows: .pst, .mbox, .eml, .ics or .vcf."; "old-calendar.pst has no mail, events or contacts in
  it."; "Bring in this Outlook file by itself."; for any other reason "This file couldn't be opened." with Details.
- **Small ones**: "1 couldn't be read. The file is damaged at this place."; "1 was there already and was left out."; "1 had more than one label. It is
  in the folder of the first one."; "1 is in twice, because Google showed the first one too late."; "20 didn't come in."; "Looking through the file…";
  "Not enough room: 2 GB are needed on this computer, 1 GB are free."; "1 MB go to Google. That takes room in your account: 1 GB are free." (less than
  1 GB, without the hours); "A new folder" (its name isn't known); "The list is saved."; "Couldn't save the list." with the reason as for any file; the
  list's file "What is missing from old-mail.txt"; at a quarter, half and three quarters "old-mail.pst to Work, 25%", at the end "old-mail.pst is in".

### 3.44 One pane at a time (approved on 2026-12-23, boards Win1Window and Last3Narrow; every system)

The smallest main window is **500** wide (560 high as before). Under `onePaneBelow` (740) the window shows one pane at a time:
- **The header** has the folder button, the search field (300 at most), the main menu and the window buttons, without "my-mail" and without the
  reading pane's button. Where less than 240 px are left for the field, the magnifier stands in its place (§3.1).
- **The list** fills the window. The folder list opens over it from its button and closes after a choice or `Esc`.
- **A message** opens over the whole width with a click or `Enter`. Its toolbar begins with a 32 px back arrow ("Back to Inbox") and the folder's name
  (13 `textSoft`), a separator, then Reply, Reply all and Forward as icons and the other buttons. The arrow, `Esc` and `Alt+Left` go back to the same
  row, which has the focus. Where large text leaves room for a letter of the folder's name only, the arrow stands alone.
- **The status bar** is short: "Inbox · 7 unread" with the list, "1 of 214" with a message. The results of a search keep their own
  sentence; "Esc goes back to Inbox" isn't said while one of them is open, for `Esc` goes back to the results then.
- When the window gets wider the panes come back, with the message that was open beside the list; the reading pane only when it isn't hidden (§3.1),
  otherwise the message stays open in the list's place.

**Below 740 everywhere else** (drawn and approved on 2026-12-23, board Last3Narrow). The arrow, `Esc` and `Alt+Left` go one step back, and the focus
returns to the row or button one came from. Dialogs and account cards keep 12 px to the window's edges in place of `dialogMargin` (476 wide at 500);
their text scrolls and their buttons stay in sight.

- **The calendar.** Work week and Week show three days as long as each has `dayMinWidth` × `textScale`, otherwise one (so at 500 and 150 %); in the
  present week they begin with today. The title is short ("15–17 Dec", "December") and without the week number; the views are one button with a menu, its icon
  alone where the title would be cut (150 %).
  The left pane lies over the grid and closes after a choice in the month or `Esc`. The quick look is as in §3.28.
- **The month** has marks in place of titles: under the day's number the shapes of its events in their calendars' colours (9 px, 5 apart), four at
  most, then "+2" (12/500 `accent`; in large letters, where a day has one row for them, fewer marks and a higher number); an all-day event is a line of 4 px in its colour across its days. A press or `Enter` on a day opens the day's
  list (§3.27, "+3 more"), a second one or "Open the day" the day itself. New events are made with `Ctrl+N`, in the left pane or in the days. Heard as
  "Tuesday 15 December, today, 5 events, Enter for the list."
- **The agenda** is the list alone; an event opens over the width, with the arrow. In an event's own window what stood at the right comes below the
  text.
- **The event form** (its own window, 500 wide at least): the rows wrap, and the form scrolls under its action bar. "Kept on this computer until you
  send it" goes into the tooltip of Send and is still read out. Category is its icon alone. The column "When everybody can" becomes a line under When:
  check, "All free · Sam Lee isn't known" (`positive`; or the warnings of §3.29) and **"Find a time…"**. That opens a page over the form: toolbar with
  the arrow ("Back to the event"), "Event" and "When everybody can" (14/600); the suggestions, the day and the columns over the whole width; at the
  foot **Use this time** (primary, 32) and the chosen time (13 `muted`). The arrow and `Esc` leave the time as it was. When the window gets wide
  meanwhile, the foot stays under the column until one of them is pressed: a width changes no time. Without people the line is only
  "Your day…". The focus starts on the chosen suggestion.
- **Contacts**: the list, then the person or group. The toolbar begins with the arrow and "All contacts" (or the group's name); "Groups…" is its icon
  alone; labels are 76 wide; the main buttons wrap. The contact form has one column.
- **Settings**: first the twelve pages as a list (rows of 36 with a chevron at the right, the last one used selected), then the page, with the arrow
  and "Settings" in the header. `Esc` on a page goes back to the list, and closes on the list. A page opened from a link or the palette comes at once.
  A control that has no room beside its words goes below them; a rule's condition takes two lines; signatures are a list, then the one that is edited;
  an account's page has "Accounts" beside its arrow.
- **Account cards**: padding 24, the same words in the same order; buttons wrap, the main one first; Server has a line of its own, Port and Encryption
  the next. At the first start the card has no frame and fills the window, and the kinds stand in two columns. At 150 % text the two ways of Gmail's
  table stand below each other.

### 3.45 Windows (Windows 11; drawn and approved on 2026-12-23, board Win1Window)

Everything is as in §3.1 to §3.44 but for this. Nothing here ran on Windows yet.
- **The title area** is 48 high. Minimise, Maximise or Restore, and Close are 46 × 47 each and fill the upper right corner; "my-mail" and the folder
  button at the left, the search centred, and before the system's three the reading pane's button and the main menu (32 each, 10 px between the menu
  and Minimise). They are not round here. Under the pointer **Close is `#c42b1c` with a white glyph**, as in every Windows app; the others have the
  `hover` overlay. When another window is in front, title and buttons are `muted`.
- Empty space moves the window, a double click maximises, a right click or `Alt+Space` opens the system's window menu. Resting on Maximise, or
  `Win+Z`, shows the snap layouts: the button must answer the system as its maximise button (`HTMAXBUTTON`).
- Our 1 px frame stays; corners and shadow are the system's. Maximised: square, without a frame.
- **Notifications** are drawn by the system: a title and two lines, at most two buttons (Archive, Mark as read; "A message wasn't sent" with Show,
  which opens the Outbox).
- **The taskbar**: the number of unread mail in the inboxes on the icon, "99+" above 99 (a switch, §3.17); its menu has New mail, New event and Search
  under "Tasks".
- **Contrast themes.** While one is on, every colour of ours goes. Only the system's eight are used, in their pairs, read live, and never written into
  the code: Window with WindowText, Highlight with HighlightText, ButtonFace with ButtonText, Hotlight for links on Window, GrayText only for what is
  disabled. Secondary text is not grey. Menus, dialogs and toasts have a 2 px frame and no shadow; the focus is a 2 px frame with a 2 px gap; on a
  selected row all text is HighlightText; avatars are outlines; a state is always said by a sign or a word too. **In the calendar** the shape tells whose
  an event is and the frame how its time is meant: 2 px where it is filled otherwise, 1 px where it is an outline, dashed as ever, and the stripes of
  "maybe" in a strip of 6 px at the left, where no words stand. The chosen event and the days on screen in the small month are Highlight; the free time
  that is chosen has a 2 px frame in it. The work hours have a 2 px line at the right edge of their days.
- Windows' own store for sign-ins has no approved words yet; until then it is "your system's keyring", as on the first card. The same holds for the Mac.
- **Removing my-mail** (words approved by the owner without a drawing, 2026-12-24), in Windows' own message boxes. While it runs: "my-mail is running.
  Close it, then go on." Then one question, "No" chosen beforehand: "Remove your mail from this computer too?" / "This deletes the copy of your mail,
  your settings and the saved sign-ins, also drafts and mail that have not reached the server yet. What is on the server stays there." / "With "No" it is
  all there again when you install my-mail again." When something stays behind: "The saved sign-ins could not be removed. You find them in Windows'
  Credential Manager.", "Some of your mail could not be removed. It is in …" with the folder. Nothing of the user's is removed without that "Yes".
  Only when there are keys for encrypted mail, the question also says (approved the same way): "This also deletes your keys for encrypted mail. Without
  a backup of them, that mail can't be read again." Where it was not said, the keys stay.
- **Setup in a wrong folder** (approved by the owner without a drawing, 2026-12-24): "my-mail keeps your mail in …, so it can't be installed there."
  and "There are other files in …. my-mail doesn't mix with them: move them away, then start this again.", each with the folder.

### 3.46 macOS (drawn and approved on 2026-12-23, board Mac1Window)

Everything is as in §3.1 to §3.44 but for this. Nothing here ran on a Mac yet.
- **The title area** (44): the system's own three buttons at the left, 16 px in, then the folder button; no "my-mail", because the menu bar says it;
  the search centred with the hint "⌥⌘F"; at the right end, 10 px in, the reading pane's button and no main menu, as the menu bar has it all. With
  another window in front the Mac's buttons are grey, as the system draws them. In full screen they leave and the folder button moves to the edge. A
  message's or a draft's window has its title centred (13). Corners and shadow are the system's; a double click on empty space does what macOS is set
  to. "Use the desktop's title bar" isn't offered.
- **The menu bar**, drawn by the system. What can't be done now is dimmed, never hidden. Here and on notification buttons every word begins with a
  capital, as macOS has it; nowhere else.

  | Menu | Entries (a dot is a separator) |
  | --- | --- |
  | my-mail | About my-mail · Settings… ⌘,, Automatic Replies… · Check for a New Version… · Add an Account… · Services · Hide my-mail ⌘H, Hide Others ⌥⌘H, Show All · Quit my-mail ⌘Q |
  | File | New Mail ⌘N, New Event, New Contact, New Folder… ⇧⌘N · Open in Its Own Window ⌘O, Close ⌘W · Save Message as File…, Import and Export… |
  | Edit | Undo … ⌘Z, Redo ⇧⌘Z · Cut ⌘X, Copy ⌘C, Paste ⌘V, Paste Without Formatting ⌥⇧⌘V, Select All ⌘A · Search ⌥⌘F |
  | Format (dimmed outside writing) | Bold ⌘B, Italic ⌘I, Underline ⌘U · Bulleted List ⇧⌘8, Numbered List ⇧⌘7, Quote ⇧⌘9 · Link… ⌘K, Clear Formatting ⌘\ |
  | View | Hide Folder List ⌃⌘S, Hide Reading Pane ⇧⌘B · Zoom In ⌘+, Zoom Out ⌘−, Actual Size ⌘0 · Theme ▸ · Enter Full Screen ⌃⌘F |
  | Go | Mail ⌘1, Calendar ⌘2, Contacts ⌘3 · Inbox ⇧⌘I, Folder… ⌘Y, Focused or Other ⌃⇥ · Next Message ⌃], Previous Message ⌃[ · Command Palette… ⌘K |
  | Folder | Sync Now ⌃⌘K · New Folder Inside…, Rename…, Delete Folder · Mark All as Read, Empty Inbox… · Add to Favourites |
  | Message | Reply ⌘R, Reply All ⇧⌘R, Forward ⌘J · Archive ⌃E, Delete ⌫, Move to… ⇧⌘M, Snooze… ⇧⌘H · Mark as Read ⌘T, Mark as Unread ⇧⌘T, Flag or Clear Flag ⇧⌘L, Flag with a Date…, Categories… · Move to Other, Mark as Junk, Block Pictures from Sender · View Source |
  | Window | Minimise ⌘M, Zoom · Bring All to Front · the open windows |
  | Help | Search · Keyboard Shortcuts ?, Source Code, Report a Problem |

  Hide Folder List and Hide Reading Pane become "Show …" when they are hidden; the second is dimmed in the calendar, in the contacts and below 740.
- **The Dock**: the number on the icon as on Windows; its menu has the open windows, then New Mail, New Event and Search.
- **Notifications** are drawn by the system, without our name in them and without a button that only opens the app. When they are refused, Settings →
  Notifications begins with a notice (`SettingsNotice`), **"macOS doesn't let my-mail show notifications"** "Until they are allowed you see new mail
  only here, in my-mail." with "Open System Settings". It is not there while "Show notifications" is off, and goes when the user comes back and has
  allowed them.
- **After an update** macOS may ask for the login password before the new version can read its sign-ins. Our card comes first (364): "macOS will ask
  for your password", "my-mail was updated, so macOS wants to know whether the new one may open your sign-ins. The question comes from macOS, once.",
  "Type the password you unlock this Mac with, then choose **Always Allow**." **Continue**, "Not now", which leaves the accounts as with a locked
  keyring.
- **Closing the last window** leaves my-mail running, and the Dock brings it back. ⌘Q ends it: a message in its undo time is sent right away, what
  can't go stays in the Outbox (§3.8).

**Seen on macOS 26** (2026-12-25): the Mac's buttons stand 6 px higher than ours. Qt does not centre them in 44 px. On macOS 15 they stand 8 px higher.

**To try on the real systems**: what macOS asks and whether it shows notifications for a program without a paid signature; whether the number on the Windows taskbar works for a program installed by a plain
`.exe`; keys with `Ctrl+Alt` on Windows keyboards whose AltGr types signs.

### 3.47 A new version (approved on 2026-12-23, board AboutUpdates)

**Asked only when the button is pressed.** No timer and no check at the start; my-mail downloads and installs nothing itself. The row stands in
Settings → About under the version (title 14/500, a line 12 `muted`, `buttonCompact`); what happens is said beside the button and announced. There is
no spinner.

| State | Words | Buttons |
| --- | --- | --- |
| Before | "Released on 20 January 2027" · "my-mail never looks for a newer version by itself." | Check for a new version |
| Looking | "Asking GitHub…" · "It learns your internet address and nothing about you or your mail." | Cancel (`Esc`) |
| None newer | "1.0.0 is the newest version" (check) · "Checked just now." | Check again |
| Offline | "You're offline" · "Connect to the internet, then check again." | Check again |
| Failed | "GitHub didn't answer" · "Try again in a moment, or look at the page yourself." | Open the page, Try again |
| Built from source | "This version is newer than the newest one, 1.0.0" · "It was built from the source code." | Check again |
| A newer one (a box, `accent` icon) | **"my-mail 1.1.0 is out, released on 14 February 2027"** and the sentence of the package | **Open its page**, Check again |
| Three months old | "This version is 3 months old" (`warning`) · "Newer ones repair security faults." | **Check for a new version** (primary) |

| Package | Its sentence |
| --- | --- |
| `.exe` | "Download the .exe there and open it. Your accounts and mail stay. Windows may warn again; the guide says why." |
| `.dmg` | "Download the .dmg there and drag my-mail to Applications. macOS then has to be told once more that you trust it." |
| `.flatpak` | "Download the .flatpak there and open it with your software app. The web engine is updated by your system already." |
| `.deb`, `.rpm`, AppImage | "Download the .deb there and open it with your software app. Your accounts and mail stay." (with its own ending) |

The age is counted on this computer from the date inside the program, and nobody is asked. After three months the status bar says "my-mail is 3 months
old" once a month; a click opens About. The reason is the web engine inside, which shows mail and is what attackers aim at.

### 3.48 The keyring is locked when my-mail starts (drawn and approved on 2026-12-23, board Last1Questions)

The accounts are there, but their sign-ins can't be read. The bar over the list (`selectionInactive`, radius 6, padding 10 12, lock in `warning`,
13/19 `textSoft`) says so, and the status bar with a `warning` dot. Everything on this computer can be read and changed; changes wait. The bar is
announced once and doesn't take the focus.

| State | The bar | Button | The status bar |
| --- | --- | --- | --- |
| Locked | "Your system's keyring is locked, so my-mail can't sign in. What is on this computer can be read; changes are kept." | Unlock… (the system's own window) | "Unlock your system's keyring to update your mail" |
| That window was closed | "Still locked. Unlock the keyring when it suits you; until then no new mail comes." my-mail doesn't ask again by itself | Unlock… | the same |
| No keyring runs (Linux only) | "No keyring is running on this computer, so my-mail can't sign in. Start GNOME Keyring, KWallet or KeePassXC." | Try again | "No keyring on this computer" |

Once the keyring is open, the bar goes and the mail is updated.

---

## 4. Keyboard

Shortcuts are the core's command list (ARCHITECTURE §9). This table is what it must contain. Where
Outlook and a Linux convention collide, Outlook wins when misfiring it is harmless; otherwise the
Linux convention wins. Single-letter keys are not used, except `?`, so that typing never triggers
actions. Typing does something in two places only, and nothing that is hard to take back: in the calendar's grid it starts a new event (§4.4), in the list
of contacts it goes to a name (§4.5). A Mac has keys of its own: §4.7.

### 4.1 Main window

| Keys | Action | Source / note |
| --- | --- | --- |
| `Ctrl+N` | New: what is on screen, a mail, an event or a contact | Outlook |
| `Ctrl+Shift+M` | New mail, from anywhere | Outlook |
| `Ctrl+Shift+A` · `Ctrl+Shift+C` | New event · new contact, from anywhere in the main window (while writing they attach a file and show Cc, §4.2) | Outlook |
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
| `Ctrl+U` | Mark as unread | Outlook. A message that was just opened stays unread with it, even before it counts as read |
| `Ctrl+H` | Snooze… | our choice (no Outlook key; "hold") |
| `Ctrl+Z` | Undo the last action (repeatable, 20 deep). It also works in Settings, where it undoes an account removal while that toast shows | universal |
| `Ctrl+K`, `Ctrl+Shift+P` | Command palette | owner-approved; VS Code |
| `Ctrl+1` / `Ctrl+2` / `Ctrl+3` | Mail / Calendar / Contacts | Outlook |
| `Alt+Left` (one pane at a time, or the reading pane hidden) | Back to the list; `Esc` too | browsers |
| `Ctrl+Shift+I` | Go to Inbox | Outlook |
| `Ctrl+Y` | Go to folder… | Outlook |
| `Ctrl+Shift+E` | New folder | Outlook ("Create a folder") |
| `Ctrl+O` | Open in its own window | Outlook |
| `Ctrl+W` (in a message's window) | Close it; `Esc` too | every desktop |
| `F2` (on a folder) | Rename it | Outlook, file managers |
| `Delete` (on a folder) | Delete it (to Deleted Items, undoable) | file managers; Outlook has only `Shift+F10`, `D` |
| `Ctrl+B` | Hide / show the folder list | VS Code (no Outlook key; `Alt+F1` is the launcher on Linux desktops) |
| `Ctrl+Shift+B` | Hide / show the reading pane (in Mail, from 740 up) | our choice, beside `Ctrl+B`; while writing it shows Bcc (§4.2) |
| `F10` | The main menu | GNOME, KDE; not on a Mac |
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
pane (or opens a draft; with the pane hidden it opens the message in the list's place), `Right`/`Left` expand/collapse a conversation, `Space`/`Shift+Space`
page the reading pane, `Menu`/`Shift+F10` opens the context menu. `Right` on an open conversation goes to
its first message, `Left` on a message inside goes back to the conversation.

**In the folder pane**: `Up`/`Down`, `Home`/`End` move without opening anything; `Right` expands, then
goes to the first folder inside; `Left` collapses, then goes to the parent; `Enter` opens the folder
and moves focus to the list, `Space` opens it and stays; on an account both expand and collapse;
`Menu`/`Shift+F10` context menu.

**On a splitter** (a screen reader hears where it stands, "320 wide"): `Left`/`Right` move it 10 px, `Home`/`End` to the narrowest and widest, `Enter` (or a
double-click) back to the first width.

**In the reading pane**: arrows and `Page Up`/`Page Down`/`Space` scroll, `Tab` walks the header,
invitation buttons, pictures bar, attachments and links. `Esc` returns to the list.

**In the agenda**: `Up`/`Down`, `Page Up`/`Page Down`, `Home`/`End` move between events; `Enter` goes to the
details (and opens "2 more"); `Esc` there returns.

**In search**: from the box `Down` goes to the results (as does `Enter`, once they are there; before that it searches at once),
and `Up` on the first result goes back. `Enter` on a message goes to it, on a person takes "Mail from Mara". `Menu`/`Shift+F10`
opens the message's menu, `Delete` deletes it. `Esc` closes the search from both. The filters are one `Tab` stop: `Left`/`Right`, `Enter` or `Space` sets or clears, `Delete` clears. In the recent
searches `Up`/`Down` move, `Enter` searches, `Delete` removes one; the focus stays in the box.

**In menus and the palette**: `Up`/`Down`, `Enter`, `Esc`. In menus only: `Home`/`End` go to the ends,
`Tab`/`Shift+Tab` go on and back like the arrows, first letters jump. After a key a pointer that lies still leaves the line to the
keys; it takes it when it moves. A choice counts once: while the menu fades, a second press on it does nothing.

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
| `Ctrl+Shift+Y` | Encrypt on or off (§3.40) | our choice |

### 4.3 Focus order

- **Main window, at start:** the message list, on the selected (or first) row.
- **`Tab` order:** header (folder toggle → search → reading pane → main menu → Minimise → Maximise → Close) → folder pane (New mail →
  Favourites and folders as one tree, a single tab stop → next-meeting card → Mail → Calendar → Contacts)
  → its splitter → list (Select → Sort and view → Sign in, while the bar shows →
  Focused/Other (one tab stop) → chips (one tab stop, arrows move
  between them) → rows (one tab stop, arrows inside)) → its splitter → reading pane (toolbar, one tab stop with
  arrows inside → the sender's name, which opens the small card → the arrow of the address details → the marks of protection → a notice's buttons →
  invitation buttons → pictures bar buttons → attachments → links in the
  body) → status bar links.
- **Calendar:** header → left pane (New event → the small month, one stop → the calendars, one stop → next-meeting card → the switch) → view bar (Today,
  Earlier, Later, the views as one stop, More) → the all-day row → the grid, one stop → status bar. At the start the grid has the focus, on the present time. The quick look takes the focus, its first button; the
  form starts in Title, or in People for a new meeting, and goes on through its rows, the text, the suggested times and the columns to the action bar.
- **Contacts:** as in mail: left pane → list (Select → Sort → rows, one stop) → toolbar → star → the main buttons → each field's link and Copy → Lately → Separate.
- **One pane at a time:** the arrow back is the first stop of a page's toolbar, in mail, contacts, Settings and "When everybody can"; going back puts
  the focus on the row or button it came from.
- **Search:** box → its × → Sort and view → filters → results → "Search on the server".
- **Agenda:** one tab stop for the list, then the details: toolbar → Join → Copy the link → the text when it scrolls. The
  next-meeting card is three: the card, "Today", "Join".
- **`F6`** jumps between panes and remembers where focus was in each.
- **A pane with only words** (an agenda without a calendar, "Select a meeting to see its details") has the focus on the words, with the ring inside
  the pane's edge, and a screen reader hears them.
- **Writing window:** To (or the text when it is known whom it is for) → Cc → Bcc → Subject → text →
  signature → "Show quoted text" → formatting bar (one tab stop, arrows inside) → attachments → action bar
  (Send → Attach → Encrypt → Discard) → From → Signature. A question before sending takes the focus.
  `Shift+Tab` goes back.
- **Popups and dialogs** take focus when they open and return it to where it was when they close.
  The palette's input has focus. Confirmation dialogs focus the safe button; before a series is cut that is the main one, since the Undo
  time follows (§3.29); so too before an event moves to another calendar, unless guests are told and Undo send is off. Where my-mail must not choose for the user (who tells the others, §3.29), the first choice has the focus and none is chosen.
- **Settings:** it opens with focus on the selected section in the navigation (Accounts the first
  time). The `Tab` order is navigation → the section's controls in reading order → Close, then
  round again. Focus stays inside while it is open. On closing, focus returns to what opened it
  (the main menu's button, or the control that had focus when `Ctrl+,` was pressed). A dialog opened
  from Settings ("Add an account", a confirmation) returns focus to the control in Settings that
  opened it.
- **Toast:** while one shows, `F6` includes it after the last pane. `Tab` inside it goes action →
  Dismiss. When it goes away while focused, focus returns to where it came from.
- **A button that is given the focus waits for a press of its own** (2026-12-25): where the focus goes by itself to a button that sends, deletes,
  answers or confirms, that button takes no `Enter` and no `Space` for 250 ms, so that a double press can't do what nobody has read. Send after the
  bar about encryption, the bars before sending, Accept and Change on an invitation, the first button for several messages, the button that takes the place of another in a row of Import and export, the first button of the quick look (never
  Delete, also when that was used last), of an event's page and of a colleague's
  calendar, the next file's Remove, the next sender's Remove, Delete in the Outbox, "Make them one", "They match", "Don't trust it" and the search for a key.
  A button the user goes to waits for nothing.
- **What goes hands the keyboard on** (2026-12-26). A button that hides itself or is taken away ("Clear flag", "Show once", a category's ×, a
  notice that is answered, a link of the status bar) never keeps the focus and never loses it: it goes to what takes its place, else to what comes
  next, else to what came before, and where nothing is left to the thing it was about: the message, the list, the results, the text of the mail. "Show all" leads to
  the first line it brought. So the next `Space` never repeats what was just done. `KeyboardKeeper` does it for every place.
- **A list that is told anew keeps the focus**: a download's steps, a category that is taken off and a bar that comes change the lines, and don't make them anew.
- **What is higher than its place is read with the keys**: `Up` and `Down` a little, `Page Up` and `Page Down` nearly a page, `Home` and `End` to the ends, from any
  button in it and under it. While somebody writes in a field nothing scrolls by these keys. A text without buttons (a waiting mail, an event) is a `Tab` stop while it is too high, with the ring inside its edge, and there `Space`
  goes a page on too. In a dialog the words scroll and the buttons under them stay, so what has the focus is always in sight.
- **Focus is shown** with a 2 px `focusRing` whenever focus came from the keyboard, and never for
  mouse clicks (`:focus-visible` behaviour).
- **A click on a button does not move the focus** (2026-12-15): text buttons, icon buttons, toolbar
  and window buttons act on click and leave the keyboard focus where it was, as toolbar buttons do
  in the file and mail apps users know and as browsers do for buttons on Linux. `Tab` still
  reaches every enabled button; disabled controls are skipped by `Tab` and reported disabled.
  Fields, lists and the tree take focus on click, because typing and arrows go there next.

### 4.4 The calendar

They act while the calendar is shown and no field has the focus. Outlook's keys were read on Microsoft's page on 2026-12-23.

| Keys | Action | Source / note |
| --- | --- | --- |
| `Ctrl+N` | New event at the chosen time; on a weekend, when the work week that is over is shown and nobody chose a day in it, at the next full hour | Outlook: what is on screen |
| `Ctrl+Shift+Q` | New meeting: the form, starting in People | Outlook |
| `Ctrl+Alt+1` … `5` | Day, Work week, Week, Month, Agenda | Outlook (5 is its Schedule view) |
| `Ctrl+Left` / `Ctrl+Right` | The day, week or month before / after | Outlook moves a day; new Outlook's `Ctrl+Alt+arrows` switches workspaces on GNOME |
| `Alt+Up` / `Alt+Down` · `Alt+Page Up` / `Alt+Page Down` | A week · a month back / on | Outlook |
| `Ctrl+T`, `Alt+Shift+Home` | Today | our choice; new Outlook |
| `Ctrl+G` | Go to a date | Outlook |
| `Ctrl+.` / `Ctrl+Shift+.` | Next / previous event | as in the message list |
| `Up`, `Down`, `Left`, `Right` | Half an hour, or a day. An event is one stop, overlapping ones from left to right | |
| `Home` / `End` · `Page Up` / `Page Down` | The ends of the work day · a screen | |
| `Enter` | The quick look; on free time a new event | Outlook |
| any letter or digit | A new event that begins with it | Outlook. `?` still opens the shortcuts |
| `Ctrl+O` | The event in its own window | as for messages |
| `F2` | Change the title in place | |
| `Delete` | Delete, cancel or decline | Outlook |
| `Shift+Up` / `Shift+Down` | On free time a longer choice; on an event shorter / longer by 15 minutes | |
| `Ctrl+Shift+arrows`, then `Enter` or `Esc` | Move the event by 15 minutes or a day; drop it, or put it back. Past the shown days the view goes along (§3.29) | our choice; nothing is sent before `Enter` |
| `Ctrl+Shift+V` | Move to a calendar… (§3.29) | as "Move to…" in mail; on a Mac ⇧⌘M |
| `Ctrl++` / `Ctrl+-` | Taller / lower hours | in place of the zoom of a message |
| `Menu`, `Shift+F10` | The menu of the event or the calendar | universal |
| `Space` (in the list of calendars) | Show or hide | |
| `Delete` (in the list of calendars) | Delete the calendar, after a question; take a shared one out of the list (§3.27) | |
| `Ctrl+Enter`, `Alt+S` · `Ctrl+W` (in the form) | Send or Save · close and keep | as in the writing window |

### 4.5 Contacts

| Keys | Action | Source / note |
| --- | --- | --- |
| `Ctrl+N` | New contact | Outlook: what is on screen |
| any letter | Goes to the first name with it | address books |
| `Enter` · `Esc` | To the person · back to the list | |
| `Ctrl+R` | Write to the person | |
| `F2` · `Delete` | Edit · delete (undoable) | |
| `Ctrl+S` · `Esc` (in the form) | Save · leave (undoable) | |
| `Enter` on a name in a message | The small card (§3.38) | |

### 4.6 Rules and encryption

| Keys | Action |
| --- | --- |
| `Alt+Up` / `Alt+Down` on a rule | Change the order |
| `Space` · `Enter` · `Delete` on a rule | Switch it · edit it · delete it (undoable) |
| `Ctrl+S` · `Esc` in the editor | Save · leave (undoable) |
| `Ctrl+Shift+Y` in the writing window | Encrypt on or off |
| `Enter` on a mark under the sender | What it means (§3.39) |

Labels have no key of their own, as categories have none: they are in the menus and the palette ("Labels…"). `Ctrl+Shift+L`, which the drawings' notes
named for it, is the bulleted list while writing and the flag on a Mac.

### 4.7 On a Mac, and what Windows adds

`Ctrl` is ⌘ and `Shift` is ⇧ wherever these tables say nothing else. Apple's reserved keys come first, then Outlook for Mac's, then ours. The interface
writes them with Apple's signs in the order ⌃⌥⇧⌘. The list of shortcuts (§3.14) shows these, with the part of the present place first.

| Action | Linux, Windows | Mac | Why there |
| --- | --- | --- | --- |
| Archive | `Backspace` | ⌃E | Outlook; ⌫ deletes on a Mac |
| Delete · for good | `Delete` · `Shift+Delete` | ⌫ · ⇧⌫ | |
| Move to… · New folder | `Ctrl+Shift+V` · `Ctrl+Shift+E` | ⇧⌘M · ⇧⌘N | Outlook |
| Snooze… | `Ctrl+H` | ⇧⌘H | ⌘H hides the app |
| Flag | `Insert` | ⇧⌘L | there is no Insert key; Apple's own in Mail on iCloud.com |
| Mark as read · unread | `Ctrl+Q` · `Ctrl+U` | ⌘T · ⇧⌘T | ⌘Q quits; Outlook |
| Forward | `Ctrl+F` | ⌘J | ⌘F is find; Outlook |
| Search | `Ctrl+E` | ⌥⌘F | Apple's key for the search field |
| Next · previous message | `Ctrl+.` · `Ctrl+Shift+.` | ⌃] · ⌃[ | ⌘. cancels; Outlook |
| Focused or Other | `Ctrl+Tab` | ⌃⇥ | the same key |
| Folder list | `Ctrl+B` | ⌃⌘S | Apple Mail's sidebar |
| Reading pane · main menu | `Ctrl+Shift+B` · `F10` | ⇧⌘B · none | ours; the menu bar is the main menu |
| Sync now | `F9` | ⌃⌘K | Outlook |
| One row on or off | `Ctrl+Space` | ⌘↩ | ⌘Space and ⌃Space belong to the system |
| The menu of what is chosen | `Shift+F10` | ⌃↩ | the system's own from macOS 15 on; before that the menu bar |
| Paste without formatting | `Ctrl+Shift+V` | ⌥⇧⌘V | macOS |
| Discard the draft | `Ctrl+Shift+D` | none | ⇧⌘D sends in Apple Mail, so it must never discard |
| Close · quit | `Ctrl+W` · none | ⌘W · ⌘Q | macOS |

`F2` and `F6` stay (with fn on a laptop). The palette is ⌘K, and ⇧⌘P in the writing window, where ⌘K makes a link.

**The calendar, contacts, rules and Encrypt** (approved on 2026-12-23, board Last2SharedAndMac):

| Action | Linux, Windows | Mac | Why there |
| --- | --- | --- | --- |
| New event · new contact, in their place | `Ctrl+N` | ⌘N | Outlook |
| The same from anywhere | `Ctrl+Shift+A` · `Ctrl+Shift+C` | none | Apple reserves ⇧⌘A and ⇧⌘C; ⌘2 or ⌘3, then ⌘N, or the File menu |
| New meeting | `Ctrl+Shift+Q` | ⌥⌘N | ours; ⇧⌘Q logs out |
| Today | `Ctrl+T` | ⌘T | Outlook and Apple Calendar |
| Go to a date | `Ctrl+G` | ⇧⌘T | Apple Calendar; ⌘G finds the next |
| Earlier · later | `Ctrl+Left` · `Ctrl+Right` | ⌥⌘← · ⌥⌘→ | Outlook; ⌃← and ⌃→ change the desktop |
| A week back · on | `Alt+Up` · `Alt+Down` | ⌥⌘↑ · ⌥⌘↓ | ours, beside the last |
| A month back · on | `Alt+Page Up` · `Alt+Page Down` | ⌥⌘⇞ · ⌥⌘⇟ | ours, beside the last |
| Day … Agenda | `Ctrl+Alt+1` … `5` | ⌥⌘1 … ⌥⌘5 | ours; ⌘1 to ⌘3 are the places |
| Next · previous event or person | `Ctrl+.` · `Ctrl+Shift+.` | ⌃] · ⌃[ | Outlook's for contacts, and as in mail |
| In its own window · delete | `Ctrl+O` · `Delete` | ⌘O · ⌫ | Outlook |
| Move an event | `Ctrl+Shift+arrows` | ⌃⌥ and the arrows | Apple Calendar, with the same steps |
| Taller · lower hours | `Ctrl++` · `Ctrl+-` | ⌘+ · ⌘− | as zoom elsewhere |
| Send or save · close and keep | `Ctrl+Enter` · `Ctrl+W` | ⌘↩ · ⌘W | as when writing |
| Write to a person · save | `Ctrl+R` · `Ctrl+S` | ⌘R · ⌘S | as reply; Outlook |
| A rule up · down | `Alt+Up` · `Alt+Down` | ⌥↑ · ⌥↓ | ours |
| Encrypt | `Ctrl+Shift+Y` | ⇧⌘Y | ours |
| Back, one pane at a time | `Alt+Left`, `Esc` | ⌘[, Esc | ours |

The arrows, ↩, Space, `F2`, ⇧ with the arrows and typing are the same everywhere. **A key belongs to the place that is shown**: ⌘T is Today in the
calendar and Mark as read in mail, so in the calendar the Message menu must not take it. The same holds for ⇧⌘T, Go to a date there and Mark as unread
in mail.

With VoiceOver, ⌃⌥ can be its own key; an event is then moved in its form, under When, or with Caps Lock as VoiceOver's key.

To try on a Mac: whether a service of the system holds ⇧⌘Y, and ⌥⌘ with digits on keyboards that need Shift for them.

**Windows** adds three of the system's own at the end of the list of shortcuts: Close `Alt+F4`, Window menu `Alt+Space`, Snap layouts `Win+Z`.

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
- **A message is read like any text.** `Enter` in the list goes to it, and the screen reader reads it from the
  sender's line on. Its own keys go on from there: by line, word and letter with the arrows, to the end with
  "read all". There is no key of ours to learn and nothing looks different; the message scrolls along.
  Words only it says: "Message text begins, amber." and "Message text ends, amber." around what the sender wrote (the word changes and is
  in no message; for a message that tries to imitate it, six digits by chance), "The message says: …" before a line that speaks of the message text itself, and "This is
  too long to read here to its end."
- **Announcements** (`Accessible.announce`, Qt 6.8+): toasts (polite; errors assertive), sync state
  changes (polite, de-duplicated), search result counts. A bar, a notice and a failure are said when they come, and again when their words change;
  the same words are not said twice, unless the same button was pressed again (2026-12-26). So is what is wrong with a field, by the field itself; the
  person whom `Enter` would take from the suggestions; the month after "Next month"; and the width of a splitter. The undo-send countdown is announced
  once: "Sending in 10 seconds. Press Control Z to undo." ("Command Z" on a Mac).
- **The screens of 2026-12-23** say what they are heard as in their own sections: the calendar §3.30, contacts §3.37, protection §3.39 and §3.40, rules
  §3.42, narrow windows §3.44. The bars over a list or grid are announced once and don't take the focus. Progress of an import is said at a quarter,
  half, three quarters and the end; the results of adding an account one by one.
- **Not by colour alone.** Unread: weight and dot. Calendars: a shape and the name with the colour. How an event's time is meant: its form and a word. Selected: a row or folder has its fill, and its name or text stands beside it; a chip has fill and outline. Flagged, importance and errors: icon plus text. Focus: ring. Links in bodies: underlined.
- **Contrast** as in §2.2, checked by `theme_contrast` for both themes (default accent; every accent
  once the accent setting exists). Higher
  contrast follows the portal.
- **Targets**: every pointer target is at least 24 × 24 (WCAG 2.2 AA 2.5.8). Ours are 32 or more,
  except the recipient-chip remove button, which is drawn at 20 and has a 24 px hit area. Text at 90 % makes nothing lower than that: compact folders,
  small controls, whole-day events and the days of the small month stop at 24 (`Theme.scaledTarget`). The events in a month's day are 20, as drawn:
  the day itself is the larger way to the same (it opens with all its events), which the rule allows.
- **Keyboard**: everything in §4. No keyboard trap: the HTML body view hands `Tab` back to the app
  after its last link.
- **Tooltips** appear after 600 ms on hover and on keyboard focus, stay while pointed at, and close
  with `Esc` (WCAG 1.4.13). They include the shortcut. In a list they show for the row the keys are on. Why something can't be done now is never only
  in a tooltip: no key reaches a button that is off, so the reason stands beside it (2026-12-26).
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
  before a screen is called done. On Windows and macOS the same is checked with a screen reader of that system before it counts as supported.

---

## 6. Words

**English only, for good** (the owner's rule, 2026-12-15). There are no translations and no other
languages, so there is no localisation layer and no room left for text expansion.

- **British spelling**, as drawn and as in the project's docs: Favourites, colour, organisation,
  minimise.
- **Sentence case** everywhere: buttons, titles, menu items, tabs ("Reply all", "Move to folder…"). One exception: the Mac's menu bar, Dock menu and
  notification buttons, which are the system's ("Reply All", §3.46).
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
  shown exactly as the server gives them, even when the mailbox's language isn't English. Gmail keeps its own words: labels, All Mail, Spam, Bin or
  Trash (§3.36).
- **Our name** is "my-mail", always lower case.
- **Accounts** are named by display name and address together ("Alex Morgan
  <alex.morgan@example.com>") wherever they are listed. A message that must be unambiguous uses the
  address alone ("Removed sam.lee@example.org from my-mail."). Their kind is "Work" or "Personal",
  then the service, "Microsoft 365", "Outlook.com", "Gmail", "Google Workspace", "iCloud", "Yahoo" or "Fastmail", then how it signs in where there is more than one way
  ("app password", "own client"). Any other is "Mail server · mail.example.org" (§3.10).
- **Waiting** is said with the thing waited for and an ellipsis ("Waiting for Microsoft…", "Getting
  your folders…"), never "Loading…" or "Please wait".
- **The keyring** is "your system's keyring" to users. The standard is named only where it helps
  fix the problem ("the freedesktop Secret Service standard"), together with programs that provide
  it.
- **Protection**: "encrypted", "signed", "key" and "certificate"; "S/MIME" and "OpenPGP" only in the details (§3.39).
- **Reassurance is explicit** where users fear loss: "Nothing was added.", "nothing is lost while you
  wait", "Its mail stays on the server.", "Nothing changes on the server."

New strings in the drawings of 2026-12-15 (exact, with their place):

| Where | Strings |
| --- | --- |
| Sign-in (§3.3; the first card's words are corrected there on 2026-12-23) | "Back", "Finish signing in in your browser", "Waiting for Microsoft…", "Didn't see a page? Open it again", "Copy the link to use another browser", "Couldn't open your browser", "Try the browser again", "Getting your mail…", "Getting your folders…", "Sign-in was cancelled", "This account is already in my-mail", "Go to it", "Add another account", "You're offline", "Your organisation's rules don't allow signing in from here", "Couldn't sign in", "Details", "Copy", "Copy details", "Unlock your keyring to finish", "Continue", "my-mail needs a keyring", plus the paragraphs and notes quoted in §3.3 |
| Sign-in, more states (§3.3, 11–14 and 6b) | "That was a different account", "This sign-in is for this account. On Microsoft's page, choose it, or "Use another account" and enter its address.", "Nothing was changed.", "This account was removed", "<name> was removed from my-mail while you were signing in, so the sign-in wasn't kept.", "Add it again", "Couldn't save your sign-in", "Your keyring didn't accept it, so the account wasn't added. Your Microsoft sign-in itself worked.", "Couldn't save the account", "my-mail couldn't write to its data on this computer; the disk may be full. The account wasn't added.", "Connect to the internet, then try again." |
| Settings (§3.9) | "Settings", "Close", "Accounts", "Appearance", "Mail", "Rules", "Calendar", "Writing", "Encryption", "Automatic replies", "Notifications", "Import and export", "Keyboard", "About" |
| Settings → Accounts (§3.10) | "The order here is the order in the folder list. Drag a row, or press Alt+Up and Alt+Down.", "Work · Microsoft 365", "Personal · Outlook.com", "· your organisation's own app registration", "Needs you to sign in again: its mail is not updating", "Sign in again", "More for this account", "Move up", "Move down", "Remove from my-mail", "Add an account", "Removing an account deletes only what my-mail keeps on this computer: its cached mail and its sign-in in your keyring. Nothing changes on the server." |
| Toast (§3.8) | "Removed <address> from my-mail. Its mail stays on the server.", "Undo", "Dismiss" |
| Error toasts for accounts (§3.8, §3.10; written 2026-12-15 by the rule above, not drawn, approved by the owner, 2026-12-24: the drawn error toast with other words) | "Couldn't move <address>. The list is back as it was.", "Couldn't remove <address>. It's still in my-mail; try again.", "Couldn't finish removing <address>. my-mail finishes it the next time it starts.", "Couldn't bring back <address>. It stays removed." |

New strings in the drawings of 2026-12-22 (exact), and the few written to go with them:

| Where | Strings |
| --- | --- |
| The header (§3.1, 2026-12-23) | "Hide the reading pane", "Show the reading pane", "Main menu", "Minimise", "Maximise", "Restore", "Close", "Search", "Close the search", "Back to Inbox", "Back to the results"; the menu: "Sync now", "Command palette…", "Automatic replies…", "Import and export…", "Settings", "Keyboard shortcuts", "Check for a new version…", "About my-mail" |
| The list (§3.1, §3.6) | "Focused", "Other · 3", "You're all caught up", "New mail shows up here.", "Nothing in Archive", "No unread messages", "Show all", "Nothing in Focused", "3 new in Other", "Sign in again to keep Work up to date.", "Sign in" |
| The list, not drawn, approved by the owner, 2026-12-24 | "No flagged messages", "No messages to you", "No messages with files"; the Sort and view menu: "Sort by", "Date", "From", "Subject", "Newest first", "Oldest first", "A to Z", "Z to A", "Show as conversations", "Show previews", "Density", "Comfortable", "Compact"; for screen readers, a row not read yet: "Getting this message…" |
| The list, when its data can't be read, and Other when empty (not drawn, approved by the owner, 2026-12-24) | "Couldn't show Inbox", "my-mail couldn't read its data on this computer.", "Try again"; "Nothing in Other"; "Show Other" (nothing new there) |
| A draft that only this computer has (approved without a drawing) | "On this computer" (the row, and several of them selected), "Draft discarded", "3 drafts discarded", "Moved 2 messages to Deleted Items · 1 draft discarded", "Couldn't discard the draft. It isn't a draft any more." (or the usual reason), "Couldn't discard all of them.", "Only on this computer" (why a command rests in the palette) |
| A row's fallbacks (not drawn, approved by the owner, 2026-12-24) | "(No subject)", "(Unknown sender)", "(No recipients)", "To: Alex, Sam and 4 more" |
| The status bar, drawn on 2026-12-23 (§3.34, §3.48) | "Unlock your system's keyring to update your mail", "No keyring on this computer", "Club: the server leads into this network" |
| The status bar's further states (not drawn, approved by the owner, 2026-12-24) | "Synced", "Synced 5 min ago", "Synced 3 h ago", "Synced yesterday", "Synced 2 days ago"; " · trying again in 5 min" (or "in 2 h", or without a time) after any of: "Couldn't update Work", "Work has no mailbox my-mail can reach", "Work doesn't let my-mail read its mail: your organisation decides that", "Work's mailbox is full", "Unlock your system's keyring to update Work", "Couldn't use the sign-in of Work", "Couldn't save mail on this computer: the disk may be full" |
| The status bar: trouble of other providers (2026-12-23, not drawn, approved by the owner, 2026-12-24; the usual " · trying again in 5 min" follows) | "Club: my-mail needs one more permission", "Club: the Gmail API is off", "Club: no secure connection to the server"; a server inside the user's network as drawn above (§3.34) |
| Said to screen readers when a list was filtered, sorted or switched | "12 conversations", "1 message", or the empty list's title |
| The folder pane, not drawn, approved by the owner, 2026-12-24 | "Open", "Expand", "Collapse", "Add to Favourites", "Remove from Favourites" |
| The reading pane (§3.1, M3) | "3 messages selected", "Couldn't load this message.", above a text the server doesn't give to its end, until §3.1's approved bar is built, "[The mail server sent only part of this message. Open it again to try once more.]", "Microsoft didn't answer as expected. Trying again usually helps.", "Try again", "Copy details", "Downloading… 4.1 of 12 MB", "Couldn't download.", "3 KB · my-mail doesn't open programs", "Save all", "3 messages", "You accepted", "Change", "This meeting was cancelled", "Remove from calendar"; and, undrawn, approved by the owner, 2026-12-24: "You said maybe", "You declined", "Getting this message…" (for screen readers), "Block pictures from Priya", "Copied" |
| The reading pane: why something couldn't be done, at other providers (2026-12-23, not drawn, approved by the owner, 2026-12-24) | "my-mail needs one more permission for this. Sign in again and allow what is asked.", "The Gmail API is off. Press Enable on its page at Google, wait a minute, then try again.", "Your mail server can't be reached safely from this network. my-mail tries again by itself; another network may help." (§3.34), "There is no secure connection to your mail server, so nothing was sent. Try again later, or in another network." |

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
| Categories (§3.13) | "Find or create a category", "New category…", "Manage categories…", "3 of 12", "all 12", "Colour: teal", "Outlook has the same 25 colours.", "Create and add", "Categories in Work", "They are kept in your mailbox, so Outlook shows the same ones." (the two sentences with Outlook only for accounts at Microsoft) |
| Proposing a time (§3.1, §3.13) | "Propose a new time", "Your answer", "Note to the organiser (optional)", "Propose", "It is Thursday 17 December, 14:00–15:00 now", "Proposed a new time for “Q1 planning”", in the calendar "Proposed a new time for “Q1 planning”. Priya Raman is told in 10 s", "You said maybe and proposed Friday 18 December, 14:00–15:00", "Said maybe and proposes this time instead of Thursday 17 December, 14:00–15:00", "Couldn't send your answer “Q1 planning”. The organiser takes no other time for this meeting. You can still answer it.", "… The time you proposed is over by now.", in the calendar "Couldn't save “Q1 planning”. The time you proposed is over by now.", palette: "Not for this meeting" |
| Times (§3.5, §3.13) | "Later today", "Tomorrow", "This weekend", "Next week", "Choose a date and time…", "Today", "This week", "Choose a date…", "No date", "Flag with a date", "Time", "Due Friday 18 December" |
| The source and the file (§3.12) | "Message source", "This is the beginning of a long message. “Save as file…” has all of it.", "Couldn't load the source", "Try again", "The message is saved.", "Couldn't save the message. The disk is full." |
| Flagged and Snoozed (§3.13) | "Overdue", "Today", "Tomorrow", "This week", "Later", "No date", "Back today", "Back tomorrow", "Back this week", "Back later", "Soonest first", "Latest first" |
| Palette and shortcuts (§3.4, §3.14) | "Type a command or a folder…", "Until when?", "No command matches “xyz”", "Search mail for “xyz”", "Keyboard shortcuts", "Find a shortcut", "Everything else is in the command palette: press Ctrl+K and type what you want to do." |
| Forms of an event (not drawn, approved by the owner, 2026-12-25) | "Give the event a title.", "Choose a day." (a week without a day), the buttons beside "After 10 times" "Once less often" and "Once more often", for screen readers "Choose a day" and "Last day", the toast "Couldn't save “Lunch with Sam”." with "Try again", and "Sending…" or "Saving…" beside Discard |
| Not drawn, written by the same rules, approved by the owner, 2026-12-24 | "No category matches “x”.", "No shortcut matches “x”.", "Give the folder a name.", "Give the category a name.", "There is already a category called Travel.", "Type a time like 08:00.", "Choose a time that is still to come.", "The name is too long.", "No time matches “x”", "Due today", "Due tomorrow" |

Writing and sending (M5):

| Where | Strings |
| --- | --- |
| The writing window (§3.2) | "New message", "Close and keep the draft", "Send", "Attach", "Discard draft", "Open in its own window", "From", "Signature", "No signature", "Edit signatures…", "To", "Cc", "Bcc", "Subject", "14 more", "Show quoted text", "Hide quoted text" |
| The text (§3.2) | "Bold", "Italic", "Underline", "Bulleted list", "Numbered list", "Quote", "Link", "Picture", "Text colour", "Automatic", "Clear formatting", "More formatting", "Text", "Address", "Insert link", "Edit", "Copy", "Remove link", "Fit to the text", "Small", "Original size", "Describe the picture…", "Send as an attachment", "Cut", "Copy", "Paste", "Paste without formatting", "Select all", "Add to dictionary", "Ignore", "Remove from dictionary" |
| Not drawn, written by the same rules, approved by the owner, 2026-12-24 | "Change link", "Edit the link", "This isn't an address a link can have", "What the picture shows, for people who can't see it", "Done", "Select a message to see what it waits for", "Drop to attach 1 file", "None" (no signature) |
| Settings → Writing (§3.9) | "Signatures", "Add a signature", "Name", "Delete this signature", "Which signature goes where", "New messages", "Replies and forwards", "Undo send", "How long a message waits after Send, so that it can be taken back.", "No signatures yet", "Your name and contact details, added below what you write.", "Spelling", "Words that my-mail doesn't know get a line under them while you write. Right-click one for suggestions. Nothing you write leaves this computer for it.", "Check spelling", "Languages", "The languages of my desktop", "None installed", "None of these", "A word is right when one of them knows it.", "There is no dictionary for Turkish on this computer. Your software centre has them, under “hunspell”.", "Flatpak installs those of the languages it is set to.", "Windows brings one with each language you add in its settings.", "macOS has those of the languages in its settings, under Keyboard.", "The dictionary for Turkish is damaged, so it is not used.", "Couldn't keep your dictionary. The change lasts until my-mail is closed." |

The agenda, search and notifications (D1, M6):

| Where | Strings |
| --- | --- |
| Agenda (§3.15) | "Agenda", "Today", "Tomorrow", "All day", "2 more", "Join", "Online", "Room 4 and online", "Online · not answered yet", "Overlaps with Supplier call", "Nothing today", "The next meeting is tomorrow at 09:30.", "Your agenda isn't on this computer yet", "It loads when you're back online.", "Try again" |
| An event (§3.15) | "Mail everyone", "Open in Outlook on the web", "Today, 10:00–10:15 · in 12 min", "Online, Microsoft Teams", "Every weekday", "Copy the link", "Copied", "Mara Lindqvist invited 4 people", "You", "Organiser", "Accepted", "Maybe", "Declined", "No answer yet" |
| The card (§3.15) | "Next · in 12 min", "Next · 11:30", "Now · ends in 9 min", "Supplier call overlaps", "All day · Release week 2.4", "Nothing else today", "Nothing today", "Tomorrow 09:30 · Online", "As of 08:30, you're offline" |
| Search (§3.16) | "Recent searches", "Clear recent searches", "Clear the search", "Results for “budget”", "People", "Messages", "Mail from Mara", "From", "Date", "Folder", "Unread", "Flagged", "Has files", "From Nadia Torres", "Today", "Last 7 days", "Last 30 days", "This year", "Between two dates…", "Searched the mail on this computer, back to 15 September.", "Search on the server", "Searching Microsoft…", "On the server · 12", "You're offline, so only the mail on this computer was searched.", "No results for “bugdet”", "Check the spelling, try fewer words, or look further back.", "5 results for “budget”", "Esc goes back to Inbox" |
| Not drawn: search at several servers (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24; the forms for several accounts in §3.16) | "Searching Google…", "Searching Work and Personal…", "Searching 3 accounts…", "Couldn't search the server of Personal.", "Personal needs you to sign in again before its server is searched.", "The server of Work can't search for this. Only its mail on this computer was searched.", "Work gave only a part of what it found. Another word or a filter narrows it down.", "Searched the mail on this computer and on the server." |
| Notifications (§3.17) | "What notifications show", "Sender, subject and first line", "The most useful on your own desk", "Sender only", "For a shared screen", "Only that there is new mail", "Nothing about the message or the account" |
| Not drawn, written by the same rules, approved by the owner, 2026-12-24 | "Select a meeting to see its details", "This meeting isn't in your calendar any more.", "Loading your agenda…", "Couldn't load your agenda", "No calendar", "Newest first", "Best match first", "Nobody in these results", "No folder in these results", "Between two dates", "Show results", "Remove budget" |

Settings, automatic replies and what is around them (M7):

| Where | Strings |
| --- | --- |
| Appearance (§3.18) | "Theme", "System", "Light", "Dark", "Your desktop is dark now, and my-mail follows it.", "Accent colour", "From your desktop", "Darken messages", "In the dark theme. Each message has a button for the colours it was sent in.", "Density", "How close the rows of the lists are.", "Text size", "For the whole window. Ctrl + and − change only the message.", "Motion", "Reduced", "Full", "System follows your desktop's setting.", "Use the desktop's title bar", "The window buttons move there; the header keeps the rest.", the accents "Blue", "Purple", "Pink", "Red", "Orange", "Yellow", "Green", "Graphite" |
| Mail (§3.19) | "Reading", "Show as conversations", "Messages and their answers are one row in the list.", "Show previews", "Mark as read", "When I open it", "After 3 seconds", "Only when I mark it", "After archiving, deleting or moving", "Open the next message", "Open the previous message", "Open nothing", "Pictures from the internet", "Allowed senders", "Mail on this computer", "Keep text and files for", "Newer mail opens without a connection.", "Mail that came after you freed up space opens without a connection.", "Space used", "Free up space", "Links to mail addresses", "Open them in my-mail" |
| Keyboard, About (§3.20, §3.21) | "Every command is in the command palette, with or without a key.", "Copy details", "Nothing is tracked.", "Free and open source, for good", "Read the licence", "Source code", "Report a problem", "Made with", "Show their licences", "Released on 20 January 2027", "my-mail never looks for a newer version by itself.", "Check for a new version" (all states: §3.47) |
| Automatic replies (§3.22) | "Off", "On", "Between two dates", "What it says", "Your organisation", "Everyone else", "Who gets it", "Anyone", "My contacts", "Nobody", "Copy the other text", "Turn on", "Save changes", "Discard changes", "Each person gets it once, however often they write.", "People still get the text from before.", "Your text is kept.", "The end is before the start." |
| Reminders and links (§3.23) | "Automatic replies on until Thu 08:00", "Automatic replies are on in Work and Personal.", "Turn off", "Show", "Open mail links from other apps in my-mail?", "Show me how", "Don't ask again", "Open mail links in my-mail", "Your desktop decides which app opens them, and apps can't change that for you.", "Try a mail link", "Your message to mara.lindqvist@example.com opens when an account is added.", "The link wanted to attach a file. my-mail doesn't let links do that." |
| First days, crashes (§3.24) | "Faster with the keyboard", "All shortcuts", "Got it", "my-mail stopped unexpectedly. This is your text as of 09:51.", "my-mail stopped unexpectedly. 3 drafts were open.", "Open them", "1 message is still waiting to send", "This draft was also changed on another device, at 10:04.", "Show the other", "Keep this one" |
| Conversations, windows (§3.25, §3.26) | "34 messages · 2 unread · Jonas, Mara, Priya and 5 more", "Oldest first", "Show 29 more messages, 24 November to 13 December", "12 of them aren't on this computer yet. They load when you're back online.", "Show 29 more", "Open in its own window" |
| Not drawn, approved by the owner, 2026-12-24: settings | "None yet" (allowed senders), "Couldn't free up space. Your mail is as it was.", "Couldn't open your browser.", "Couldn't ask the desktop to open a mail link.", "Close this window" (the keys of a message's window) |
| Not drawn, approved by the owner, 2026-12-24: automatic replies | "On until 4 January 2027 08:00", "They start tomorrow 17:00", "UTC+1 · same time as here", "Automatic replies are off in Work", "Couldn't turn off the automatic replies. They are still on.", "my-mail isn't sure your last change was saved." with "Look again" (`warning`, over the form), "my-mail isn't sure the automatic replies are off." and "… are on again." (2026-12-23, as the toast "my-mail isn't sure “…” was sent": no answer came and it is being looked for), "Couldn't turn the automatic replies on again. They are still off.", "3 messages are still waiting to send" |
| Not drawn, approved by the owner, 2026-12-24: automatic replies, why they couldn't be saved at other providers (2026-12-23; the middle of "Couldn't save the changes. …; people still get the text from before.") | "my-mail needs one more permission", "The Gmail API is off", "Your mail server can't be reached safely from this network", "There is no secure connection to your mail server" |
| Not drawn, approved by the owner, 2026-12-24: another version of a draft | "Couldn't delete the other version. You're offline. Both are in Drafts.", "“Offsite” was sent or changed on another device. What is written here is a draft of its own now.", "“Offsite” was sent from another device. It is in Sent Items." (it was discarded here), "An earlier version of “Offsite” was sent or changed on another device. It may still be in Drafts." (the message itself is sent, may be, or was discarded; 2026-12-26), "“Offsite” was sent with a change made on another device. Sent Items has what was sent." |
| Not drawn, approved by the owner, 2026-12-24: a copy that was on the server alone | "“Lunch” was changed on another device too. That version is still in Drafts.", "“Lunch” was sent from another device. It is in Sent Items." |
| Not drawn, approved by the owner, 2026-12-24: something in the Outbox that was not done (the error toast; ": the disk may be full" only when it may be) | "Couldn't delete the message: the disk may be full. It is still in the Outbox.", and so "Couldn't send the message…", "Couldn't send the message without its files…", "Couldn't remove the message…" (after "It was sent, remove it"), "Couldn't look in Sent Items again…"; "The message has changed meanwhile." in place of the last sentence when it has; "Couldn't show the text of the message." with the usual reason; "Couldn't bring back the message. It stays deleted.", "Couldn't bring back the draft. It stays discarded.", "Couldn't delete the other version: the disk may be full. Both are in Drafts." |
| Not drawn, approved by the owner, 2026-12-24: other ends of a message in the Outbox | "Too late: the message is on its way.", "The message you deleted had been sent already. It is in Sent Items.", "2 files couldn't be uploaded. Nobody has received it yet. Try again, or remove the files." When my-mail's own copy of an attached file is no longer what was attached, or can't be read: "my-mail's copy of plan.pdf is damaged or gone, so the message wasn't sent. Attach the file again." |
| Not drawn, approved by the owner, 2026-12-24: something in an open mail that was not done (the bar over its text, `warning`) | "Couldn't change the account: the disk may be full. The message keeps the one it had.", "Couldn't add the picture…", "Couldn't attach the picture as a file…", "Couldn't remove the file… It is still attached.", "Couldn't upload the file again…"; for a signature, as a toast: "This picture can't be shown in a signature." |
| Not drawn, approved by the owner, 2026-12-24: a file that was still being copied when the draft was discarded or my-mail closed | "This wasn't copied completely. Attach it again." (on its card) |
| Not drawn, written by the same rules, approved by the owner, 2026-12-24 | "Turn off the automatic replies", "Copy the command", "Show the allowed senders", "Don't show these keys again" (said by screen readers) |

The screens of 2026-12-23. The drawn words are quoted in §3.27 to §3.48 and in the corrected older sections, and are exact there; this table has what is not drawn, written by the same rules and approved with the boards:

| Where | Strings |
| --- | --- |
| Not drawn: the calendar's dates and states (§3.27, §3.30) | "Nothing this month", "Couldn't load January 2027. Try again", "No date matches “xyz”", "3 more on Saturday" |
| Not drawn: events (§3.28, §3.29) | "New event", "Edit “Design review”", "Give the event a calendar.", "Send changes to 5 people", "Save", "Invite people…", "At the start", "No reminder", "Discarded “Release retrospective”" (Undo), "Your changes from 09:41 aren't sent yet." (Go on, Discard), "Never ends", "After 10 times", "The second Wednesday of every month", "Changed from the series", "Taken until 14:30", "Couldn't open this event.", "2 more can't", "2 more may be busy", "3 aren't known" |
| Not drawn: the calendar's core (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24; whole sentences in §3.27 to §3.29) | "Clocks go forward", "Clocks go back, this hour comes twice", "It becomes 03:30.", "This is the first one, CEST.", "This repeats very often. my-mail shows it only up to Tue 9 March.", "Show event", "3 series aren't shown in full, because they repeat very often.", "Show which", "This repeats in a way my-mail can't work out. Only the first day is shown, and there are no reminders for the others.", "Stays as it is", "Change the whole series?", "3 meetings lose what is different in them", "2 called-off meetings may come back" |
| How it stands with the calendars (2026-12-25; not drawn, written by the same rules, listed for the owner; §3.28, §3.30) | "Couldn't update the calendars of Work", "“Backup check” isn't shown in full, because it repeats very often.", "This repeats very often. my-mail doesn't show all of it.", "Nothing this month. Click a day to add something, or press Enter there.", "Too late to take that back: “Site visit” isn't waiting for you any more.", "Too late to take that back.", "“Site visit” isn't waiting for you any more, so nothing was done.", "That change isn't waiting for you any more, so nothing was done.", "Couldn't save that change." |
| After a series was cut, and changes that need each other (2026-12-25; not drawn, written by the same rules; whole sentences in §3.29, §3.30) | "They are in the new series.", "In the new series they are like the others.", "Open them to change them again.", "What was different in it is gone.", "Cancel it there…", "Cancel them there…", "The new series doesn't have this:", "Discard “Site visit”?", "1 later change to it goes too, as it needs this one.", "Discard both", "Discard them all", "Take that over", "“Offsite” is saved, but the server keeps something about it in another way.", "The calendar server of Work doesn't answer.", "not all of them", "in one fixed time zone", "cut short" |
| An event's files (approved without a drawing, 2026-12-25; §3.28, §3.30) | "Can't be opened from here" under a file that is only named, "Couldn't save “Offsite”. my-mail's copy of an attached file is damaged or gone. Attach the file again." |
| Files: links, and what is not as wished (2026-12-25; not drawn, written by the same rules; §3.1, §3.28, §3.29) | "Link to a file · opens drive.example.com" (without a known address "Link to a file"), "Saved “Offsite”, but its files may not be as you wanted." (Show) |
| Not drawn: the calendar's toasts | "Saved “Lunch with Sam” for Fri 18 December, 12:30" (Undo), "Invitation sent", "Couldn't cancel “Design review”. It is still in the calendar.", "my-mail isn't sure the invitation “Offsite” was sent." (Show), "Copied to Work · Calendar" (Undo) |
| Not drawn: who tells the others (§3.29, §3.35), labels from Google Takeout (§3.43), signatures for others and hidden recipients (§3.39) | quoted there, exact |
| Not drawn: calendars | "Deleted calendar", "Delete “Team events”? Its events are deleted too. This can't be undone.", "No access to this calendar any more", "Open a shared calendar…" |
| Not drawn: drafts of events, the number of events (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | "1 draft of an event", "3 drafts of events"; "Its 214 events are deleted too.", "Its only event is deleted too.", "It has no events.", "Its events are deleted too, at least 214 of them." |
| Not drawn, approved by the owner (2026-12-23): moving an event to another calendar (§3.29), what is added when a calendar is deleted and which can't be (§3.27) | quoted there, exact |
| Not drawn: adding an account (§3.32–3.34) | "example.org is a Microsoft address. Its sign-in opens in your browser.", "This network asks for a sign-in of its own first. Open a web page, then try again.", "mail.example.org lets you read but not send: smtp.example.org didn't accept the password." (Change the outgoing password), "GMX doesn't allow mail apps yet, or the password is wrong." (Show me how, Try again), "Fastmail's Basic plan doesn't allow mail apps.", "Too many tries. example.net asks to wait; my-mail tries again at 10:15.", "The server's certificate changed. my-mail stopped before sending your password." (Details, Try again) |
| Not drawn: labels (§3.35, §3.36; "Find a label", "Show all", "Hide all" and "Hidden in the folder list" approved by the owner, 2026-12-25) | "New label", "Inside", "Find a label", "Show all", "Hide all", "Labelled Travel/Norway, out of Spam", "The label is in another account.", "Delete the label Receipts? Its 48 messages stay in All Mail.", "Hidden in the folder list", palette: "Labels…", "Account settings…" |
| Not drawn: contacts (§3.37, §3.38) | "Sort by first name", "Sort by last name", "Find duplicates…", "No duplicates found", "Deleted the group Board" (Undo), "Added 3 people to Platform team" (Undo), "No contact matches “lenna”", "Searching Example Ltd…", "Nobody at Example Ltd matches", "Couldn't add Mateo Ortiz: Work allows no more contacts.", "Copied to Personal · Contacts" (Undo), "Give the contact a name or an address.", "Changes discarded" (Undo), "3 contacts have no name; they show their address", "Outlook's contact lists can't be read by other apps." |
| Not drawn: one's own Google client later (§3.35), approved by the owner, 2026-12-25 | "Your other calendars leave my-mail", "Set it up anyway…", "Not just yet" (whole sentences in §3.35) |
| Not drawn: encryption (§3.39–3.41) | "Making your key…", "Unlocking…", "That isn't the passphrase of this key.", "Opened with an older key", "Signed at 09:41, when the certificate was still valid", "The certificate was withdrawn by Example Ltd on 2 December.", "Nobody known vouches for this certificate.", "Couldn't check whether the certificate was withdrawn: offline.", "Found a key for Paul Novak at example.com" (Use it), "No key found. Ask Paul for it.", "This file has no key in it.", "The backup couldn't be saved: the disk is full.", "Check your mail: keys.openpgp.org asks you to confirm alex@example.net.", "The message is damaged and can't be opened.", and the mail that asks for a key (§3.40) |
| Not drawn, approved by the owner, 2026-12-24: encryption, what was still missing (2026-12-24; §3.39–3.41 have the whole sentences) | "Signed, key not known", "Signature can't be checked", "Signed with a key that had ended", "Signed with a withdrawn key", "Signed, without the pictures", "Treat it like a message without a signature.", "Unlock your keyring to read this", "This message can't be opened now", "This message can't be opened", "Your key can't be unlocked", "Open it", "Encrypt with it anyway", "Remove a file", "Is this from Mateo?", "Leave out the quote", "Keep it", "Unlock your system's keyring to send this", "Encryption doesn't work on this computer", "Trust your company's certificate…", "Don't trust it", "Trust it", "Trusted by you on 24 December" |
| Board Small2 (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small2; whole sentences in §3.1, §3.8, §3.33, §3.35) | "Are your calendar and contacts here?", "Don't use it", "Enter another server", "dav.example.net wants its own password", "Connect", "Change the server", "Your calendar and contacts", "Contacts are on the same server", "The server names another one", "Enter a server…", "Look at it…", "Look at them…", "Google didn't allow your mail", "The sign-in was declined", "That file is a service account's key", "The mail server sent only part of this message.", "This draft is no longer on the server", "Send anyway", "Open as a draft", "Paul didn't get it", "Send to Paul again", "Couldn't send it again", "Remove the address" |
| Board Small3 (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small3; whole sentences in §3.1 and §3.29) | "Update my calendar", "Your calendar is up to date", "Show in calendar", "Show the other one", "Add to calendar", "Add to the guest list", "On your guest list", "Lena is on your guest list as accepted", "Send again", "3 invitations came in this mail. They are below, as files." |
| Automatic replies and rules at every provider (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24; §3.22, §3.42) | "Every app that uses this account shows the same.", "Each person gets it once, and again if they still write after four days.", "Only people in this account's contacts", "Google is slow to answer", "Google didn't answer as expected", "Open Gmail on the web", "At Google it is set that only your contacts get this.", "Rules that are off are only on this computer. Switched on, they are made at Google again.", "· on this computer", "Runs on this computer, while my-mail is running.", "Remove this line" |
| Board Small4 (drawn 2026-12-24, approved by the owner, 2026-12-24, board Small4; whole sentences in §3.43) | "Choose a folder…", "Save…", "Compare the numbers with your old program.", "Close Outlook first", "This takes about 100 days", "Choose fewer folders", "old-mail.pst has a password", "This file is packed. Unpack it, then choose the folder.", "Allow…", "Enter password…", "Look through it again", "New folder for the rest", "Comes after old-mail.pst", "Not missing, only noticed", "Remove them…", "Remove what came in?", "Keep them" |
| Old mail to Microsoft (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24; whole sentences in §3.43) | "Outlook.com has to allow this first", "Open Outlook.com's page “Forwarding and IMAP”", "Nothing has been brought in yet.", "Outlook.com still doesn't let my-mail in", "Your organisation doesn't allow bringing in old mail", "Send this to your IT team:", "Copy message", "Try again", "Choose another account", "Show me how" |
| Bringing in: too slow, not certain (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24; whole sentences in §3.43) | "The connection was too slow for it.", "my-mail isn't sure whether 5 messages arrived.", "Keep your file until you have looked.", "5 messages stay, as my-mail isn't sure that they came from this file." |
| What is missing after an import (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | the tables of §3.43, exact |
| Not drawn: rules, import and export (§3.42, §3.43) | "Rule saved", "This rule never fits: the sender is both wanted and excluded.", "Another rule, Build reports, already takes this mail.", "The folder Travel is new and is made when you save.", "Run now on the Inbox…", "Paused", "Waiting for a connection", "Stopped. 18,204 messages are in; they stay." (Remove them), "old-mail.pst was moved or deleted. Choose it again to go on.", "old-mail.pst is open in another program.", "Rules are off for Club until you sign in again." |
| Bringing in, the last words (2026-12-25; not drawn, approved by the owner, 2026-12-25; whole sentences in §3.43) | "Microsoft isn't taking the messages just now", "old-mail.pst can't be read right now. Is the drive it is on still connected?", "Starting…", "Stopping · 18,320 of 48,210 messages", "None of your accounts can take this.", "Work has no place for events. They stay in your file.", "Bringing in events · 38%" |
| Not drawn: a signed `.eml` with hidden recipients (§3.2) | "It is signed, so they can't be taken out without breaking the signature.", "Leave them in", "Remove the file", "Send as it is" |

---

**Text that is too long** (approved without a drawing, 2026-12-24), in a quote, the copy of a draft, automatic replies, signatures and
what is pasted: "This text is too long to show in full here, so a part of it is missing."

## 7. Decisions

On 2026-12-15, with design D approved by the owner the same day; the last rows, from "The list's states"
on, on 2026-12-22 and 2026-12-23. The decisions about the whole product have a table of their own at the end.

| Decision | Why |
| --- | --- |
| Design D (three panes, header search, sidebar with Favourites, accounts and next meeting, status bar) is the look | Approved by the owner. It is the layout Outlook users already know. |
| Neutral palette = my-kde 2.9's neutral greys, restated here (2026-12-23, before that its graphite) | The owner's visual language; no code is shared. What is read stands on the calmest tone, what surrounds it recedes, as in every my-kde view. |
| macOS's eight accents in place of Ubuntu's ten (2026-12-23); one that is gone becomes the nearest without a question | They are my-kde's since 2.9. A question about a colour isn't worth an interruption, and the setting is one click away. |
| Accent derivation = my-kde 2.9's rule plus a guard (≥ 4.5:1 on raised, avatar and hover) | One rule for eight accents and the system colour, and AA holds in every state. |
| `accentFill` beside `accent`: words on a fill are white and stand on the darkened one (2026-12-23) | One colour can't be both light enough to be read on dark grey and dark enough for white words. White on macOS's own blue is 3.2:1. |
| The chosen row of a list of content is `accentFill`, everything else that is chosen stays the quiet `selection` | my-kde's and macOS's way. The eye finds the open message at once, and folders and chips don't compete with it. |
| Everything on a chosen row is white, the flag included | In light the flag is 1.4:1 on the fill. Its shape says what it is. |
| Dark `muted` `#b4b4b4` instead of my-kde's `#a6a6a6` | A key in a menu under the pointer was 4.0:1. |
| `faint` `#8a8a8a` in both themes instead of my-kde's `#656565` and `#afafaf` | A disabled button would be 1.6:1 in dark. It is exempt, but one should still be able to read what is off. |
| Thirteen dark category colours went lighter, the light ones stayed | On the new greys they were down to 2.4:1, and a dot needs 3:1. |
| Text colours are shown in readable shades while writing, and sent as they are | Red was 2.2:1 on the dark grey. The colour belongs to the message, how it is shown here to us. |
| On `selection`, `muted` → `textSoft` and `accent` → `text` | Both fail 4.5:1 there. |
| Selected chips/segments get a 1 px accent outline (drawn and approved 2026-12-15); selected rows/folders have their fill alone (the owner, 2026-12-26) | The quiet fill alone is 1.1–1.8:1, which fails WCAG 1.4.11 for states. Rows had a 3 px accent strip for it; the owner took it away for a plainer look. The title beside them and the reading pane say what is chosen. |
| `faint` is only for disabled things and decorative marks; `warning` was icons-only until the light value changed | `faint` doesn't reach 4.5:1 as text. |
| Solid 2 px accent focus ring, keyboard-only | ≥ 3:1 on every surface, including the quiet selection (white on the strong one), and no rings on mouse clicks. |
| ~~No shadows at all~~ superseded: only floating layers cast a shadow (`shadowPopup` for menus, popups, tooltips, toasts and the palette; `shadowDialog` for dialogs), the window and its surfaces none, and floating layers keep their `borderStrong` outline | As drawn and approved on 2026-12-15. A shadow there says "on top, temporary", which is information. Light alphas are derived from my-kde's shadow ratio because only dark was drawn. |
| Hover = text colour at 7 % (dark) / 6 % (light), press 11 % / 10 % | As drawn, and the same rule as my-kde's states. |
| Ubuntu Sans and Ubuntu Sans Mono bundled, pixel sizes with fixed line heights | Identical measurement on every desktop. |
| Type scale 11/12/13/14/15/18/20/22/26 | Exactly the sizes the drawings use, plus 18 for dialogs and empty states. |
| Spacing tokens named by pixel size | No lookup table, and the drawings' values map one to one. |
| Radii 4/6/8/10/12, pill, and 14 for the app mark | As drawn. my-kde's control, card and popup radii; the window keeps its 8. |
| Control heights 20/26/30/32/36/44, Send normalised from 34 to 36 | One scale. 34 was the only odd one out. |
| Pane widths 240/384 with minimums 200/320/420, and the folder pane hiding when narrow | As drawn, and the reading pane never gets unreadably narrow. |
| Comfortable 78 px rows (as drawn), compact 50 px with two lines and no avatar | Outlook's two densities, and compact still shows sender and subject. |
| Motion 100/150/200 ms, OutCubic in / InCubic out, nothing loops, reduced motion honoured | Short and calm, and the portal preference is respected. |
| On Linux client-side decorations by default on Wayland and X11, plus an optional "Use the desktop's title bar" where the desktop can draw one | The same product everywhere, while desktop purists can opt out (Chrome, VS Code and Firefox do the same). |
| Round window buttons on Linux, 24 px, 3 apart, pressed over the whole height of the header (2026-12-23) | my-kde's. A circle of 24 looks light, and the area round it is as easy to hit as before; the corner closes, as people throw the pointer there. |
| The window buttons stand 10 px from the top and 10 from the right | my-kde has 5 and 5 in a lower title bar; equal distances are what makes the corner look right. |
| The reading pane can be hidden with a button, and a message then opens in the list's place | A long list is easier to go through at full width. The way back is that of the narrow window, so there is one to learn. |
| With the pane hidden the arrows only choose | Opening at each step would hide the list and mark mail as read that nobody read. |
| The search field stays a field; the magnifier only below 240 px | One press less, and it says that people are found too. |
| One main menu for what belongs to the whole program; the gear and the hint about the keys went | Everything in it had no place one would look for, or two. GNOME, KDE and browsers have the three lines there. |
| `Ctrl+Shift+B` for the reading pane, `F10` for the menu | Beside `Ctrl+B`; `Alt` with an F key belongs to the desktops. `F10` is the menu's key everywhere. |
| "Check for a new version…" opens the page and asks nobody | §3.47: GitHub is asked only when its button is pressed. |
| No red close button on Linux (red on Windows, 2026-12-23), window corners 8 px floating and square when maximised | Calm, and the usual CSD behaviour. |
| The resize band is 6 px inside the frame (16 px corners), with no transparent margin outside it | Qt can't declare the xdg window geometry, so an outside margin would break snapping and tiling (M0 review). |
| X11 without a compositor: an opaque window with square corners, following a compositing flag from Rust | Transparent corners render black there. |
| Disabled controls are drawn with tokens: `faint` text, the accent dropped (`selectionInactive` fill on primary buttons and selected chips), outlines kept, no fill on fields, no opacity fade | A fade depends on the ground and can't be tested against tokens. The token look still reads as "not available" and stays legible. WCAG exempts disabled controls. |
| Every size, timing and layout constant is a named `Theme` token with one exact value | A test can compare `Theme` and this file 1:1. |
| Contrast values measured by the `theme_contrast` test replace the hand-computed ones | The test is the source of truth for numbers. |
| Filter chips are single-choice | Matches Outlook's filter, and combinations belong to search (M6). |
| Snoozed, Focused/Other, density, palette and undo send placed as described (drawn and approved 2026-12-22) | Owner-approved features, placed where Outlook users look for them. |
| `Backspace` = Archive, `Delete` = Deleted Items, `Shift+Delete` = permanent with confirmation | Outlook's keys. It asks, because it cannot be undone. |
| `Ctrl+Q` = Mark as read (Outlook), with no Quit shortcut | A misfire is harmless one way and disruptive the other. |
| `Ctrl+K` = palette in the main window, `Ctrl+K` = link in the writing window, `Ctrl+Shift+P` = palette everywhere | Keeps the approved palette key and the editor key every writer knows. |
| `Ctrl+B` folder list, `Ctrl+H` snooze, `Ctrl+Tab` Focused/Other, `Ctrl+,` Settings, `F9` sync | Outlook has no key, or its key clashes with the Linux desktop. Each choice is the nearest common convention. |
| No single-letter shortcuts except `?`; typing starts an event in the calendar's grid and goes to a name in contacts (2026-12-23) | Typing can never trigger an action by accident. A new event is thrown away with `Esc`, and going to a name changes nothing. |
| Undo instead of confirmation (the few exceptions: §3.12), with a 20-step `Ctrl+Z` history beyond the toast | Fewest steps and nothing lost. Undo also works after the toast has gone (WCAG timing). |
| Undo send 10 s by default (setting: off/5/10/20/30), quitting sends pending mail | Owner-approved, and the user's intent to send is kept. |
| Invitation answers also wait 10 s in the outbox | The same certain Undo as sending. |
| Two questions before sending, in a bar: a missing attachment the text mentions, and an empty subject (the owner, 2026-12-22) | They catch the common mistakes without a dialog; undo send covers the rest. |
| Replies open in the reading pane, new mail and forwards in their own window (the owner, 2026-12-22) | An answer is written beside what it answers; the same editor in both, and one press moves it to a window. |
| Closing the writing window keeps the draft without asking, and `Esc` never closes it | Nothing is lost, and no accidental closes. |
| Show the sender's address next to the name in the reading header (drawn and approved 2026-12-15) | Display names are trivially spoofed, and mail is untrusted. |
| HTML messages with their own colours are shown on paper of their own, darkened in the dark theme, with a button for the original colours; others take the theme | White sheets dazzle in a dark window (the owner, 2026-12-26). The engine's own darkening keeps hues and pictures; where it fails, the original is one press away. Before that they were white in both themes. |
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
| A primary button fills with `accentFillHover` under the pointer and `accentFillPress` while pressed; text buttons turn `accentHover` | The words stay white and read in every state (5.5 and 7.5 dark, 4.8 and 6.4 light). |
| Dark `negativeHover` `#ff9ea0` for destructive menu items under the pointer | `negative` is 3.7:1 on a hovered menu row. |
| `warning` may be text (the account warning line) | 5.7:1 or more on every ground, also under the pointer. |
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
| Settings lists only the sections the core offers | An unbuilt section would be an empty page; the twelve of §3.9 appear as they are built. |
| "Add an account" in Settings opens the card with the address, without the welcome (2026-12-23; before that it started Microsoft's sign-in at once) | With several kinds of account the address decides what comes next. The welcome and the privacy note are for the empty window. |
| `Delete` on an account row removes it (undoable), and the menu item shows the key | The key every mail and file app uses; the removal has Undo, so it does not ask. |
| An account without a display name is shown by its address alone | Line 1 would otherwise start with an empty name and a bracketed address. |
| A dialog closing gives the focus back to what had it, or to the window when that is no longer shown. When the button that opened it is gone, the focus stays in the dialog below, never behind it; a row whose button is only away while its server is asked gets it back with the button (2026-12-26) | Focus on an invisible item, or behind a dialog that is open, would swallow the keys (Esc, Tab) until the user clicked. |
| A list with rows always has a current row | After the last row is removed and brought back (Undo), the keys would otherwise act on nothing. |
| State 3's name and address wrap with the sentence and are never cut off | They are how the user checks the right account was added; a long address wraps inside itself. |
| The surfaces of menus, dialogs and toasts are drawn without the shadow effect, the shadow under them | With Qt's software renderer (no GPU) the surface still shows and only the shadow is missing. |
| The list's states, Focused and Other, compact density, conversations, the folder pane's account states, the six status bar states, and the reading pane's states are built as drawn | Approved by the owner on 2026-12-22. |
| What the toolbar cannot do yet is disabled, never hidden, and "More actions" while its menu is empty | The bar is the drawn one from the first day, and nothing pretends to work (§3.1). |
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
| On a chosen row the time, the preview and the marks are `accentOn` like the rest (2026-12-23, before that `textSoft`) | Every softer white falls towards 4.5:1 on the fill, and weight and size already say what comes first. |
| Controls of later milestones that the drawing places are shown disabled; menu entries, hover controls and dragging appear only when they work | The window looks as approved and never pretends. A disabled button says "not yet"; a dead menu entry only gets in the way. |
| No context menu on message rows before M4 | All its entries belong to later milestones. |
| Mail and Calendar have their icons, as in design D (replaced on 2026-12-23 by one word and two signs, §3.1) | The board repeats the pane at a smaller scale; the whole window is the drawing of that bar. |
| "On this computer" is `muted` and on the subject's line (approved without a drawing, 2026-12-23) | `faint` does not reach 4.5:1, and compact rows have no third line. |
| A click opens a draft that only this computer has in the writing window; the arrows pass over it and the reading pane stays empty (2026-12-23) | There is no message to read yet. Once it is saved it is a draft like the others. |
| Such drafts can only be opened and deleted; with other messages selected, the other actions leave them out, and one toast has the Undo for all that was deleted (2026-12-23) | The server has nothing to move or flag. A second toast would take the first one's Undo away. |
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
| Declined meetings are not in the agenda (2026-12-22); cancelled ones are, struck through, since 2026-12-23 (§3.27) | A declined meeting is not the user's. |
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
| A proposed time goes with Maybe unless Decline is chosen (2026-12-23) | Outlook asks the same: "Tentative and propose new time" or "Decline and propose new time". Microsoft takes a time with these two only: accepting would accept the old one. Maybe comes first, as in Outlook, because it keeps the meeting in the calendar until the organiser decides; declining takes it out. |
| "Propose a new time" is not there when the organiser does not allow it, for one's own meeting, for a series or a meeting of one, for whole days, once it is over, and with a personal account (2026-12-23) | Outlook has it neither for recurring meetings nor for Outlook.com accounts. Microsoft's interface has no way to say that a proposed time is whole days. A button that ends in a refusal would be worse than none. |
| A proposal changes when a meeting is, not how long (2026-12-23) | It is what one asks for nearly always, and one time to choose instead of two. The note can say the rest. Only a dragged edge says another length (2026-12-25): that is what the user did. |
| A proposal that cannot be sent as it is, is not sent as a plain Maybe (2026-12-23) | The organiser forbade it meanwhile, or the time went by offline: a Maybe alone would say something the user did not. The toast says why. |
| No sorting by size (2026-12-22) | Microsoft's interface has no size for a message; "Has files" finds the large ones. |
| The question before removing an account says what would be lost, names the address, and has Cancel focused (2026-12-22) | Numbers say whether it matters, two accounts can have one name, and `Enter` out of habit loses nothing. |
| A removal the user walked away from is withdrawn (2026-12-22) | A question that appears over something else is answered without being read. |

The whole product, on 2026-12-23, approved by the owner on the same day. Where a row names no source, the reason is ours. The pages were read on that day.

| Decision (2026-12-23) | Why |
| --- | --- |
| Mail, calendar and contacts share one window and its panes; the bottom switch shows the word of the place one is in and signs for the others | One program, one way to move about, as in Outlook. Three words don't fit into 240 px, and three signs without a word would not say where one is. |
| Work week is the first view, the agenda the fifth; no year and no tasks | Outlook's five. Five days fit 1280 px with readable titles. |
| An event has its calendar's colour; a category is a dot and a name | Two meanings on one colour can't be read. Outlook colours by category; the owner chose this. |
| Each calendar has a shape beside its colour, and how the time is meant is form, not colour | WCAG 1.4.1: nothing by colour alone. |
| Everything that tells people waits for the Undo send time, in place of questions | One rule for mail and calendar. Only these ask: cancelling a meeting, because of the message; cutting a series, because of what is lost; moving a meeting that is made anew in another calendar, because guests get two mails and answer again; and a calendar server that doesn't say who invites. |
| An event with people is kept on this computer until it is sent | Microsoft sends the invitations the moment such a meeting is saved there. |
| Free times: my-mail works its suggestions out of `getSchedule` itself | Microsoft's own suggestions need a further permission ([findMeetingTimes](https://learn.microsoft.com/graph/api/user-findmeetingtimes)), `getSchedule` doesn't ([getSchedule](https://learn.microsoft.com/graph/api/calendar-getschedule)), and it is the same for every provider. Neither exists for personal accounts. |
| Colleagues' calendars are in the first release, and the permission is asked for only when "Open a shared calendar…" is used | No one signs in again for what they don't use. No administrator is needed by the reference ([permissions](https://learn.microsoft.com/graph/permissions-reference#calendarsreadwriteshared)), but an organisation's own setting can still ask for one ([consent policies](https://learn.microsoft.com/entra/identity/enterprise-apps/manage-app-consent-policies)). |
| No list of the company's rooms; rooms used before are suggested | `Place.Read.All` needs an administrator ([permissions](https://learn.microsoft.com/graph/permissions-reference#placereadall)). |
| Whether a meeting can be online is asked of each calendar, and the meeting's own part of the text is kept | `allowedOnlineMeetingProviders` ([calendar](https://learn.microsoft.com/graph/api/resources/calendar)); without that part it is no online meeting any more ([event-update](https://learn.microsoft.com/graph/api/event-update)). |
| Files are attached to an event before anybody is invited | The invited get later ones only with an update ([attachments](https://learn.microsoft.com/graph/api/event-post-attachments)). |
| Snoozing and dismissing a reminder go to Microsoft | They then hold on every device ([snooze](https://learn.microsoft.com/graph/api/event-snoozereminder), [dismiss](https://learn.microsoft.com/graph/api/event-dismissreminder)). |
| "This and all later ones" ends the series and starts another | The same way at every provider; at Google and on CalDAV servers it is to be tried before it is built. What is lost by it, at Microsoft, Google or a CalDAV server, is asked about first; with nothing lost nothing is asked (§3.29). |
| Cancelled meetings stay in the calendar, struck through, until they are removed; declined ones are not shown | In a week one looks for what was there; an event that vanishes looks like a fault. It replaces the agenda's rule of 2026-12-22. |
| The address comes first when an account is added; the kinds stand below it, in words | People know their address and rarely the kind of their account. Other companies' logos have rules of their own. |
| Gmail offers the app password first and one's own Google client second, both in the first release | One page and one paste for mail. Google's calendar and contacts take only the browser's sign-in, so they need the client. The card says so before anything is done. |
| What a domain says about its servers is confirmed by the user; what my-mail knows is not | A forged answer could name a stranger's server. |
| Asking Thunderbird's list is a button that says what its server learns | Nothing goes to a third party unasked. |
| No connection without encryption and no "continue anyway"; one exception, a mail program on this computer | A password never travels in the open. Such a program makes its own certificate, and it is compared by hand. |
| Gmail's folders are named as the server gives them, "Bin" or "Trash" | They are the user's data (§6). |
| "We don't know if this was sent" is the title for every provider; no button is primary where looking proves nothing | One wording for one thing. my-mail never sends twice by itself. |
| One person in two accounts is one row, joined on screen only; duplicates in one account are only offered | Nothing is written without being asked. |
| A click on a sender's name opens the small card; the address details move to the arrow of the row | The card is what one wants more often, and the details stay one press away. It changes the header of 2026-12-22. |
| The company's directory is in the first release, asked for by its own line or row only | The owner's choice. Typing must not send names anywhere. It gives names and addresses; the rest would need an administrator. |
| Email addresses have no kind at Microsoft, and three are the limit | Microsoft keeps neither more nor kinds. |
| Groups are categories on contacts at Microsoft and contact groups at Google; stars that an account can't keep stay on this computer, and it is said | Microsoft's interface has no contact lists and no stars. |
| What is in order has no colour in protected mail; red is only for a signature that belongs to somebody else | Green padlocks teach people to trust a colour. A signature proves an address, not honesty. |
| Nothing from the internet in encrypted mail, without a button for it | A manipulated message could send its own text away that way. |
| One switch encrypts and signs; it is offered, never switched on by itself, but for answers and people marked for it | An encrypted message without a signature can come from anybody. The quote of an answer holds the secret text. |
| With a missing key Send sends nothing and goes to the bar | Nothing goes out readable by accident. |
| The backup comes right after making a key; removing a key asks, with the safe answer as the main button | There is no Undo for lost mail. |
| Keys are looked for only on a press, at the other side's server and keys.openpgp.org | Looking tells a server whom one writes to. |
| No smart cards or security keys in the first release | They can't be tested without the hardware. |
| Rules run on the server where they can, and the editor always says where | They work with the computer off, and for the phone. |
| No forwarding rules are made in my-mail; those made elsewhere are shown | A hidden forward is how stolen mailboxes are drained. |
| A warning before the first change to rules at Microsoft, once for each account | Microsoft warns of it for its own tools ([New-InboxRule](https://learn.microsoft.com/en-us/powershell/module/exchangepowershell/new-inboxrule)); Undo could not bring the rules back. Only classic Outlook can export rules ([classic](https://support.microsoft.com/en-us/outlook/mail/import-or-export-a-set-of-rules-in-classic-outlook), [compared](https://support.microsoft.com/en-us/outlook/getstarted/feature-comparison-between-new-outlook-and-classic-outlook)). |
| Old mail comes into an account only, into a new folder, and every loss is named | A second place on this computer alone would be lost with the disk. |
| The smallest window is 500 wide, with one pane at a time below 740, on every system | Half of a 1920 screen at 150 % is 640 wide. Windows asks for at most 500 for its snap layouts ([snap layouts](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/ui/apply-snap-layout-menu)). |
| Close turns red on Windows only | People look for it there. Linux stays as approved on 2026-12-15. |
| The title area is 48 on Windows, 44 elsewhere | Microsoft's height for a title bar with a search field ([title bar](https://learn.microsoft.com/en-us/windows/apps/design/basics/titlebar-design)). |
| In a contrast theme only Windows' own colours, 2 px frames and no shadows | [Contrast themes](https://learn.microsoft.com/en-us/windows/apps/design/accessibility/high-contrast-themes). |
| The number of unread mail is on the Dock and taskbar icon at first, with a switch | It works also when notifications are refused. |
| The Mac has its own menu bar and capitals in it, dims instead of hiding, and has no app name in the title area | Apple's guidelines ([menu bar](https://developer.apple.com/design/human-interface-guidelines/the-menu-bar), [notifications](https://developer.apple.com/design/human-interface-guidelines/notifications), [Dock menus](https://developer.apple.com/design/human-interface-guidelines/dock-menus)). |
| On a Mac Apple's reserved keys first, then Outlook for Mac's, then ours | The people my-mail is for come from Outlook ([Apple](https://developer.apple.com/design/human-interface-guidelines/keyboards), [Outlook for Mac](https://support.microsoft.com/en-us/accessibility/outlook/mac/keyboard-shortcuts-in-outlook-for-mac), [Mail](https://support.apple.com/guide/mail/keyboard-shortcuts-mlhlb94f262b/mac), [Mail on iCloud.com](https://support.apple.com/guide/icloud/keyboard-shortcuts-mm281e20de/icloud), [the menu key](https://developer.apple.com/documentation/appkit/nsresponder/contextmenukeydown(_:))). |
| A new version is looked for only on a press, at GitHub's public list, and never installed by my-mail | Nothing phones home ([releases](https://docs.github.com/en/rest/releases/releases)). An updater of our own would need signing. |
| A version three months old says so, in About and once a month at the window's foot | The web engine inside ages, and old engines are how computers are attacked. It is counted here, without asking anybody. |
| "Nothing is tracked" names all whom my-mail talks to | It named only Microsoft and pictures, which is no longer the whole truth. |
| A saved message with hidden recipients is asked about when it is attached | Its Bcc would show the addresses to whoever gets it. Only the copy that is sent is changed. |
| The approval link stands in the message to the IT team, with everything the app asks for | Nobody has to be asked twice ([admin consent](https://learn.microsoft.com/en-us/entra/identity/enterprise-apps/grant-admin-consent)). |
| Before a series is cut, a question names what is lost, at every provider and only then; its main button has the focus | None of them does this inside one series, and each loses something else by it. Naming the loss is the point, and the Undo time still follows, so the main button is safe. |
| After the cut my-mail says what it can't prove, quietly, and puts nothing right by itself | Google has no condition for both series together, and people would be told of a repair. |
| A mail server at a private address is entered by the user, never accepted with a press | A company's server and a hostile name look alike from here. Whoever has the name from their company knows it. |
| Too many pictures: "Show them" where it helps, no button where nothing would | A button that does nothing is worse than none. "Show once" is about privacy, and this isn't. |
| A colleague's main calendar is opened by name; others come after they were accepted in Outlook | So Microsoft's interface has it ([shared calendars](https://learn.microsoft.com/en-us/graph/outlook-get-shared-events-calendars)). Busy times alone are the default inside a company ([sharing](https://learn.microsoft.com/en-us/graph/outlook-share-or-delegate-calendar)). To try: whether Graph then gives the calendar or an error; `getSchedule` has the blocks in any case. |
| On a Mac ⌘T is Today in the calendar and Mark as read in mail | The owner's choice. Both are Outlook for Mac's, and Apple Calendar has the first too ([Apple Calendar](https://support.apple.com/guide/calendar/keyboard-shortcuts-ical002/mac)). |
| On a Mac events are moved with ⌃⌥ and the arrows, earlier and later are ⌥⌘ with the arrows | Apple Calendar's and Outlook's. ⌃ with the arrows changes the desktop ([spaces](https://support.apple.com/guide/mac-help/work-in-multiple-spaces-mh14112/mac)); ⌃⌥ can be VoiceOver's ([modifier](https://support.apple.com/guide/voiceover/use-the-voiceover-modifier-vo2681/mac)), so the form is the other way. |
| In a narrow window the month has marks in place of titles | The owner's choice. A day is 71 px wide at 500: a title would be three letters. |
| Below 740 Settings shows its pages first, and `Esc` goes one step back | A navigation of a third of 476 px would leave no room for the rows. |
| A locked keyring at the start is said in a bar with "Unlock…", and asked for only on a press | The status bar's sentence alone was easy to miss, and a system window that comes again and again is a nuisance. |
| Labels of Google Takeout that my-mail isn't sure of are asked about before the import, with its guess filled in (accepted without a drawing) | Google doesn't document the words in each language. A wrong guess leaves out mail that is wanted, or brings back what was deleted, so those labels stand first. |
| A signature made for other readers gets a warning, not a check mark (accepted without a drawing) | The signature is genuine, the message was meant for somebody else. Whoever passes it on can make it look written to oneself. |
| When a message hides whom it is for, the user says which key to try, one at a time (accepted without a drawing) | Trying all would ask for one passphrase after another, for a message a stranger may have sent. |
| When a calendar server doesn't say who invites, the user chooses, and no choice is filled in (accepted without a drawing) | Guessing invites people twice or not at all, and neither can be taken back. Remembered for the account, because it is the same at every meeting there. |
| Not having looked up whether a certificate was withdrawn is said in the details only | It is so for nearly every message, because opening one asks nobody. A warning that is always there is read by nobody. |
| At Microsoft a series isn't cut when called-off meetings can't be kept called off | They would come back, and people would be invited to meetings that don't take place. The user can change only this one, or cut after the last called-off day. |
| A passphrase that repeats, runs on or is one's own address is refused, with what to do instead; there is no meter | The backup may lie anywhere, and these are tried first. A meter would promise what nobody can measure. |
| Of two copies of a key the later word counts: a renewal over an old end, a withdrawal over everything | The key's owner signed both. A place with an old copy must neither hide a renewed key nor bring back a withdrawn one. |
| Sixteen groups stand in four lines of four | One line is one breath on the telephone, and it fits the narrowest window. |
| Moving an event without guests and without losses asks nothing, and is only sent once Undo has gone | Undone before the start, nothing has happened. Moving it back would make it anew twice, with another chance to fail. |
| A move that stopped says so in a toast and a notice in the event, not in a dialog | It ends after the Undo time, perhaps hours later: a dialog would come in the middle of something else. |
| The main calendar's "Delete calendar…" is shown but off, with the reason | It is looked for there. Without the entry one would search on; the reason also says why hiding is the way. |
| A signature that can't be checked counts as none, and the details say so (2026-12-24) | Anybody can add one. A mark that only says "signed" would be taken for a good one. |
| A known withdrawn key has a notice, as a perhaps withdrawn one has (2026-12-24) | The certain case is the worse one and must not be said more quietly. |
| No "Open anyway" for a message that would not show changes (2026-12-24) | Such messages are used to get at the text of others, and the button would be pressed. |
| A draft that can't be encrypted isn't saved at all, and says so (2026-12-24) | Saving it readable would break what the switch promised. The words one could lose are named at once. |
| Trusting a company's certificate asks, with "Don't trust it" as the first choice (2026-12-24) | It vouches for everybody the company names, and somebody who sends a false one could sign as anyone. |
| A calendar server the domain names gets no password before a yes (2026-12-24) | The name could be forged, as for mail (§3.34). The mail is there already, so there is no hurry and no harm in "Don't use it". |
| Sending to those who didn't get it goes to them alone (2026-12-24) | Everybody else has the message. A second one would confuse them. |
| A waiting change is shown after a day even when all else is up to date (2026-12-24) | "Synced" alone would hide that something the user did isn't on the server. Earlier it would only disturb: most go by themselves. |
| A certificate is compared with sixteen groups (2026-12-24) | They are its SHA-256 fingerprint, which companies and other programs show too. |
| That a sender isn't certain is said quietly, and only what doesn't fit gets the `warning` sign (2026-12-24) | At most mail servers it is so for every invitation. A warning on each would soon be read by nobody, the real one included. |
| A change without a new time has "Update my calendar" (2026-12-24) | Otherwise one would answer again to get the new room, and the organiser would get a mail that says nothing new. |
| A guest's uncertain answer is added with one click, never by itself (2026-12-24) | Anybody can write in a guest's name. The one who knows whether Lena said yes is the organiser. |
| Somebody uninvited is told so, not that the meeting was cancelled (2026-12-24) | It takes place. The subject would be wrong, though the calendar's own word for both is the same. |
| The mails don't name my-mail (2026-12-24) | They are the user's. No advertising is a rule of the project. |
| At Gmail the foot says that somebody can get the automatic reply again (2026-12-24) | Google sends it again after four days ([Gmail Help](https://support.google.com/mail/answer/25922), read on that day). "Once, however often they write" would be wrong there. |
| A rule that is switched off at Google is deleted there and kept here, and the page says so (2026-12-24) | A filter has no switch. Without the line one would look for the rule on another computer in vain. |
| A rule that runs on this computer is marked in the list, not only in the editor (2026-12-24) | At Google both kinds stand in one list, and only one of them works while the computer is off. |
| The number of days stands before the start, in 600 (2026-12-24) | Somebody who learns of a hundred days on the third day feels deceived. Before the start, choosing fewer folders costs nothing. |
| Removing what came in asks, with "Keep them" focused (2026-12-24) | It deletes thousands of messages at the server at once, and no Undo reaches that far. |
| A target folder that disappeared is not made again unasked (2026-12-24) | Somebody deleted or renamed it. To make it again would undo what they wanted. |
| Whether Microsoft takes old mail is tried before the first message, and the way to switch it on is shown step by step (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | At Outlook.com IMAP is off until the user switches it on, and at a company only an administrator can. Found out halfway, it would leave half an import and no reason. |
| The question before a calendar is deleted names the number of events, and "at least" where my-mail has only a part (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | A number shows what is at stake better than "its events". A number that is too small, or "no events" where there are some, would make deleting look safer than it is. |
| A message that may have arrived is named, neither sent again nor removed (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | Only the same bytes prove that it is ours. Sent again it could be in twice; removed, it could be somebody else's message that is lost. |
| The line under the search results names the accounts, with one sentence for each thing that is so (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | With several accounts "the server" doesn't say whose mail is missing. One sentence for all would hide that Work was cut short while Personal couldn't be reached. |
| Every day has 24 hours in the grid, also when the clocks change (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | With 23 or 25 the hours of a week would no longer stand on one line. The day itself says what is different. |
| The agenda shows eight days and moves by seven (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | One day is seen twice, so one keeps one's place and no day is missed. |
| A hidden calendar of one's own reminds, a colleague's or a subscribed one never (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | One hides a calendar to see less, not to miss a meeting. Other people's meetings are not one's own to be reminded of. |
| Changing the whole series at Microsoft asks when meetings differ (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | Microsoft puts them back without a word, and Undo ends after some seconds. |
| Each loss has its own words, with the number inside the sentence, and none explains how a file is built (2026-12-24; not drawn, written by the same rules, approved by the owner, 2026-12-24) | One wants to know which message to look for, not what is wrong with a header. Five signs about the end of a file say the same to the user, so they share a sentence. |
