# Contacts design

Contacts (`cosmic-ext-contacts`) is a contacts app for the COSMIC™ desktop, with the
scope of macOS Contacts. A small panel applet for quick lookup comes with it.

Status: design written 2026-12-18. The viewer, editing and vCard import and export are built. This document describes the
whole plan, including the applet, which comes later.
Risks 1, 3 and 4 were tested before the build; the results are folded in below.

## Intent

COSMIC has no contacts app. Contacts reach the machine through online accounts and Evolution Data Server
(EDS), but nothing in COSMIC shows or edits them. Sextant can find a person and start an email, and
stops there.

It is for people who keep contacts in Google, Nextcloud, another CardDAV service or only on this computer,
and want to look up, fix and tidy them without a browser or GNOME's apps.

**The app comes first, then the applet.** The applet needs the same reading code, and its "Open card" needs
an app to open. Editing is the part that can lose data, so it is proven first.

## Goals

1. **Never lose an edit.** A save that fails, conflicts or waits offline is always visible and recoverable.
2. **Never damage a card.** Fields the app does not understand survive every save.
3. **Daily parity with macOS Contacts** over two releases (table below).
4. **Looks like COSMIC**: libcosmic widgets, the user's theme, font and density.
5. **Fast with 5,000 contacts**, with the numbers under Performance goals.

## Non-goals

- Syncing. EDS does that.
- Mail, chat or calls: actions open the app the user already has.
- Customer tracking, or looking people up on the web.
- A calendar. That is a later project (see Code shared with Sextant).

## Name

**Contacts**, package `cosmic-ext-contacts`. COSMIC has no contacts app, so the plain name is free
there, and it says what the app does. Two things to know:

- GNOME Contacts also shows as "Contacts". Someone with both installed sees two entries, told apart
  by icon.
- If System76 ships its own contacts app, this one may need a new name. The package name and app ID
  don't clash with theirs.

## Features compared with macOS Contacts

macOS column: Contacts User Guide for macOS 27. R1 is the first release, R2 the second.

| macOS Contacts | Here | When |
|---|---|---|
| All contacts, search, card view | Same | R1 |
| Several accounts, default account for new cards | Same; accounts are added in Online Accounts | R1 |
| Add, edit, delete; custom labels; person or company | Same | R1 |
| Field actions: mail, call, message, map | Mail, web, map, copy. Call and message only when an installed app handles `tel:` or `sms:` | R1 |
| Pictures | Show, replace, remove, crop to a square | R1 |
| Lists | Groups, stored as vCard categories | R1 |
| vCard import and export | Same, with a preview before import | R1 |
| My Card | Pick a card, pinned at the top | R1 |
| Birthdays, dates, related people | Shown and edited. A related name opens its card if there is one match | R1 |
| Open a card in its own window | Same | R2 |
| Look for duplicates, merge cards | Same, with a side-by-side review | R2 |
| Link cards from different accounts | Same; links are kept on this computer | R2 |
| Smart lists | Smart groups, kept on this computer | R2 |
| Share a contact, leave out private fields | Save or mail a .vcf, or show a QR code | R2 |
| New-card template, name order, sorting | Sorting and name order in R1, template in R2 | R1, R2 |
| Upcoming birthdays in Calendar | A birthdays list in the applet; the calendar project takes over | R2 |
| Print labels, envelopes, lists | A plain list first; labels if asked for | Later |
| Network directories, lists inside lists | If asked for | Later |
| Ringtones, Memoji, shared posters, Siri | None | Not doing |

## Window layout

Default size 1080 × 720, minimum 360 × 480.

```
┌ Header: [≡] File Edit View          [🔍 Search]        [+ New]  ─ □ ✕ ┐
├───────────────┬──────────────────────┬────────────────────────────────┤
│ All contacts  │ ★ Alex Example (Me)  │   (photo)  Jamie Sample        │
│               │ A                    │   Example Co · Engineer        │
│ ACCOUNTS      │ ◯ Ann Placeholder    │   [Mail] [Call] [Map]   [Edit] │
│ Personal      │   Example Co         │                                │
│ Work  🔒      │ J                    │   mobile   555 0100      ⧉     │
│ This computer │ ● Jamie Sample       │   work     jamie@x.example  ✉  │
│               │   Example Co         │   home     1 Main St       ⌖   │
│ GROUPS        │                      │   birthday April 2             │
│ Book club  12 │                      │   Groups   Book club           │
│               │                      │   Saved in Personal            │
└───────────────┴──────────────────────┴────────────────────────────────┘
```

