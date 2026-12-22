#!/usr/bin/env bash
# Hardlink / reflink support between two folders, with a dummy file: bash tests/research/fs_links.sh <dir1> <dir2>
# Prints filesystem types, whether link(2) works between them (EXDEV = different filesystem or btrfs subvolume),
# and whether cp --reflink=always works. Creates and removes cs2m-linktest.* files only.
set -u
a=$1; b=${2:-$1}
for d in "$a" "$b"; do echo "$d: $(findmnt -no FSTYPE,SOURCE -T "$d") device $(stat -c %d "$d")"; done
head -c 1048576 /dev/urandom > "$a/cs2m-linktest.src"
ln "$a/cs2m-linktest.src" "$b/cs2m-linktest.link" 2>"$a/cs2m-linktest.err" && echo "hardlink: ok (links now $(stat -c %h "$a/cs2m-linktest.src"))" || echo "hardlink: no ($(sed 's/.*: //' "$a/cs2m-linktest.err"))"
cp --reflink=always "$a/cs2m-linktest.src" "$b/cs2m-linktest.ref" 2>"$a/cs2m-linktest.err" && echo "reflink: ok" || echo "reflink: no ($(sed 's/.*: //' "$a/cs2m-linktest.err"))"
rm -f "$a/cs2m-linktest.src" "$a/cs2m-linktest.err" "$b/cs2m-linktest.link" "$b/cs2m-linktest.ref"
