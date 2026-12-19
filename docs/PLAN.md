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
  finished, EDS missing, EDS back. It writes nothing to any book: no create, modify or remove call exists in the crate.
- Neither crate depends on the other. The app connects them.

## Budgets

The Performance goals in DESIGN.md that apply to a viewer. Search over 5,000 contacts: under 5 ms in `contacts-core`.

# M2: editing

Editing in `contacts-core`, proven before any interface exists. No UI, no D-Bus, no threads. The EDS write calls are
in `eds` (a separate item); the two crates do not depend on each other.

## contacts-core: editing interface

All of it is re-exported from the crate root.

**The form.** `Form::from_card(&Card)` is what a person edits: `name` (prefix, given, additional, family, suffix),
`nicknames`, `organization` (name, units), `title`, `role`, `phones`, `emails`, `addresses`, `urls`, `birthday`
(`PartialDate`, year optional), `dates`, `related`, `notes`, `categories` and `photo: PhotoEdit` (`Keep`, `Remove`,
`Replace { bytes, mime }`). Each repeated field is a `Vec<Item<T>>`: `value`, `label: Label`, `preferred`, and
`origin`, the document line it was read from (None for an entry added in the form; leave it as it is on edited
entries). Order in the vectors is not meaningful. A blank value is not written; blanking a value removes the entry.
`Form::default()` plus `new_card` makes a new contact.

**Labels.** `label_choices(ListKind) -> &[&str]` lists the built-in labels for a field (`Label::known(name)`); a
user's own text is `Label::custom(text)`. Custom labels are written as Apple `itemN.X-ABLabel` lines; built-in phone,
email, address and link labels as TYPE words.

**Writing.** `apply(&Card, &Form) -> Card` writes only what differs from the card's own form; other lines keep their
bytes, order, folding and line endings. A form equal to the card's gives the same bytes. Values are escaped, folded
at 75 octets (never inside a UTF-8 character) and encoded for the card's version: 2.1 gets quoted-printable with
`CHARSET=UTF-8` for non-ASCII or multi-line text, 3.0 and 4.0 plain UTF-8. `new_card(&Form) -> Card` makes a
vCard 3.0 with a fresh UID.

**Merging.** `merge(base: &Card, mine: &Form, theirs: &Card) -> Merged` where `base` is the card editing began from,
`mine` the form made from it, `theirs` the card now. `Merged { form, clashes }`: `merged.apply(&theirs)` writes the
result onto *theirs*, so its other lines and its `X-EVOLUTION-WEBDAV-ETAG` survive. `Clash { field: Field, mine,
theirs }` carries both values as display text; `Merged.form` holds Mine for every clash.
`merge_choosing(base, mine, theirs, &HashSet<Field>)` takes Theirs for the listed fields (the Mine / Theirs buttons).
Repeated entries match by value and label, not position. Separate parts combine: given name against family name,
an entry's label against its value.

**Checking a save.** `edit_missing(original, edited, current) -> Vec<Field>` lists what `edited` changed from
`original` that `current` does not hold; `edit_present` is true when it is empty. Plain text, names, dates, labels,
preferred flags, categories and nicknames must match exactly. A phone, email, link or address may come back with other
punctuation or case and still count, unless the edit itself only changed punctuation: then the card cannot show
whether the old or the new value is there, and the edit counts as missing. A picture that is a `file:` link where
data was expected is also unknown, so missing, unless the original had no picture or a different link. `X-EVOLUTION-*`
lines and parameter order never matter. For a repeated entry `Field::Entry::base` is the line in `edited`.

**Before sending.** `repair(&Card) -> Card` is step 3 of Saving: drops `X-EVOLUTION-E164` from phones, writes
`https\:` as `https:`, writes `data:` photos as `PHOTO;ENCODING=b;TYPE=…`. Unchanged bytes if nothing needs it.

**Drafts.** `Drafts::new(dir)` with `save(&Draft)`, `load(book, contact)`, `list() -> Listing { drafts, problems }`
and `delete(book, contact)`. `Draft { book_uid, contact_uid, state: DraftState, original: Option<Vec<u8>>, edited }`;
`original` is None for a new card. One file per card named by a hash, mode 0600 in a 0700 folder, written to a
temporary name and renamed. A cut-off, damaged or foreign file is an `Err` (or a `problems` entry), never a panic,
never deleted; `save` over one moves it aside as `*.damaged-*`. `delete` removes only a valid draft of that card.

**Reopening a draft.** `Form::from_draft(&original, &edited)` is the only way to turn a draft back into a form. It
gives entries the line numbers of `original`, so `merge(&original, &form, &theirs)` behaves exactly like the live
form did, and it carries the picture change. `Form::from_card(&edited)` does neither and must not be used for this.

**Undo.** `Undo::new(&before, &after)` then `undo.against(&current) -> Merged`: the revert as a merge against the
card as it is now, so it cannot overwrite a later change. A photo is restored only when `before` held embedded data.

## Decisions

- One rule decides whether two values are the same: same, different or unknown (`sameness.rs`). Loose keys only
  pair entries between two copies of a card. Whether something was edited is exact equality. Unknown is never taken
  as "present" and never as "nobody edited it": a merge reports a clash, a save check reports the edit missing.
- A picture edit merges only against a picture provably unchanged since the base. A base picture that is data and
  a current picture that is a `file:` link is unknown, so it clashes.
- Text in a character set other than UTF-8 is decoded with `encoding_rs` by its label (Windows-1252 without one).
  A line that is rewritten is written as UTF-8.

- `Contact::lines` records the document line behind each part of the contact (`Lines`); the form and `apply` use it.
- Not editable through the form: messaging (IMPP and `X-JABBER`-style), social profiles, mailing-list members, group
  members. Those lines are never touched.
- A line the form cannot rewrite in place (Android `X-ANDROID-CUSTOM` dates and relations, or a relabeled
  `ANNIVERSARY`, `X-EVOLUTION-SPOUSE`) is removed and written again as a standard line at the end of the card.
- A birthday without a year is `BDAY;X-APPLE-OMIT-YEAR=1604:1604-MM-DD` in 2.1 and 3.0, `--MMDD` in 4.0.
- The full name line follows the name: it is rewritten only when it equals the name it had before the edit.
- Changing any component of a structured value (N, ADR, ORG) writes the whole line, so a comma in an untouched
  component is escaped.