- **Sidebar, 240 px** (`nav_bar`): All contacts, each address book, then groups with counts. A lock marks a
  read-only book, a warning icon one that cannot sync. Dropping contacts on a group adds them to it.
- **List, 300 px**: one row per card with photo or initials, name, and company. Letter headings,
  type-to-jump, multiple selection. Search covers the selected sidebar item and matches name, nickname,
  company, address, phone digits and notes.
- **Card, the rest**: empty fields are hidden. Clicking a value runs its action; a copy button appears on
  hover and on keyboard focus. "Saved in" names the account.
- **With several cards selected**: the card pane shows the count, with Export, Add to group and Delete.

| Width | Layout |
|---|---|
| 960 px and up | Three panes |
| 648–959 px | List and card. The sidebar opens over the list from [≡] |
| Below 648 px | One pane at a time: list, then card with a Back button. The sidebar is an overlay |

libcosmic's own condensed mode starts below 648 px (nav bar 280 + 8 + content 360, in `core.rs`). The 960 px
step is the app's.

| State | What the user sees |
|---|---|
| Loading | The window at once, with the list filling as batches arrive. "Loading contacts…" only after 300 ms |
| No contacts | "No contacts yet", with New contact, Import and Add an online account |
| No account | Not an error. The built-in book is called "This computer" and works at once |
| No search results | "No matches in Book club", with a button to search all contacts |
| Read-only book | Lock in the sidebar. The card has no Edit, and offers "Copy to another account" |
| Account needs sign-in | See below |
| EDS missing or not answering | "Contacts service isn't available", what to install, and Try again |

**Accounts that need a sign-in.** `eds_calendar::health` (vendored, shared with other apps) reports each online account
and `eds_calendar::sign_in` holds which bar shows and where "Sign in…" goes:

- A warning sign marks each address book of the account. Its cached cards still show.
- The bar is filled with the theme's warning color, and the sidebar mark has that color (the shared `account-bar`
  crate). Under the message it says what "Sign in…" opens, and for Google accounts that Google will name "GNOME".
  An account with a password of its own gets the bar without "Sign in…": it says to update the password where the
  account was added.
- A bar across the window names the account: its contacts show the last saved copy, or are missing. It has "Sign in…",
  which opens Online Accounts, and Close, which hides it until the account has worked again.
- After Close, "Sign in…" is under the account's first book in the sidebar. It is never there beside the bar.
- The edit form says that a change cannot reach the account. Saving is still allowed: a save that fails keeps the
  draft. With a refused CardDAV password a save or delete fails after one to two minutes.
- When an account works again the books are read again.

Widgets to use, all present in the libcosmic checkout Sextant builds against: `nav_bar`, `menu`,
`search_input`, `context_menu`, `context_drawer` (settings, import preview), `dialog`, `toaster` (a toast
can carry an action button), `warning`, `settings`, `dropdown`, `calendar`, `dnd_destination`. The contact
list is fixed-height rows built only for the visible range, as Sextant does. iced's `List` was tried and rejected: it has no
insert, so a search or a new contact makes it measure every row again.

The list needs its own letter strip or scrollbar, because with 5,000 rows the standard thumb is 2 px tall. When a contact is
added above the view, the scroll offset changes in the same update, so the list doesn't jump.

The letter strip runs the full height of the list's right edge with every letter A to Z and #, plus one entry for each
other alphabet in use. A letter with no contacts goes to the next section that exists, else the previous one. In a short
window the strip keeps A and # and spreads fewer letters with dots between. Rows show the family name in bold when the card has both a given and
a family name.

## Editing, undo and failed saves

**Editing.** Edit turns the card into a form in the same place. The card and the form share one grid
(`layout.rs`, `form_row.rs`): the Edit or Cancel and Done bar, then the picture with the name beside it, then
one row per field in a fixed order (nickname, company, job title, role, phones, emails, addresses, links, chat
accounts, birthday and dates, related names, groups, notes). A row is a label column, the value and a gutter
of two button cells, empty on the card but for the copy button. A field keeps its y position when Edit is
pressed; an input may not make its row taller than the card's row, so the card's row takes the form's height
(an address is five lines tall on the card too). A value that wraps on the card is the exception and moves the
rows below it. In the narrow layout the picture sits above the name inputs, so the header differs in height.
Filled-in fields come first, then "Add field". Each repeated field has a label menu with a Custom entry. Add or Save saves; Escape discards, with Undo
if something changed. New cards go to the default account, with a menu to change it.

