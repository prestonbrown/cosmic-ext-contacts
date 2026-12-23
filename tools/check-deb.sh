#!/usr/bin/env bash
# Installs a .deb with apt in a fresh container, runs it, then removes it and checks that
# nothing is left. Usage: tools/check-deb.sh <file.deb> <image>   (image: ubuntu:24.04,
# debian:13). DOCKER_CPUS limits the container's cores. With OLD_DEB set to an earlier
# package, that one is installed first and the install under test is an upgrade.
set -euo pipefail

deb=$(realpath "${1:?usage: check-deb.sh file.deb image}")
image=${2:?usage: check-deb.sh file.deb image}
cpus=()
[ -z "${DOCKER_CPUS:-}" ] || cpus=(--cpus "$DOCKER_CPUS")

old=()
[ -z "${OLD_DEB:-}" ] || old=(-v "$(realpath "$OLD_DEB")":/old.deb:ro)

docker run --rm "${cpus[@]}" "${old[@]}" -v "$deb":/pkg.deb:ro "$image" bash -euo pipefail -c '
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
if [ -e /old.deb ]; then
    apt-get install -y --no-install-recommends /old.deb
    echo "--- upgrade from $(dpkg-query -W -f="\${Version}" cosmic-ext-contacts)"
fi
apt-get install -y --no-install-recommends /pkg.deb
echo "installed: $(dpkg-query -W -f="\${Version}" cosmic-ext-contacts)"

echo "--- version"
cosmic-ext-contacts --version

# The program is a client of Evolution Data Server over D-Bus, so the package it depends on
# must be there and must ship the D-Bus service files the program asks for.
echo "--- Evolution Data Server"
dpkg -s evolution-data-server | grep -E "^Version:"
grep -l "org.gnome.evolution.dataserver" /usr/share/dbus-1/services/*.service | sed "s|^|service file: |"

echo "--- files"
dpkg -L cosmic-ext-contacts | sort > /tmp/files
dpkg-query -W -f="\${Conffiles}" cosmic-ext-contacts | awk "NF {print \$1}" > /tmp/conffiles
echo "conffiles: $(tr "\n" " " < /tmp/conffiles)"
for f in /usr/bin/cosmic-ext-contacts \
    /usr/share/applications/io.github.prestonbrown.cosmic_ext_contacts.desktop \
    /usr/share/icons/hicolor/scalable/apps/io.github.prestonbrown.cosmic_ext_contacts.svg \
    /usr/share/icons/hicolor/symbolic/apps/io.github.prestonbrown.cosmic_ext_contacts-symbolic.svg \
    /usr/share/metainfo/io.github.prestonbrown.cosmic_ext_contacts.metainfo.xml \
    /usr/share/doc/cosmic-ext-contacts/copyright; do
    test -e "$f" || { echo "missing $f"; exit 1; }
done
# Container images drop man pages and most docs from what dpkg unpacks, so these two
# are checked in the package itself.
dpkg-deb -c /pkg.deb > /tmp/contents
for f in ./usr/share/man/man1/cosmic-ext-contacts.1.gz \
    ./usr/share/doc/cosmic-ext-contacts/THIRD-PARTY-LICENSES.md.gz; do
    grep -q " $f\$" /tmp/contents || { echo "not in the package: $f"; exit 1; }
done

echo "--- dependencies"
dpkg -s cosmic-ext-contacts | grep -E "^(Depends|Recommends|Suggests):"
missing=$(ldd /usr/bin/cosmic-ext-contacts | grep "not found" || true)
test -z "$missing" || { echo "unresolved libraries:"; echo "$missing"; exit 1; }

# Leftovers are files from the package that are still on disk. After remove only
# configuration files (conffiles) may stay; after purge nothing may.
leftovers() {
    while read -r f; do
        if [ -f "$f" ] || [ -L "$f" ]; then echo "$f"; fi
    done < /tmp/files
}

echo "--- remove"
apt-get remove -y cosmic-ext-contacts
leftovers | sort > /tmp/left
hash -r
if ! command -v cosmic-ext-contacts > /dev/null; then echo "binary gone"; else echo "still on PATH"; exit 1; fi
unexpected=$(grep -vxFf /tmp/conffiles /tmp/left || true)
test -z "$unexpected" || { echo "left behind after remove: $unexpected"; exit 1; }
echo "kept after remove (conffiles): $(tr "\n" " " < /tmp/left)"

echo "--- purge"
# A package with no configuration files is gone from the dpkg database after remove, so there is
# nothing left for apt to purge.
if dpkg -s cosmic-ext-contacts > /dev/null 2>&1; then
    apt-get purge -y cosmic-ext-contacts > /dev/null
else
    echo "no configuration files: remove already purged it"
fi
left=$(leftovers)
test -z "$left" || { echo "left behind after purge: $left"; exit 1; }
test -z "$(dpkg -l | grep cosmic-ext-contacts || true)"
echo "OK $(cat /etc/os-release | sed -n "s/^PRETTY_NAME=//p")"
'
