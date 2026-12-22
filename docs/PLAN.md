# Contacts: first version (M1 Viewer)

Ends with an installable app that shows every contact, finds one fast, and runs its actions. It changes nothing: no
save, no delete, no import. Version 0.1.0.

## Items

| Item | Contents | Needs | State |
|---|---|---|---|
| 1a Core | `contacts-core`: lossless vCard reading, contact model, search, sorting and letter headings | – | done |
| 1b EDS | `eds`: address books, live views, photos, account status, the private test EDS | – | done |
| 1c App | Window, sidebar, list, card, search, field actions, window states, settings | 1a, 1b | done |
| 1d Package | .deb, icon, desktop file, README (the speed gate is `tools/speed-gate.sh`; app id is `io.github.prestonbrown.cosmic_ext_contacts`), COSMIC checklist | 1c | done |
| Review | One review of the whole milestone, then fixes | 1d | done |

Left for later: everything under Editing, undo and failed saves; groups other than showing them; My Card; the applet.

## Interfaces

- **`contacts-core`** takes one vCard as text and returns a `Card`: the document with every line kept in order, and a
  read-only `Contact` (name parts, display name, company, role, labeled phones, emails, addresses, links, dates,
  related people, notes, categories, photo as bytes or location, kind: person, company, mailing list, Apple group).
  It never fails on odd input; a broken line stays in the document and is left out of the model.
- `Directory` in `contacts-core` holds the cards of all books, keyed by `ContactId { book, uid }`. It takes batches of
  added, changed and removed cards and answers: the sorted rows of a scope (all, one book, one group) with letter
  headings, and the ranked rows of a search. It is plain data with no threads.
- **`eds`** runs on its own thread and sends events over a channel: books found, changed or gone (`Book { uid, name,
  account, writable, status }`), cards added, changed or removed in batches as vCard text, a book's first load
  finished, EDS missing, EDS back. In M1 it wrote nothing to any book; M2 adds the write calls (see M2: editing).
- Neither crate depends on the other. The app connects them.

## Budgets

The Performance goals in DESIGN.md that apply to a viewer. Search over 5,000 contacts: under 5 ms in `contacts-core`.

# M2: editing (done)

Editing in `contacts-core`, proven before any interface exists. No UI, no D-Bus, no threads. The EDS write calls are
in `eds` (a separate item); the two crates do not depend on each other.

## contacts-core: editing interface

All of it is re-exported from the crate root.

**The edit.** All editing goes through `Edit`; the crate root exports no function that takes a form and a card
separately, so a form cannot be applied to a newer card or read back from a draft's card by mistake.
- `Edit::begin(&card, &reader)` starts editing a card. `reader` is any `Fn(&str) -> Option<Vec<u8>>` (a `file:` link in,
  the bytes out; `eds::read_photo` fits behind one) or `&NoPhotos`. Call it when the form opens, while the file behind a
  linked picture still holds the picture on show: the digest of the picture and, up to `MAX_PICTURE_BYTES` (4 MiB), its
  bytes are kept. Above the limit only the digest is kept: merging still notices their change, and undo of a change to
  that picture reports `Field::PhotoUnknown`.
- `Edit::create()` starts a new contact (a card with nothing but a fresh UID). `Edit::reopen(&draft)` restores an edit.
- `edit.form` is the public `Form` the interface changes. `edit.original()` is the card as editing began.
- `edit.card()` is the card to save: the form written into the original. Send it through `repair`.
- `edit.merge(&theirs, &reader) -> Merged` and `edit.merge_choosing(&theirs, &reader, &HashSet<Field>)` combine the
  edit with the card as it is now. Use them when a save finds the server's card changed.
- `edit.missing(&current, &reader) -> Vec<Field>` checks a card read back after the save: empty means saved.
  `edit.missing_after_merge(&theirs, &merged, &current, &reader)` does the same for an edit saved through `merge`.
- `edit.draft(book_uid, contact_uid, state) -> Draft` and `edit.undo(&saved, &reader) -> Undo`.

**The form.** `edit.form` is what a person edits: `name` (prefix, given, additional, family, suffix),
`nicknames`, `organization` (name, units), `title`, `role`, `phones`, `emails`, `addresses`, `urls`, `birthday`
(`PartialDate`, year optional), `dates`, `related`, `notes`, `categories` and `photo: PhotoEdit` (`Keep`, `Remove`,
`Replace { bytes, mime }`). Each repeated field is a `Vec<Item<T>>`: `value`, `label: Label`, `preferred`, and
`origin`, the document line it was read from (None for an entry added in the form; leave `origin` and `template` as
they are on entries read from the card; make added entries with `Item::new`). Order in the vectors is not meaningful.
A blank value is not written; blanking a value removes the entry. `Form::default()` is not for editing: use
`Edit::create()` for a new contact.

