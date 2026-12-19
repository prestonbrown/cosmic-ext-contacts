# Contacts

A contacts viewer for the COSMIC™ desktop, written in Rust with libcosmic. It shows the contacts that Evolution Data
Server (EDS) already holds for your accounts and finds one as you type.

**This is an early version (0.1.0). It only reads: it does not edit, add or delete contacts.** It has been tested
only in a virtual desktop, against made-up contacts in a private EDS. It has not been tried with a real Google or
Nextcloud account.

![The contact list and a card](docs/images/list.png)

## What it shows

- Every contact of every address book, or one book or group at a time. The sidebar lists the books and groups, with
  counts. A lock marks a read-only book, and a warning marks one that cannot sync.
- A card with the photo, name, company and every phone number, email address, postal address, website, date, related
  person and note. Fields a contact does not have are hidden. "Saved in" names the account the contact came from.
- A letter strip beside the list jumps to a letter.
- Search over names, nicknames, companies, addresses, phone numbers and notes. Phone numbers match by their digits,
  however they are written.
- Changes made in other apps while it is open: new, changed and removed contacts appear without a restart.
- Mailing lists and Apple-style groups.

Clicking a value on a card opens it: an email address in your mail app, a phone number or message in the app that
handles `tel:` or `sms:`, a website in your browser, an address on a map. A copy button on each field copies its value.
The call and message buttons appear only when an app is set to handle those links.

A phone number is dialed only when it reads as one number. An extension (`x12`, `ext. 12`, `;ext=12`, `#12`) is kept
out of the dialed digits, and a number with an extension has no message button. Letters count only in a whole number
such as `1-800-FLOWERS`. Anything else, like two numbers in one field, can be copied but not called.

A web, email, phone or map value that holds hidden characters, such as ones that reverse the text, is shown with each
one written out (`<U+202E>`) and is only copied, never opened.

| Narrow window | Card |
|---|---|
| ![A narrow window](docs/images/narrow.png) | ![A contact card](docs/images/card.png) |

Below 648 px wide the window shows one pane at a time: the list, then the card with a Back button.

## Where contacts come from

Contacts keeps no contacts of its own. It reads Evolution Data Server, the service that Evolution, GNOME Contacts and
other desktop apps share, so they all see the same data:

- Google, Nextcloud and other CardDAV accounts, added through Online Accounts. EDS does the sign-in and the sync.
- Local address books, such as "This computer".

To add an account, open Online Accounts (the button on the empty list, or `gnome-online-accounts-gtk` from a
terminal), add the account, and switch on its contacts. The new book appears in the sidebar. If
`gnome-online-accounts-gtk` is not installed, the button says so; the package is a recommended dependency.

If an account's sign-in has expired, Contacts shows a banner naming it, with a button to open Online Accounts. The
contacts EDS saved are still shown.

## Install

On Ubuntu 24.04, Debian 13 or another system that uses .deb packages, download
`cosmic-ext-contacts_0.1.0_amd64.deb` from the [releases page](https://github.com/prestonbrown/cosmic-ext-contacts/releases)
and install it:

```sh
sudo apt install ./cosmic-ext-contacts_0.1.0_amd64.deb
```

It depends on `evolution-data-server` and recommends `gnome-online-accounts-gtk` and `xdg-utils`. Remove it with
`sudo apt remove cosmic-ext-contacts`.

## Keys

| Key | Does |
|---|---|
| Ctrl+F | Go to the search field |
| Typing in the list | Jump to the name that starts with it |
| Up, Down, Home, End | Move through the list |
| Up, Down, Page Up, Page Down, Home, End | Scroll the card, while it is the active pane (F6) |
| Escape | Clear the search, then go back from the card |
| F9 | Show or hide the sidebar |
| F6 | Move between the panes; the active one gets a colored outline when you use the keyboard |
| Tab, Enter | Move to a card's buttons, and press one (the copy button of a field, for example) |
| Ctrl+comma | Settings |
| Ctrl+W, Ctrl+Q | Close the window, quit |

Most commands are also in the File and View menus.

## What it connects to

The program itself makes no network connection. It talks to Evolution Data Server over the session D-Bus, and EDS
talks to your accounts' servers. Contacts starts three other programs: `xdg-open` to open a link you click,
`xdg-mime` to find out whether an app handles `tel:`, `sms:` and `geo:`, and `gnome-online-accounts-gtk` when you
press the Online Accounts button. When no app handles `geo:`, an address opens in the browser as a search on
openstreetmap.org, only when you click it. The log on standard error holds counts, timings and error codes, never
names or searches.

## Settings

Open them with Ctrl+comma. They are stored by cosmic-config in
`~/.config/cosmic/io.github.prestonbrown.cosmic_ext_contacts/`:

- Sort by first name or last name.
- Show names as "First Last" or "Last, First".
- Open addresses in: automatic (a maps app that handles `geo:`, else OpenStreetMap in the browser), OpenStreetMap, or
  the maps app.

## Known limits

- It cannot edit, add, delete, import or export contacts, and it does not merge duplicates.
- Groups are shown, not changed. There is no My Card.
- It was measured only with the software renderer: 5,000 contacts scroll and search within a frame in a virtual desktop
  on a fast PC. A slow machine or a real compositor may differ. `docs/COSMIC-CHECKLIST.md` lists what has to be
  checked in a real COSMIC session.

Planned: editing, with undo and safe handling of failed saves; then vCard import and export and a panel applet.
`docs/PLAN.md` and `docs/DESIGN.md` have the details.

## Building

You need Rust (edition 2024, a recent stable toolchain), `pkg-config` and `libxkbcommon-dev`. EDS is needed only to run.

```sh
cargo build --release
env -u WAYLAND_DISPLAY -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS cargo test --workspace
cargo fmt --check
cargo clippy --workspace --all-targets --all-features
```

The tests that talk to EDS start their own private D-Bus and EDS processes in a scratch folder and never touch your
contacts or accounts: `tools/test-eds.sh test` (about 80 seconds). Do not run the program itself against your own
data while developing; `tools/test-eds.sh run -- PROGRAM` runs it against made-up contacts.

The window and speed scripts (`tools/e2e.sh`, `tools/speed-gate.sh`, `tools/screenshots.sh`) run the app in a virtual
desktop through the `vdesk` command, a small wrapper that starts a headless sway session with its own D-Bus. It is not
part of this repository.

To build the .deb on Ubuntu 24.04 in a container and check it on Ubuntu 24.04 and Debian 13: `tools/check-deb-local.sh`.
On a build machine, `tools/build-deb.sh` leaves the package in `dist/`. `just install` installs to `/usr`;
`just rootdir=/some/dir install` stages it elsewhere.

`vendor/iced_graphics` is a patched copy of a third-party crate; `vendor/iced_graphics/PATCH.md` says what changed.
Licenses of everything linked are in `THIRD-PARTY-LICENSES.md`.

## License

The source is GPL-3.0-or-later. The built program links three GPL-3.0-only crates from libcosmic, so the binary is
distributed under GPL-3.0. COSMIC is a trademark of System76, Inc.; this is an independent project.
