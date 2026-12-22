#!/usr/bin/env bash
# Read-only audit: which files of a server install share an inode with the CS2 client install?
#   bash tests/research/check_links.sh <client install> <server install>
# Exit 1 when any shared file is not a .vpk, or is gameinfo.gi, under cfg/, a binary dir or addons/.
set -u
export LC_ALL=C
C=$1; S=$2
[ "$(stat -c %d "$C")" = "$(stat -c %d "$S")" ] || { echo "different filesystems: nothing can be shared"; exit 0; }
t=$(mktemp -d)
(cd "$C" && find . -type f -links +1 -printf '%i %p\n' | sort) > "$t/c"
(cd "$S" && find . -type f -links +1 -printf '%i %p\n' | sort) > "$t/s"
join "$t/c" "$t/s" > "$t/shared"
bad=$(awk '{p=$3} p !~ /\.vpk$/ || p ~ /gameinfo\.gi|\/cfg\/|\/bin\/|\/addons\// {print p}' "$t/shared")
echo "shared with the client: $(wc -l < "$t/shared") files"
[ -z "$bad" ] && { echo "all of them .vpk outside cfg/, bin/, addons/: ok"; rm -rf "$t"; exit 0; }
echo "NOT ALLOWED (must be a separate copy):"; echo "$bad" | sed 's/^/  /'; rm -rf "$t"; exit 1