**Draft first.** While a card is being edited, the draft is written to
`$XDG_STATE_HOME/cosmic-ext-contacts/drafts/` (mode 0600) within a second of each change. It holds the
original card and the edited one. It is deleted only when the save is confirmed, so it survives a crash, a
logout or a service restart.

**Saving.** The steps are the same for every book:

1. Read the card again. If it changed since editing began, go to the merge below. For a local book this is
   the only check, so a change in the instant before the save can still be overwritten. "Changed" compares the
   cards line by line, ignoring the order of lines and of parameters: the view and a direct read of the same
   card list `TEL` parameters in a different order.
2. Apply the edit to the full original vCard. Only changed lines differ in our document. EDS still reorders
   parameters and changes escaping on the way to the server.
3. Repair what EDS would damage: remove `X-EVOLUTION-E164` from every phone, write `https\:` links as
   `https:`, and write `data:` photos as `PHOTO;ENCODING=b;TYPE=…:`.
4. Call `ModifyContacts` with the *fail on conflict* flag. Never flag 0: that overwrites the server.
5. Read the card back and use the table below. The call's reply is not used: it can be an error when the
   server has the edit. Fields are compared by meaning, not text. Delete the draft only on "Saved", or for a
   local book once the edit is read back.

| Read back | Means |
|---|---|
| ETag differs from the card that was sent, edit is there | Saved |
| ETag is the same (new card: none), edit is there | Waiting to sync |
| The same, but a clean refresh has finished since the save | Refused by the server; EDS shows only its own copy |
| ETag differs, edit is not there | Replaced by a newer version |
| Card is missing | Deleted elsewhere, or never created |
| ETag is the same, edit is not there | Not saved |

`Refresh` returns when the sync is scheduled, not when it ends. The end is the empty `Progress`; the app waits
for it up to the write timeout while the book is online (1.5 s when it is offline), then 200 ms more for a late
`Error`, and only then reads the counters, `Online` and the source's status.

A **clean refresh** means all of these: `Refresh` returned, a view sent `Progress` with an empty message, the
book sent no `Error` signal, `Online` is true, and the source's `ConnectionStatus` is `connected`.

A server that refuses an upload makes EDS send an `Error` signal with the text "Failed to put data: HTTP error
code 400" on every refresh, so no refresh is ever clean while a refused card
waits. Run 2026-12-19: the book stayed online and `connected`, and the card stayed "Waiting to sync" forever. The
rule therefore also counts a refresh as settled when `Refresh` returned, `Progress` came with an empty message,
the book is online and `connected`, and every `Error` signal was an upload that got 400, 413, 415, 422 or 412. Only
the first four are refusals. 412 is also what a server says when it already has the card: it starts the same
ask-alone step but is never "refused", so the server's card comes in by the refresh after the create and the
matcher decides (Saved, or Replaced by newer with the draft kept). EDS sends no DELETE for the removed queued
copy. Other statuses (408, 429, 5xx) are temporary and leave the card waiting. The text is translated, so a refusal in another language is only never recognized,
and the card keeps waiting. A 401 or 403 is not one of these: EDS then sets the source to `awaiting-credentials` and the refresh takes about a minute.

In 75 cases, three runs each, this rule was wrong in one situation: a server that alters the card it receives
and still returns an ETag for it. The app then says "saved", and nothing in EDS shows otherwise. Each server
we claim to support is checked for this once.

Calls run off the UI thread with no short timeout. A save that got a 401 took 60 to 110 seconds to fail.

**What the user sees when a save does not go through:**

