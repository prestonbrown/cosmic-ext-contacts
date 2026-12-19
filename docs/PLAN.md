# Contacts: first version (M1 Viewer)

Ends with an installable app that shows every contact, finds one fast, and runs its actions. It changes nothing: no
save, no delete, no import. Version 0.1.0.

## Items

| Item | Contents | Needs | State |
|---|---|---|---|
| 1a Core | `contacts-core`: lossless vCard reading, contact model, search, sorting and letter headings | – | done |
| 1b EDS | `eds`: address books, live views, photos, account status, the private test EDS | – | done |
| 1c App | Window, sidebar, list, card, search, field actions, window states, settings | 1a, 1b | landed on `app`, awaiting review (see APP-REPORT.md) |
| 1d Package | .deb, icon, desktop file, README (the speed gate is `tools/speed-gate.sh`; app id is `io.github.prestonbrown.cosmic_ext_contacts`), COSMIC checklist | 1c | in progress |
| Review | One review of the whole milestone, then fixes | 1d | |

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
