# Contacts

A contacts app for the COSMIC desktop, in Rust with libcosmic, over Evolution Data Server (EDS).

- `docs/DESIGN.md`: what it does and why.
- `vendor/eds-calendar`: a copy of code shared with other apps (account health and sign-in rules). Never edit it here;
  see `vendor/README.md` and `tools/sync-shared.sh`.

## Build and check

```sh
cargo build --release
cargo test --workspace
cargo fmt --check
cargo clippy --workspace --all-targets --all-features   # no new warnings
tools/test-eds.sh test   # the EDS tests, about 80 s; `cargo test` does not run them
tools/account-check.sh   # a fake account signed out and in under the release window
tools/e2e-accounts.sh   # the Accounts entries in vdesk with a stub accounts tool; THEME=light for the light theme
```

`tools/test-eds.sh run -- PROGRAM` runs a program against a private EDS with made-up contacts.

## Rules

- **Never touch the user's own contacts, accounts or running EDS.** Every test that talks to EDS starts a private bus
  and its own EDS processes with a scratch home. Test code refuses to run if a data folder is not a scratch folder.
- **Never open a window, send keys or take screenshots on the live desktop.** Use a virtual desktop (`tools/gui-lib.sh` starts one with `vdesk`). Run everything else with
  `WAYLAND_DISPLAY`, `DISPLAY` and `DBUS_SESSION_BUS_ADDRESS` unset. Never `ydotool`.
- Never start a plain `dbus-run-session`: it can unmount the Flatpak document folder of the live session. Private buses
  use a `--config-file` without the system's service folders.
- Only made-up people in tests, fixtures and screenshots.
- Logs carry timestamps, and hold counts, timings and error codes. Never names, UIDs, account names or searches.
- Expected values in tests are written by hand, never computed by the code under test.
- Comments say what the code does now, not its history. American spelling.

## Git

Work items go in `.worktrees/<name>` on their own branch and are merged to `main` after review. Stage explicit paths.