| Case | What happens |
|---|---|
| Both sides changed different fields | Merged, saved, and a toast says "Combined with a newer version" |
| Both changed the same field | The form stays open with a banner. Each clashing field shows Mine and Theirs, with theirs a click away. Save again writes against the newest version |
| Deleted elsewhere | "This contact was deleted in Personal." Save as new, or Discard |
| Server refused or unreachable | The form stays open with the reason and Try again. Closing it keeps the draft |
| Permission denied | The same, plus "Copy to another account" |
| Saved, not yet sent to the server | The card shows "Waiting to sync". The draft is kept until the server has it |
| The reply was lost | Read back first. Try again is offered only if the edit is not there |
| The server keeps refusing a new card | The draft is kept and EDS's copy is removed, because one refused card stops the whole book from syncing. The error signal never says which card: a queued card without an ETag is removed and created again while online, so the answer is its own. Only a 400, 413, 415 or 422 in that create's D-Bus error name means refused. If the create is answered with another status (503, say) and the card is still missing after a refresh, the outcome is "draft only": the card is in neither place and the draft is the only copy. If the create was cut off, or the card cannot be read, the outcome is "unknown": it may still arrive |
| A queued edit lost to a newer server version | A banner: "Your change to Jamie Sample was replaced." Review opens the Mine and Theirs form. This happens even when the other side changed a different field; the app then redoes the merge from the draft |

Cards with kept drafts carry a marker in the list, and the sidebar shows "Unsaved changes" while there are
any.

**Undo.** Text fields have their own undo while editing. After a save, a toast offers Undo, and Ctrl+Z
reverts the last saved action: edit, photo, group change, merge or import. Undo is a new save of the older
card through the same steps, so it cannot overwrite someone else's later change. The history lasts for the
session, 20 steps.

**Delete** hides the card at once and shows a 10-second toast with Undo. The real delete is sent when the
toast ends or the window closes. Recreating a deleted card could give it a new identity on the server, so
undo avoids it.

Deletes are never queued: EDS sends a queued delete with no version check, and it destroyed a newer card in
6 of 6 runs. When the toast ends, the app waits for a clean refresh, compares the ETag with the card the user
saw, and deletes with flag 1. Offline, the card comes back with "Can't delete while offline". A gap of
milliseconds between the check and the delete remains.

After a crash in that window the contact is still there. Deleting more than one card asks
first.

## Keyboard

Ctrl for everything in the app. Super belongs to COSMIC.

| Key | Does |
|---|---|
| Ctrl+N / Ctrl+Shift+N | New contact / new group |
| Ctrl+F, or typing in the list | Search / jump to a name |
| Up, Down, Home, End | Move in the list |
| Ctrl+E, or Enter on a card | Edit |
| Ctrl+S / Escape | Save the edit / close the top thing: menu, dialog, settings, then the edit; else clear the search or go back |
| Ctrl+Z / Ctrl+Shift+Z | Undo / redo |
| Delete | Delete, or remove from the group when a group is open |
| Ctrl+O / Ctrl+Shift+E | Import / export vCard |
| Ctrl+M / Ctrl+L | Go to My Card / merge or link the selected cards (R2) |
| F9 / F6 | Show the sidebar / move between panes |
| Ctrl+comma / Ctrl+W / Ctrl+Q | Settings / close the window / quit |

Every key is also in a menu.

## Data architecture

| | EDS | Own CardDAV client |
|---|---|---|
| Accounts and sign-in | Done, through GNOME Online Accounts | We would build it, and need our own verified Google client |
| Sync, cache, offline queue | Done | The largest part of the work |
| Shared with other apps | Evolution, GNOME apps and Sextant see the same data | A second copy that disagrees with theirs |
| Conflict handling | Detects conflicts, with gaps we must cover (below) | Full control |
| Dependency | A GNOME service and its D-Bus interface, which changes version | None |
| Local contacts | Built-in local book | We would invent a store |

**Recommendation: EDS is the only store.** The gaps are in reporting, and the app can cover them. The app
keeps only what EDS has no place for, in its own files: drafts, settings, My Card, smart groups and links
between cards.

- `contacts-core` has no UI and no D-Bus. It holds the vCard document, the contact model read from it,
  search, the three-way merge, duplicate matching and drafts.
- **The vCard document is lossless.** It keeps every line, group prefix and parameter in order, and an edit
  touches only its own lines. A parser that converts to a struct and back would drop what it doesn't know.
  Existing crates (`calcard`, Apache or MIT, active) can check our parser in tests.
- A contact is identified by **address book UID plus contact UID**. A contact UID alone can repeat across
  books.

## What EDS gives us

"Source" means read in the EDS 3.56.2 source or its D-Bus XML, the version the tests ran against. "Run" means also
seen on 2026-12-18 in a private EDS with a scratch home, made-up cards and a local test CardDAV server
(Radicale 3.9.3).

