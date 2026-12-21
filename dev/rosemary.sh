#!/bin/sh
# Name the Rosemary every Mace installs (data/rosemary.json):
#
#   dev/rosemary.sh 0.6.1
#
# Try Roblox with that version first. Once the change is pushed to main, every
# Mace moves to it by itself; no release of Mace is needed. An older version
# works too, to take a bad one back.
set -eu
version=${1:?usage: dev/rosemary.sh VERSION (e.g. 0.6.1)}
echo "$version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || { echo "not a version: $version" >&2; exit 2; }
cd "$(dirname "$0")/.."
name=rosemary-steam-tool-$version-x86_64.tar.gz
base=https://github.com/microlift/rosemary/releases/download/v$version
sum=$(curl -fsSL "$base/SHA256SUMS" | awk -v name="$name" '{ sub(/^\*/, "", $2) } $2 == name { print $1 }')
[ "${#sum}" = 64 ] || { echo "Rosemary $version has no checksum for $name" >&2; exit 1; }
cat > data/rosemary.json <<END
{
  "version": "$version",
  "url": "$base/$name",
  "sha256": "$sum"
}
END
git --no-pager diff -- data/rosemary.json
