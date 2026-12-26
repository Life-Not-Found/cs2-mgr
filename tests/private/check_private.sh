#!/usr/bin/env bash
# Plants made-up leaks in a throwaway clone, one at a time, and expects scripts/check-private.sh to stop each of them,
# and to let ordinary changes through. Usage: tests/private/check_private.sh
# The home folder is made up as well; nothing of this PC is read or shown. What looks like a leak is put together here
# from pieces, or this file would be one.
set -uo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
export HOME=$tmp/home CS2M_DATA_DIR=$tmp/data TZ=UTC GIT_CONFIG_NOSYSTEM=1
unset PRIVATE_WORDS XDG_CONFIG_HOME
mkdir -p "$HOME/.local/share/Steam/config" "$CS2M_DATA_DIR"
at=@ id="7656119""8123456789"
printf '"users"\n{\n "%s"\n {\n  "AccountName"  "quietotter77"\n  "PersonaName"  "Quiet Otter"\n }\n}\n' "$id" > "$HOME/.local/share/Steam/config/loginusers.vdf"
echo '{"password": "tangerine-door", "host": ""}' > "$CS2M_DATA_DIR/server.json"
echo '[{"steamid": "1", "name": "Marmaduke"}]' > "$CS2M_DATA_DIR/admins.json"
cd "$tmp" && git clone -q --depth 1 "file://$repo" clone && cd clone || exit 1
cp "$repo/scripts/check-private.sh" scripts/
git config user.name tester; git config user.email "1+tester${at}users.noreply.github.com"
echo '(?i)\bzebulon\b' > .git/private-words
# One commit without this file, which has the made-up names in it.
rm -rf tests/private; git checkout -q --orphan clean; git add -A; git commit -q -m "the script being tested"
git for-each-ref --format='delete %(refname)' refs/remotes refs/tags | git update-ref --no-deref --stdin
git update-ref refs/remotes/origin/main HEAD
base=$(git rev-parse HEAD) bad=0
back() { git checkout -q --detach; git reset -q --hard "$base"; git clean -qfd; rm -f .git/private-seen; }
say() { [ "$1" = 1 ] && echo "ok   $2" || { echo "FAIL $2"; sed 's/^/       /' "$tmp/out"; bad=1; }; }
check() { scripts/check-private.sh "$@" > "$tmp/out" 2>&1; }
# stops <what> [args]: the change in the folder must be refused as a commit and, once committed, as a push.
stops() {
  git add -A -f; local a=1 b=1
  check --staged && a=0; git commit -q --no-verify -m change; check && b=0
  say $((a & b)) "stops $1"; back
}
passes() { git add -A; local a=0; check --staged && git commit -q --no-verify -m change && check && a=1; say $a "lets through $1"; back; }

check; say $((! $?)) "the files as they are"
echo "see Zebulon" > a.txt; stops "a name from the list"
echo "see Zebulon" > a.txt; git add -A; git commit -q --no-verify -m a; git rm -q a.txt; git commit -q --no-verify -m b
check; say $? "stops a name a later commit removed"; back
{ echo "Zebulon"; seq 400000; } > a.txt; stops "a name at the top of a big file"
echo hi > "zebulon notes.txt"; stops "a name in a file's name"
printf 'Zebulon' | iconv -t UTF-16LE > a.bin; stops "a name in UTF-16"
printf 'MZ\0Zebulon\0x' > a.dll; stops "a name between other strings of a program"
{ printf 'MZ\0\0'; printf 'Zebulon' | iconv -t UTF-16LE; } > a.dll; stops "a name in UTF-16 after other strings"
echo "by Zebulon, from somewhere" | base64 > a.txt; stops "a name in base64"
echo "x$(echo "by Zebulon, from somewhere" | base64)" > a.txt; stops "a name in base64 that starts one letter late"
echo "$HOME/x" > a.txt; stops "the home folder"
echo "/home/""somebody/x" > a.txt; stops "anybody's home folder"
echo 'C:\Users\''Somebody\x' > a.txt; stops "a home folder on Windows"
echo "thanks to quiet otter" > a.txt; stops "the name of a Steam account here"
echo "$((id - 76561197960265728))" > a.txt; stops "the number of a Steam account here"
echo "$id" > a.txt; stops "a Steam ID"
echo "MARMADUKE was on" > a.txt; stops "an admin of the server"
echo "join with tangerine-door" > a.txt; stops "the server's password"
echo "somebody${at}some-company.com" > a.txt; stops "an e-mail address"
echo "81.23"".44.9" > a.txt; stops "an address on the internet"
echo "10.0"".4.17" > a.txt; stops "an address at home"
echo "3c:7c:""3f:1a:2b:4d" > a.txt; stops "a network card"
echo "2a02:""8084:4e41:b80::1" > a.txt; stops "an IPv6 address"
echo "https://discord.com/api/""webhooks/123456789012345678/abc" > a.txt; stops "a Discord webhook"
echo "ghp""_abcdefghijklmnopqrstuvwxyz0123" > a.txt; stops "a GitHub token"
echo "sk-ant-""api03-abcdefghijklmnopqrstuvwxyz0123" > a.txt; stops "an API key"
echo "https://me:""hunter22${at}host/x" > a.txt; stops "a password in a link"
echo "0123456789ABCDEF""0123456789ABCDEF" > a.txt; stops "a server token"
echo "notes" > CLAUDE.md; stops "CLAUDE.md"
mkdir -p a/.claude; echo "notes" > a/.claude/x; stops "a .claude folder"
echo "x" > server.log; stops "a log"
printf 'GIF89a\1\0\1\0\0\0\0!\xfe\x10made by somebody\0;' > a.gif; git add a.gif; scripts/check-private.sh --seen a.gif; stops "text inside a picture, looked at or not"
printf '\x89PNG\r\n\x1a\n' > a.png; stops "a new picture nobody looked at"
printf '\x89PNG\r\n\x1a\n' > a.png; scripts/check-private.sh --seen a.png; cp .git/private-seen "$tmp/seen"; passes "a picture that was looked at"
echo hi | gzip > a.gz; stops "an archive"

