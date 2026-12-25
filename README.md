# Contacts

A contacts app for the COSMIC™ desktop, written in Rust with libcosmic. It shows, edits and imports the contacts that
Evolution Data Server (EDS) holds for your online accounts and on this computer.

![The contact list and a card](docs/images/list.png)

## What it does

- Lists every contact, by address book or group, and finds one as you type: names, nicknames, companies, email and
  postal addresses, notes, and phone numbers by their digits.
- Opens email, phone, message, map and web links from a card, and copies any field.
- Adds, edits and deletes contacts, including pictures and groups. Deletions can be undone for 10 seconds, and saved
  changes can be undone while the app is open.
- Keeps unsaved changes as drafts. When a save is refused or the contact changed elsewhere, it says so and keeps your
  edit.
- Imports vCard files, and copies or exports one contact as a vCard.
- Follows changes made in other apps while it is open.
- Says when an online account needs you to sign in again.

[The manual](docs/MANUAL.md) explains each of these.

## Install

On Ubuntu 24.04, Debian 13 or another system that uses .deb packages, download
`cosmic-ext-contacts_0.2.1_amd64.deb` from the
[releases page](https://github.com/prestonbrown/cosmic-ext-contacts/releases) and install it:

```sh
sudo apt install ./cosmic-ext-contacts_0.2.1_amd64.deb
```

Version 0.1.0 only reads contacts. To install from source, see [Building](#building), then run `sudo just install`.

It needs `evolution-data-server`. `gnome-online-accounts-gtk` adds online accounts, and `xdg-utils` opens links.

## Keys

The most used ones. Ctrl+? in the app lists all of them.

| Key | Does |
|---|---|
| Ctrl+F | Search |
| Ctrl+N | New contact |
| Ctrl+E, or Enter on a card | Edit |
| Ctrl+S | Save |
| Delete | Delete the contact |
| Ctrl+Z, Ctrl+Shift+Z | Undo, redo |
| Ctrl+Shift+I, Ctrl+Shift+E | Import, export |
| F9, F6 | Sidebar, next pane |

## Where data is stored

Contacts belong to EDS, which other apps such as Evolution and GNOME Contacts share. EDS keeps them under
`~/.local/share/evolution/` and `~/.cache/evolution/`. The app adds:

- settings in `~/.config/cosmic/io.github.prestonbrown.cosmic_ext_contacts/`
- drafts of unsaved changes in `~/.local/state/cosmic-ext-contacts/drafts/`
- copies of cards an import replaced, as `~/.local/state/cosmic-ext-contacts/replaced-*.vcf`

## What it connects to

The app makes no network connection. It talks to EDS over the session D-Bus, and EDS talks to your accounts' servers.
It starts `xdg-open` for a link you click, `xdg-mime` to see whether an app handles `tel:`, `sms:` and `geo:`, and
`gnome-online-accounts-gtk` for **Accounts…**. With no maps app, an address opens in the browser at openstreetmap.org.

## Known limits

- No "My Card", merging of duplicates or panel applet.
- Groups are changed one contact at a time. They cannot be renamed or deleted as a whole.
- Mailing lists and Apple-style groups are shown but not edited. Chat accounts and social profiles are too.
- Export and copy take one contact at a time.
- [`docs/DESIGN.md`](docs/DESIGN.md#known-limits) lists limits in how some unusual cards are read and written.

## Building

You need Rust (edition 2024), `just`, `pkg-config` and `libxkbcommon-dev`. EDS is needed only to run.

```sh
cargo build --release
env -u WAYLAND_DISPLAY -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS cargo test --workspace
cargo fmt --check
cargo clippy --workspace --all-targets --all-features
```

`tools/test-eds.sh test` runs the EDS tests against a private EDS in a scratch folder, and
`tools/test-eds.sh run -- PROGRAM` runs a program against it with made-up contacts. The window scripts
(`tools/e2e*.sh`, `tools/screenshots.sh`) need `vdesk`, a headless desktop wrapper that is not part of this repository.

`tools/check-deb-local.sh` builds and checks the .deb in a container. `vendor/iced_graphics` is a patched copy of a
third-party crate (`vendor/iced_graphics/PATCH.md`). `THIRD-PARTY-LICENSES.md` lists the licenses of everything linked.

## License

The source is GPL-3.0-or-later. The built program links GPL-3.0-only crates from libcosmic, so the binary is
distributed under GPL-3.0. COSMIC is a trademark of System76, Inc.; this is an independent project.
