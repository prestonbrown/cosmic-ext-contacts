# Code carried in this repository

Do not edit `eds-calendar/`, `account-bar/` or `fake-goa.py` here. They are copies of code shared with other apps, made by
`tools/sync-shared.sh`; `tools/sync-shared.sh --check` fails when they differ from the source.

| Path | What it is | Source commit | License |
|---|---|---|---|
| `eds-calendar/` | Evolution Data Server over D-Bus; Contacts uses its account health and sign-in rules | cosmic-ext-eds 3ddeb12d46ba9086b14b21cf2bbc7f11bf7bf3df | GPL-3.0-or-later |
| `account-bar/` | the warning bar and mark for an online account that is not working | the same | GPL-3.0-or-later |
| `fake-goa.py` | a stand-in Online Accounts for tests | the same | GPL-3.0-or-later |
| `iced_graphics/` | libcosmic's renderer crate with one change, see its `PATCH.md` | not synced | MIT |

The time zone table in `eds-calendar/src/winzones.rs` comes from Unicode CLDR (Unicode License v3).