echo x > a.txt; git add -A
git commit -q --no-verify -m "for Zebulon"; check; say $? "stops a name in a commit message"; back
echo x > a.txt; git add -A; TZ=Asia/Tokyo git commit -q --no-verify -m a; check; say $? "stops a time zone"; back
echo x > a.txt; git add -A; git -c user.email="me${at}some-company.com" commit -q --no-verify -m a; check; say $? "stops a real address as the author"; back
git -c user.email="me${at}some-company.com" tag -a vx -m x; check; say $? "stops a real address in a tag"; git tag -d vx > /dev/null
git tag zebulon-1; check; say $? "stops a name as a tag"; git tag -d zebulon-1 > /dev/null
echo "refs/heads/zebulon $base refs/heads/zebulon $base" | check --push; say $? "stops a name as a branch"
echo "refs/heads/main $base refs/heads/main $base" | check --push; say $((! $?)) "lets main through"
echo "ask Zebulon" > "$tmp/msg"; check --message "$tmp/msg"; say $? "stops a message before the commit"
printf 'fine\n# by Zebulon\n' > "$tmp/msg"; check --message "$tmp/msg"; say $((! $?)) "lets git's own comments in a message through"
echo "Zebulon" > "$tmp/x.exe"; check --file "$tmp/x.exe"; say $? "stops a built file"
printf 'MZ\0\0\x90\xa4 built by Zebulon \x85\0' > "$tmp/x.exe"; check --file "$tmp/x.exe"; say $? "stops a name in a program"
{ printf 'MZ\0\0'; printf 'Zebulon' | iconv -t UTF-16LE; } > "$tmp/x.exe"; check --file "$tmp/x.exe"; say $? "stops a name in a program's UTF-16"
echo '\bzeb\b' >> .git/private-words; printf 'MZ\0\0\x90\xa4zeb\x85\x01' > "$tmp/x.exe"; check --file "$tmp/x.exe"; say $((! $?)) "lets machine code that spells a short name through"; sed -i '$d' .git/private-words
check --file "$tmp/none.exe"; say $? "stops when the file is not there"
echo "Zebulon" > a.txt; git add -A; git commit -q --no-verify -m a
PRIVATE_WORDS='(?i)\bzebulon\b' check --ci; say $? "stops it in the workflow, with the list from the secret"; ! grep -qi zebulon "$tmp/out"; say $((! $?)) "without the name in the log"; back

{ echo "127.0.0.1 192.168.1.10 203.0.113.7 CS2 1.42.0.3 you${at}example.com /home/you/x"; } > a.txt; passes "addresses made for documentation"
echo "0C0E0C0E""0C0E0C0E0C0E0C0E0C0E0C0E" > a.txt; passes "a table of bytes in a program"
mv .git/private-words "$tmp/w"; check; say $? "stops everything without a list of names"; echo '(' > .git/private-words; check; say $? "and with a broken one"; mv "$tmp/w" .git/private-words
scripts/check-private.sh --install 2>/dev/null; echo "Zebulon" > a.txt; git add -A; ! git commit -q -m a 2>/dev/null; say $((! $?)) "git itself refuses the commit"
git reset -q --hard; echo fine > a.txt; git add -A; ! git commit -q -m "for Zebulon" 2>/dev/null; say $((! $?)) "and the message"
git commit -q -m fine 2>"$tmp/out"; say $((! $?)) "and takes an ordinary one"
echo "Zebulon" >> a.txt; git commit -qa --no-verify -m a; git init -q --bare "$tmp/there.git"; ! git push -q "$tmp/there.git" HEAD:refs/heads/main 2>/dev/null; say $((! $?)) "and refuses the push when the commit went past it"
[ $bad = 0 ] && echo "all passed"; exit $bad