**Finding and opening books**
- Books are objects under `org.gnome.evolution.dataserver.Sources5`, found with the standard
  `GetManagedObjects`. `AddressBook10` opens one by UID. Both names carry a version number, so the app looks
  for the names that exist. (Source, run)
- `Writable` is a property of an open book. It came back false for a read-only CardDAV collection, and
  creating a card there returned permission denied. (Source, run)

**Reading and change notification**
- `GetView` takes a query and returns a view. After `Start` it sends `ObjectsAdded` in batches, then
  `Complete`, then added, modified and removed signals as things change. (Source, run)
- Later changes may be held for up to 2 seconds before they are sent. The app shows its own saves at once.
  (Source)
- 5,001 cards without photos: `GetContactList` took 18 ms, and a view completed in 19 ms. (Run, local book)

**Writing**
- `CreateContacts`, `ModifyContacts` and `RemoveContacts` each take a list and a flags number.
- A list is not all-or-nothing on CardDAV books. Creating stops at the first failure and returns no UIDs,
  though earlier cards exist. Imports therefore create one card at a time. (Source)
- Unknown properties, `item1.` group prefixes and Apple's custom labels survived a save on both kinds of
  book. EDS may reorder parameters. (Run)

**Conflicts**

| Situation | Result |
|---|---|
| CardDAV, flag 1 (fail), the server has a newer version | Refused with "out of sync"; server untouched. (Run) |
| CardDAV, flag 2 (use newer) or 8 (write a copy) | Also refused. These modes are not implemented there. (Source, run) |
| CardDAV, flag 4 (keep server) | **Reports success and drops the edit.** (Source, run) |
| CardDAV, **flag 0, the default** | **Overwrites the server's version.** (Source, run) |
| Local book, any flag | **No check; the last save wins** unless "revision guards" are on, and they are off by default. (Source, run) |

The CardDAV check uses the `X-EVOLUTION-WEBDAV-ETAG` line in the card we send, so the app must send it back
unchanged. With the line missing, the save is refused. (Source, run)

- `RemoveContacts` takes only a UID. If EDS pulls a newer version between our read and the remove, that version is
  deleted. The window is milliseconds and D-Bus has no way to close it.

**Offline**
- When EDS treats a book as disconnected, saves succeed and wait in its cache. When it thinks it is
  connected and the server fails, the save returns an error and nothing is stored. (Source, run)
- Queued changes are sent later in *keep server* mode. If the server's card also changed, **the user's edit
  disappears with no message**. Queued edits without a conflict arrived. (Source, run)
- No single signal shows whether an edit was sent: not `Online`, `ConnectionStatus`, `Revision` or the
  call's reply. The table under Saving does. (Run)
- The queue survives a restart of EDS. It was not sent within 20 seconds of the network returning, so the app
  calls `Refresh` itself then and after a queued save. (Run)

This is why drafts are kept until the server has the change.

**Photos**
- The card holds image data or a link. The local book moves image data into a file and returns a `file://`
  link. (Source, run) CardDAV books do the same in their cache. (Source)
- The app writes image data, scaled to at most 720 px, and never fetches a web link itself.

**Groups**: three things look like groups.

| Kind | Where it lives | Plan |
|---|---|---|
| Categories | A `CATEGORIES` line in each card | These are our groups |
| EDS contact lists | A card marked `X-EVOLUTION-LIST` that holds addresses | Show as a mailing list, don't edit |
| Apple-style groups | A card with `X-ADDRESSBOOKSERVER-KIND:group` | EDS returns it as an ordinary contact (run). Recognize it and show it as a read-only group |

Unlike macOS lists, a category can span accounts. Creating a group with no members is kept in the app's
settings until a card joins it.

**My Card**: EDS has a setting for it, `self-contact-uid`, holding a contact UID alone. The app reads it as
a first guess and stores its own choice with the book UID.

## Code shared with Sextant

Sextant's `src/accounts` is read-only and refreshes by rereading everything every 10 minutes.

| In Sextant | Verdict |
|---|---|
| `kit/eds.rs`: service names, listing sources, `classify_source`, `stuck_accounts`, opening a book | Share. Needs the book's UID, name and parent kept, and the `crate::ipc::log` call replaced by one the caller supplies |
| `kit/eds.rs`: refresh thread, `Shared` | Don't share. The app uses views and needs writes |
| `kit/vcard.rs`: `unfold`, `split_line`, `unescape` and their tests | Share as the start of the lossless document. `split_line` drops the group prefix today, which editing needs |
| `kit/vcard.rs`: `Contact`, `parse` | Replace with the fuller model. It drops addresses, dates, notes, labels and photos |
| `contacts.rs`: matching and ranking rules, `subtitle`; `fuzzy.rs` | Share the rules as a function that returns scores. The launcher rows stay in Sextant |
| `kit/ical.rs`, `kit/recur.rs` | Nothing for contacts. The calendar project will want them |
| `tools/eds-check.sh` | Same method, extended with saves and a CardDAV server |