**Labels.** `label_choices(ListKind) -> &[&str]` lists the built-in labels for a field (`Label::known(name)`); a
user's own text is `Label::custom(text)`. Custom labels are written as Apple `itemN.X-ABLabel` lines; built-in phone,
email, address and link labels as TYPE words.

**Writing.** `edit.card()` writes only what differs from the card's own form; other lines keep their bytes, order,
folding and line endings. A form equal to the card's gives the same bytes. Values are escaped, folded at 75 octets
(never inside a UTF-8 character) and encoded for the card's version: 2.1 gets quoted-printable with `CHARSET=UTF-8` for
non-ASCII or multi-line text, 3.0 and 4.0 plain UTF-8.

**Merging.** `Merged { form, clashes }`: `merged.apply(&theirs)` writes the result onto *theirs*, so its other lines
and its `X-EVOLUTION-WEBDAV-ETAG` survive. `Clash { field: Field, mine, theirs }` carries both values as display text;
`merged.form` holds Mine for every clash. `merge_choosing` takes Theirs for the listed fields (the Mine / Theirs
buttons). Repeated entries match by value and label, not position. Separate parts combine: given name against family
name, an entry's label against its value.

**Checking a save.** `missing` lists what the edit changed that `current` does not hold. Plain text, names, dates,
labels, preferred flags, categories and nicknames must match exactly. A phone, email, link or address may come back
with other punctuation or case and still count, unless the edit itself only changed punctuation: then the card cannot
show whether the old or the new value is there, and the edit counts as missing. `X-EVOLUTION-*` lines and parameter
order never matter. For a repeated entry `Field::Entry::base` is the line in the original. A removed entry counts as
still there when `current` holds the same value under any label.

**Pictures.** A `file:` link says nothing about the picture: on CardDAV EDS keeps one link while the file behind it
changes, a local book hands out a new link for the same picture. The core compares SHA-256 digests
(`Picture::{Absent, Bytes, Link, Unknown}`). `Edit` keeps the digest of the picture the edit began with and merges
against it, never against the file behind the link as it is now. A picture that cannot be read is unknown:
`missing` returns `Field::PhotoUnknown` for it, which is neither held nor lost, so the app can say "can't confirm the
photo" and keep the draft; so does a picture the server turned into an `https:` link. A lost or foreign picture is
`Field::Photo`. In a merge, my picture or removal goes through only when theirs holds the base's bytes; theirs holding
my bytes already is fine; anything else, unknown included, is a `Field::Photo` clash. EDS does not re-encode a PNG
(probe on the private EDS, local and CardDAV books); a re-encoded picture would read as lost, which keeps the draft.

**Before sending.** `repair(&Card) -> Card` is step 3 of Saving: drops `X-EVOLUTION-E164` from phones, writes
`https\:` as `https:`, writes `data:` photos as `PHOTO;ENCODING=b;TYPE=...`. Unchanged bytes if nothing needs it.

**Drafts.** `Drafts::new(dir)` with `save(&Draft)`, `load(book, contact)`, `list() -> Listing { drafts, problems }`
and `delete(book, contact)`. A `Draft` comes from `edit.draft(...)` and goes back through `Edit::reopen(&draft)`;
`book_uid`, `contact_uid` and `state: DraftState` are public, the rest is read-only (`original()`, `edited()`,
`original_picture()`). It holds the original card, its picture digest and (for a linked picture) bytes, the edited card
and, for every entry of the edited card, the line of the original it came from, so a reopened draft merges exactly like
the live form. One file per card named by a hash, mode 0600 in a 0700 folder, written to a temporary name and renamed.
The file starts with its format version (now 1). A cut-off, damaged or foreign file is an `Err` (or a `problems`
entry), never a panic, never deleted; `save` over one moves it aside as `*.damaged-*`. A draft in a version this code
does not know is `DraftError::UnknownVersion`: `save`, `load` and `delete` leave the file exactly as it is and the app
should tell the person that a newer version holds the draft. `delete` removes only a valid draft of that card.

**Undo.** `edit.undo(&saved, &reader)` where `saved` is the card read back after the save (read the picture through
`reader` now, while the file still holds the saved one), then `undo.against(&current, &reader) -> Merged`: the revert as
a merge against the card as it is now, so it cannot overwrite a later change. A deleted entry comes back with its
unknown parameters and `X-ABADR` line when it is brought back unchanged. A changed picture comes back from the bytes
kept when editing began; when there are none the merge has a `Field::PhotoUnknown` clash. Undo assumes the edit was
saved as `edit.card()`; for one saved through `merge`, build the undo from the merge's own edit.

