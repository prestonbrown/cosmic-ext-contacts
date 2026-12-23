# Code carried in this repository

Do not edit `eds-calendar/` or `fake-goa.py` here. They are copies of code shared with other apps, made by
`tools/sync-shared.sh`; `tools/sync-shared.sh --check` fails when they differ from the source.

| Path | What it is | Source commit | License |
|---|---|---|---|
| `eds-calendar/` | Evolution Data Server over D-Bus; Contacts uses its account health and sign-in rules | cosmic-ext-eds 20c0d37346fe58a461631f4e28934ee49fe6cc81 | GPL-3.0-or-later |
| `fake-goa.py` | a stand-in Online Accounts for tests | the same | GPL-3.0-or-later |
| `iced_graphics/` | libcosmic's renderer crate with one change, see its `PATCH.md` | not synced | MIT |

The time zone table in `eds-calendar/src/winzones.rs` comes from Unicode CLDR (Unicode License v3).
