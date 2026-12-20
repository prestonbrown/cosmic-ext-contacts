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

## M2: editing

### `eds` write interface (branch `eds-write`)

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