**Tests.** The writing, merging and checking functions that take a form and cards separately (`apply`, `merge*`,
`edit_missing*`, `edit_present*`, `new_card`, `Form::from_card`, `Form::from_draft`, `Undo::new`, `Pictures`) exist only
with the `raw` feature, which the crate's own tests turn on. The app must not.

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

## Decisions

- One rule decides whether two values are the same: same, different or unknown (`sameness.rs`). Loose keys only
  pair entries between two copies of a card. Whether something was edited is exact equality. Unknown is never taken
  as "present" and never as "nobody edited it": a merge reports a clash, a save check reports the edit missing.
- A picture edit merges only against a picture whose bytes are provably those of the base (see Pictures).
- Text in a character set other than UTF-8 is decoded with `encoding_rs` by its label. Valid UTF-8 is read as UTF-8
  whatever the label says; bytes that do not fit the label (a mislabeled UTF-8) are read as Windows-1252, which maps
  every byte, so no letter is lost; in text that is mostly valid UTF-8 only the damaged bytes are read that way. A line that is rewritten is written as UTF-8. Not handled: ISO-2022-JP, whose
  escape bytes include `;`, and a Shift_JIS letter whose second byte is a backslash.
- A phone number a server only reformatted (punctuation) is not an edit by the other side: my edit or deletion wins
  without a clash and my value is written exactly. When both sides reformat the same number, mine wins. A label or
  preferred change keeps theirs' formatting.
- TYPE lists keep the form the line had. A quoted list (`TYPE="WORK,VOICE"`) is written only in a 4.0 card that
  already had one; EDS does not split a quoted list in a 3.0 card, so `WORK,VOICE` would stop being a work phone. New
  lines use `TYPE=WORK,VOICE`. A TYPE token that loses nothing is not rewritten. A TYPE word with a `:` or `;` in it
  keeps its quotes, and added words go in a separate `TYPE=` parameter.
- A value with a `;` on a `tel:` line is written as plain text without `VALUE=uri`, because the `;` would read back
  as a URI parameter. An extension (`x12`) keeps the URI form. A value with a backslash or a line break is written as plain text too.

- `Contact::lines` records the document line behind each part of the contact (`Lines`); the form and `apply` use it.
- Not editable through the form: messaging (IMPP and `X-JABBER`-style), social profiles, mailing-list members, group
  members. Those lines are never touched.
- A line the form cannot rewrite in place (Android `X-ANDROID-CUSTOM` dates and relations, or a relabeled
  `ANNIVERSARY`, `X-EVOLUTION-SPOUSE`) is removed and written again as a standard line at the end of the card.
- A birthday without a year is `BDAY;X-APPLE-OMIT-YEAR=1604:1604-MM-DD` in 2.1 and 3.0, `--MMDD` in 4.0.
- The full name line follows the name: it is rewritten only when it equals the name it had before the edit.
- Changing any component of a structured value (N, ADR, ORG) writes the whole line, so a comma in an untouched
  component is escaped.

## eds: write interface

Everything is on `eds::Handle`; each call returns a `Receiver` that gets exactly one answer, and a request whose
worker stops first is answered `Interrupted`. Writes run on per-book tasks of the worker thread, so events keep
flowing while a save waits. Writes of one book run in order; books run side by side. Write calls have no short
time limit (`Config::write_timeout`, 300 s). `ModifyContacts`, `CreateContacts` and `RemoveContacts` always carry
the fail-on-conflict flag; there is no way to pass a flag. Creates go one card at a time.