**Recommendation: shared crates, owned by this repository.** `crates/eds` and `crates/contacts-core` live in
this workspace, because this app has the stricter needs. Sextant later takes them as a git dependency pinned
to a commit, and deletes its copies. That needs this repository to be somewhere Sextant's build can fetch. Until then its code is the starting point and Sextant does not change.
Copying for good would leave two vCard parsers to fix. Both projects are GPL-3.0-or-later.

For the calendar project: source discovery, sign-in warnings, the private-EDS test setup and birthdays are
worth sharing. If it needs `eds` too, that crate moves to its own repository then. EDS already has a
calendar backend built from contacts, which is probably how birthdays appear.

## Accounts

COSMIC Settings has translated strings for "Online accounts" but no code using them (cosmic-settings source,
commit b4caefe, 2026-12-18). Today accounts are added with `gnome-online-accounts-gtk`, which is installed
here. The app's "Online accounts" button opens it, as Sextant does. When COSMIC Settings gets a page, the
button opens that.

| Account | Route |
|---|---|
| Google, Nextcloud | GNOME Online Accounts, then EDS over CardDAV |
| Fastmail, mailbox.org, other CardDAV | GNOME Online Accounts has a WebDAV account type and presets for these in its installed library; not tried |
| iCloud | Not tried. It should need the general CardDAV route and an app password |
| Microsoft 365, Exchange | Needs the separate `evolution-ews` package, which is available but not installed |

Outside GNOME Shell nothing prompts when a sign-in expires. Sextant already detects this
(`awaiting-credentials`), and this app uses the same check for its banner.

## Panel applet

A second program in the same package, `cosmic-ext-contacts-applet`.

- An icon in the panel opens a popup, 360 px wide, with a focused search field.
- Empty search: My Card, then contacts picked recently in the applet, then birthdays in the next 14 days
  (R2).
- Results show up to 8 people. Enter copies the first address or number, with buttons for mail, call and
  copy on each detail. "Open card" opens the app.
- It does not edit. New contact opens the app.
- It reads contacts when the popup opens and drops them a minute after it closes, so an unused applet costs
  almost nothing.

## Sextant hand-off

- The app accepts `show <book-uid> <contact-uid>` and `new` on its command line. A second start passes the request to the running window through libcosmic's `single-instance`
  feature. The window comes to the front with the launcher's activation token.
- In Sextant this is one new action on a contact row, "Open card", shown when the app is installed. Enter
  keeps its present meaning. Sextant must first keep the book UID with each contact; today it keeps only the
  contact UID.
- Only identifiers are passed, never names or addresses, because other programs can read a command line.

## Privacy

- Contact data goes only to EDS, which syncs with the user's own accounts. No telemetry, no avatar lookup,
  no update check.
- Logs hold counts, timings and error codes. They never hold names, UIDs, account names, queries or EDS
  error text, which can contain a UID.
- A map action hands the address to another app or website. It runs only on a click, and Settings chooses
  which (default: an installed `geo:` handler, then OpenStreetMap in the browser).
- A photo given as a web link shows initials unless EDS has already stored the picture.
- Drafts contain contact data. They are readable only by the user and deleted on a confirmed save.

## Performance goals

Measured with 5,000 made-up contacts, 1,000 of them with photos, on a desktop PC (32 cores) with the software renderer.

| What | Goal |
|---|---|
| Window drawn after start | 300 ms |
| Full list ready, EDS running | 500 ms |
| Full list ready, EDS not running | 1.5 s |
| Search key to redraw, p95 | 25 ms |
| Scrolling the list, p95, at scale 1 and 2 | 16.7 ms of work and even frame spacing, with no blank rows |
| Selecting a contact to its card drawn, p95 | 50 ms |
| Save in a local book | 100 ms |
| Applet popup with results ready | 200 ms |
| Memory: app / idle applet | 150 MB / 30 MB |
| CPU when idle | 0% |

