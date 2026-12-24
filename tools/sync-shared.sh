#!/usr/bin/env bash
# Refreshes the copy under vendor/ of the code this app shares with others, from a checkout of it. The copy is
# never edited by hand: change the source, commit there, run this.
#
#   tools/sync-shared.sh           copy the source's HEAD commit into vendor/ and rewrite vendor/README.md
#   tools/sync-shared.sh --check   fail, listing the files, when the copy differs from that commit
#
# EDS_REPO names the checkout; by default the folder beside this one. Only committed files are copied. A missing
# checkout is a failure in both modes. Building needs only what is in this repository.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
EDS_REPO=${EDS_REPO:-../cosmic-ext-eds}

die() { echo "sync-shared: $*" >&2; exit 1; }

mode=${1:-sync}
[ "$mode" = sync ] || [ "$mode" = --check ] || die "usage: tools/sync-shared.sh [--check]"
git -C "$EDS_REPO" rev-parse --verify -q HEAD > /dev/null || die "no checkout at $EDS_REPO"

stage=$(mktemp -d)
trap 'rm -rf "${stage:?}"' EXIT
git -C "$EDS_REPO" archive HEAD -- eds-calendar account-bar tools/fake-goa.py LICENSE | tar -x -C "$stage"
cp "$stage/LICENSE" "$stage/account-bar/LICENSE"
mv "$stage/LICENSE" "$stage/eds-calendar/LICENSE"
mv "$stage/tools/fake-goa.py" "$stage/fake-goa.py"
rmdir "$stage/tools"

if [ "$mode" = --check ]; then
    diff -rq "$stage/eds-calendar" vendor/eds-calendar || die "vendor/ does not match the source; run tools/sync-shared.sh"
    diff -rq "$stage/account-bar" vendor/account-bar || die "vendor/ does not match the source; run tools/sync-shared.sh"
    cmp "$stage/fake-goa.py" vendor/fake-goa.py || die "vendor/ does not match the source; run tools/sync-shared.sh"
    echo "vendor/ matches the source"
    exit 0
fi

rm -rf vendor/eds-calendar vendor/account-bar vendor/fake-goa.py
cp -a "$stage/eds-calendar" "$stage/account-bar" "$stage/fake-goa.py" vendor/
cat > vendor/README.md <<EOF2
# Code carried in this repository

Do not edit \`eds-calendar/\`, \`account-bar/\` or \`fake-goa.py\` here. They are copies of code shared with other apps, made by
\`tools/sync-shared.sh\`; \`tools/sync-shared.sh --check\` fails when they differ from the source.

| Path | What it is | Source commit | License |
|---|---|---|---|
| \`eds-calendar/\` | Evolution Data Server over D-Bus; Contacts uses its account health and sign-in rules | cosmic-ext-eds $(git -C "$EDS_REPO" rev-parse HEAD) | GPL-3.0-or-later |
| \`account-bar/\` | the warning bar and mark for an online account that is not working | the same | GPL-3.0-or-later |
| \`fake-goa.py\` | a stand-in Online Accounts for tests | the same | GPL-3.0-or-later |
| \`iced_graphics/\` | libcosmic's renderer crate with one change, see its \`PATCH.md\` | not synced | MIT |

The time zone table in \`eds-calendar/src/winzones.rs\` comes from Unicode CLDR (Unicode License v3).
EOF2
echo "vendor/ refreshed"