- `save(Save { book, original: Option<String>, edited, matcher }) -> Receiver<SaveOutcome>`. `original` is the card
  as EDS delivered it when editing began (None for a new card); `edited` is the full card to write, ETag line
  unchanged, with a UID. `matcher(intended, stored)` says whether every change of `intended` is in `stored`; it is
  supplied by the caller (contacts-core's comparison). The steps are `steps.rs`: read, write, read back, decide.
  The call's reply is never used.
- `verify(Save)`: the same decision from a read-back, writing nothing. Call it for a card shown as waiting to sync,
  after the book comes back online or the book's cards change.
- `delete(book, seen) -> Receiver<DeleteOutcome>`: `seen` is the card the user saw. Refreshes first (server books),
  refuses offline, refuses if the card changed since `seen`, removes, and checks it is gone.
- `read_card(book, uid) -> Receiver<Result<Option<String>, String>>`; `refresh_book(book) -> Receiver<Refreshed>`.
- `SaveOutcome`: `Saved { card }`, `WaitingToSync { card }`, `RefusedByServer { card, local_copy_removed }` (for a
  new card EDS's copy was removed so the book can sync; keep the draft), `ReplacedByNewer { newer }`,
  `DeletedElsewhere`, `NotSaved { reason }` (nothing written; reason is a short error code),
  `Changed { newer }` (the card changed after editing began, or the server refused the write because it has a
  newer card: nothing of ours was written; merge with `newer`), `Unknown { reason }` (could not read back),
  `DraftOnly { reason }` (EDS's copy was removed and creating the card again left it nowhere: the draft is the
  only copy), `Interrupted`. Every outcome except `Saved` keeps the draft.
- `DeleteOutcome`: `Deleted`, `AlreadyGone`, `Changed { newer }`, `Offline`, `Failed { reason }`, `Interrupted`.
- `steps::{SaveJob, DeleteJob, is_clean, is_rejected, same_card, etag_of, without_etag}` are public and pure, for tests.
- Test rigs: `tools/test-eds.sh test` runs the read tests, then the write tests side by side (about 105 s).

## App: editing interface (landed on branch `edit-form`)

New modules: `decide.rs` (pure: save outcomes, merge limit, draft timing, undo history, delete countdown, default
book; tested row by row against DESIGN.md), `editor.rs` (the `Session`: the form as the window edits it, no widgets),
`edit_app.rs` (glue: `EditHost` in `App.ed`, `EditMsg`), `edit_ops.rs` (delete queue, undo/redo, closing),
`edit_view.rs` (form widgets), `draft_io.rs` (draft files, written by one thread), `picture.rs` and `picture_ui.rs`
(crop, scale, encode). `tools/e2e-edit.sh` drives the whole thing in vdesk against the private rig (scenes `edit new
delete draft conflict offline refused picture import-server`); `tools/recipe.sh` runs a list of keys and screenshots for looking at
a state; `tools/rig-proxy.py` is the refusing/offline server for the `offline` and `refused` scenes.

- Drafts live in `$XDG_STATE_HOME/cosmic-ext-contacts/drafts`, mode 0600 in a 0700 folder, written within 1 s of a
  change on a writer thread, deleted only when the save reads back as saved.
- The company switch is the window's: the form has no company flag, so the card is a company when it has no name
  parts and an organization name.
- Nickname and Department edit the first entry only. Year boxes need four digits.
- Saves waiting to sync are checked again at start, after each refresh of their book and every 15 s.
- Not in the app: renaming or deleting a group, My Card, merging duplicates, the applet.

## App: copy as vCard and export (landed on branch `vcf-share`)

`share.rs` (pure: card text, clipboard offer, file name, whole-file write) and `share_app.rs` (the two actions).
- Ctrl+Shift+C / Edit > Copy as vCard puts the selected card on the clipboard as `text/vcard`, `text/x-vcard` and
  `text/plain`, and shows a toast. Ctrl+Shift+E / File > Export… opens the portal save dialog, named `<Display Name>.vcf`,
  and writes through a temporary file in the same folder and a rename. Read-only books work too.
- The text is the stored card: every line keeps its bytes and folding; line breaks become CRLF. Removed: `X-EVOLUTION-*`
  lines (ETag, list flags, file-as and the like) and `X-EVOLUTION-*` parameters (`X-EVOLUTION-E164` on phones). Kept
  although they carry the prefix: SPOUSE, ANNIVERSARY, MANAGER, ASSISTANT, BLOG-URL, VIDEO-URL, CALURI, FBURL, which hold
  what a person typed. UID, REV and embedded photos stay.
- The app selects one card at a time, so both actions take one card; `cards_text` joins several for when multiple
  selection lands. There is no list-row context menu yet; add the entries there with it.
- Tests set `CONTACTS_TEST_EXPORT` (with `CONTACTS_TEST_MODE=1`) to name the file instead of opening the dialog.

## App: help, narrow window, import (done)

- `help.rs`: the context drawer (settings, keyboard shortcuts, About). The shortcuts view is made from `keybinds()`
  with `crates/cosmic-keylabel`, plus the keys handled outside the map.
- `import.rs` (pure: split, limits, what is removed from or added to a card; `contacts_core::card_for_eds` settles character
  sets, quoted-printable breaks and Android labels) and `import_app.rs` (dialog, one save at a
  time). A duplicate is a card whose UID the chosen book has. Replacing keeps the old card in
  `replaced-<time>.vcf` beside the drafts folder and carries the stored card's `X-EVOLUTION-WEBDAV-*` lines.
- A book that closes during an import is waited for up to 30 s, an unreachable server up to 5 s; then the import stops and
  can go on from there. A new card whose UID a server refuses is sent again under `plain_uid`. A stored card that says what the file says is not written.
- A copy to another account goes to a book that is ready, keeps its UID on a second try, and closes the form once it reads back as saved.