Photos are decoded off the UI thread, at display size, and only for visible rows.

**Renderer: the software one, with a small fix carried in our own libcosmic.** libcosmic redraws the whole window background for
every changed rectangle, about 12 times a frame. The fix (`tools/damage-merge.patch` in the list test, about 20 lines)
merges the rectangles. The problem should be reported upstream. The GPU renderer is the fallback: it needs no fix, but
starts later and uses more memory.

Measured with 5,000 made-up contacts at 1080 × 720 on a 62 Hz virtual display, p95:

| | Software | Software + fix | GPU (AMD) | GPU (NVIDIA) |
|---|---|---|---|---|
| Scroll work per frame | 15.8 ms | 3.6 ms | 1.6 ms | similar to AMD |
| Frame spacing (perfect is 16.1) | 21.1 ms | 16.5 ms | 16.5 ms | similar to AMD |
| Scroll work at scale 2 | 51 ms | 10 ms | 1.6 ms | not recorded here |
| Search key to redraw | 9.7 ms | 5.3 ms | 3.0 ms | not recorded here |
| First frame | 28–83 ms | 30–47 ms | 75–89 ms, once 220 | 139 and 414 ms |
| Memory | 37 MB | 37 MB | 103 MB | 177 and 254 MB |

At scale 2 the fixed software renderer is fast enough for 60 Hz but not for 120 Hz.

## Packaging

- **.deb first**, with the same `debian/` layout as Sextant: one package with the app, the applet, a
  `text/vcard` file association and icons. Version 0.1.0 ships the app and its icons; the file association comes
  with import and the applet with its milestone. App id `io.github.prestonbrown.cosmic_ext_contacts`: libcosmic builds the single-instance D-Bus object path from the id and does not turn hyphens into underscores, so a hyphenated id cannot start.
- Depends on `evolution-data-server`. Recommends `gnome-online-accounts-gtk`.
- License GPL-3.0-or-later, as Sextant.
- **Flatpak, later.** EDS stays on the host, and the sandbox must be allowed to talk to it. GNOME Contacts'
  development manifest grants `AddressBook10`, `Sources5`, `Subprocess.Backend.*` and
  `org.gnome.OnlineAccounts`, plus read access to EDS photo folders. That gives the app every contact, which
  suits a contacts app, but the versioned names tie the build to the host's EDS. Starting the host's Online
  Accounts tool from a sandbox and shipping an applet in a Flatpak both need checking.

## Testing

- **Never the user's own contacts.** Integration tests run a private D-Bus session with a scratch home and
  their own EDS processes, as Sextant's `tools/eds-check.sh` does. The app refuses to start in test mode if
  its data folders are not scratch folders.
- **Offline** is made by a stand-in for the desktop portal's network monitor on the private bus
  (`tools/rig-network.py`, `GIO_USE_PORTALS=1`; the portal proxy resolver is replaced by `GIO_USE_PROXY_RESOLVER=dummy`).
  `test-eds.sh ctl DIR network down|up` flips it and EDS goes offline or online. Cutting the server's connection does
  not: EDS then keeps `Online` true and a save returns an error with nothing stored.
- **A local CardDAV server** (Radicale) in the same scratch folder, so the tests can change a card behind
  EDS's back, stop the server, and make a book read-only. The trial for this document worked this way.
- **Every row of the conflict and failed-save tables is a test.** Each ends by checking both the server's
  card and what the user would see.
- **vCard import** joins folded lines before sending a card to EDS, and converts the old Android
  `TEL;X-Custom(…)` label, which EDS drops. Both are tested.
- **vCard editing**: fixtures in the shape of Google, Apple, Nextcloud and Outlook exports. Edit one field and
  compare every other line with hand-written expected text.
- **Merge, search, duplicates**: unit tests with hand-written cases, including names without a Latin
  alphabet, one-word names and cards with no name.
- **UI**: only in a virtual desktop (`tools/gui-lib.sh`): screenshots of each state at 1080, 800 and 400 px, and a speed gate.
- **By hand**: one pass against real Google and Nextcloud test accounts before each release.
- Missing EDS or Radicale fails the test run. It does not skip.

## Risks to prove first

In order. Each is a small throwaway test.

1. **Queued edits: done.** Yes for edits and new cards, with the one exception under Saving. No for deletes.
2. **Google.** Does a real Google book keep categories, custom labels, photos and dates through a save? It
   decides whether groups sync for Google users. Also: does Google alter a card and still return an ETag?
   Compare Google's own copy after a save. Needs a test account.
3. **The list: done.** 5,000 rows scroll smoothly with rows built only for the visible range and the renderer fix under
   Performance goals. Not yet tried on the real desktop, above 60 Hz, or with contacts loading from EDS.
4. **Editing without loss: done.** 13 made-up cards came back byte for byte, and 28 edits changed only their
   own lines. EDS does damage three things, repaired in step 3 of Saving.
5. **The form.** Many text fields, label menus, focus order and Tab in libcosmic.
6. **The applet popup** taking keyboard focus for its search field.

## Milestones

| | Ends with |
|---|---|
| M0 Proof | Answers to risks 1–4, and this document corrected |
| M1 Viewer | An installable app: accounts, list, search, cards, field actions, live updates. Usable daily, changes nothing |
| M2 Editor | New, edit, delete, undo, drafts, conflicts, photos. Local and CardDAV books |
| M3 First release | Groups, import and export, My Card, settings, all window states, .deb |
| M4 Applet and Sextant | The applet, "Open card" in Sextant, and Sextant moved to the shared crates |
| M5 Second release | Duplicates and merge, linked cards, smart groups, sharing, birthdays |
| M6 Store | Flatpak, if the sandbox questions have answers |

## Open questions

1. **Are categories right for groups?** Recommended: yes, if risk 2 passes. Otherwise groups stay on this
   computer for Google accounts, and the app says so.
2. **Allow edits while offline?** Recommended: yes for edits and new cards, with "Waiting to sync" and kept
   drafts. No for deletes.
3. **Should likely matches across accounts be linked automatically?** Recommended: no. Suggest them, and let
   the user confirm, because a wrong link sends a message to the wrong person.
4. **What should Enter do in Sextant?** Recommended: keep it writing an email. Open card gets its own key.
5. **Is Microsoft 365 needed in the first release?** Recommended: no. Say that it needs `evolution-ews`.
6. **Is a Google test account available?** Recommended: make one for this. Tests should not touch personal
   contacts.

## Not verified

- Any real account: Google, Nextcloud, iCloud, Fastmail or Microsoft. CardDAV results come from Radicale.
- Whether Google keeps `CATEGORIES`, or maps its labels to them.
- The vCard tests with real exports. The cards were written from memory of each service's format.
- Waking from sleep, metered networks and power saver mode.
- The speed of reading cards with photos, and EDS start-up time.
- `gnome-online-accounts-gtk` was not run. Its account types were read from the installed library.
- EDS versions other than 3.56.2.

## Sources

- Evolution Data Server 3.56.2, `https://gitlab.gnome.org/GNOME/evolution-data-server/-/tree/3.56.2`:
  `src/private/*.AddressBook.xml`, `*.AddressBookView.xml`, `*.Source.xml`; `e-book-contacts-enums.h`
  (flags), `e-book-meta-backend.c` (offline queue), `e-book-backend-carddav.c`, `e-book-backend-file.c`,
  `e-data-book-view.c`
- Contacts User Guide for Mac (macOS 27), `https://support.apple.com/guide/contacts/toc`: lists, Smart
  Lists, link, merge, My Card, share, print, keyboard shortcuts
- GNOME Contacts development manifest, `build-aux/flatpak/org.gnome.Contacts.Devel.json`, main branch
- Sextant: `docs/DESIGN.md`, `src/accounts/`, `tools/eds-check.sh`
- libcosmic checkout 1f8d878, `src/widget`, `src/core.rs`, `src/app/mod.rs`

## Known limits

- Hidden parameters can move between entries when two entries hold the same number in different formats and the
  server reorders them, and when undoing an edit that swapped numbers between entries. The numbers are right; a
  parameter nobody can see lands on the other entry.
- ISO-2022-JP text (its escape bytes include `;`) and a Shift_JIS letter whose second byte is a backslash are not read
  correctly.
- Editing a card's notes or nicknames merges several NOTE or NICKNAME lines into one; parameters such as LANGUAGE on
  the later lines are dropped. The text is kept.
- A card with only an FN and an organization is treated as a company: its name boxes stay empty rather than splitting
  the FN.
- Deletes without an answer when the window closes go to a second process without a window (`leave.rs`), which tries for
  60 s; one that is slower is not kept for the next start. The app ends with `leave()`, never by closing the event loop.
