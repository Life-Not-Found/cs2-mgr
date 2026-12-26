#!/usr/bin/env bash
# Looks for personal information in everything a push would publish: every version of every file, the files' names,
# commit messages, authors, dates, branch and tag names. Git runs it before each commit and each push (also from VS Code)
# and a hit stops it.
#
#   scripts/check-private.sh --install        once per clone: makes git run it by itself
#   scripts/check-private.sh                  check now: this branch and the tags
#   scripts/check-private.sh --seen <file>... these pictures, videos or archives were looked at and show nothing private
#   scripts/check-private.sh --file <file>... check files that are not in git, like a built exe
#   scripts/check-private.sh --ci             in the release workflow: nothing of this PC to compare with
#
# Three lists of what to look for:
#   - what nobody should publish (keys, tokens, addresses, e-mail, home folders), below
#   - what this PC knows about its owner, read again each time: user, PC name, time zone, disks, network, Steam accounts,
#     the server's token, password, admins and players
#   - .git/private-words, one Perl regex a line: what no file here says, like first names. Never in the repository itself.
#     The workflow takes the same list from the secret PRIVATE_WORDS, when there is one.
# Tested by tests/private/check_private.sh.
set -euo pipefail
export LC_ALL=C
mode=${1:-}
[ "$mode" = --ci ] && { ci=1; shift; mode=${1:-}; } || ci=0
here=$PWD
cd "$(git rev-parse --show-toplevel)"
dir=$(git rev-parse --absolute-git-dir)
words=$dir/private-words seen=$dir/private-seen
say() { printf '%s\n' "$*" >&2; }
die() { say "STOPPED: $*"; exit 1; }

if [ "$mode" = --install ]; then
  mkdir -p "$dir/hooks"
  for h in pre-push:--push pre-commit:--staged commit-msg:--message; do
    f=$dir/hooks/${h%%:*}
    if [ -e "$f" ] && ! grep -q check-private.sh "$f"; then die "$f is there already and is not this check's."; fi
    printf '#!/usr/bin/env bash\nexec "$(git rev-parse --show-toplevel)/scripts/check-private.sh" %s "$@"\n' "${h#*:}" > "$f"
    chmod +x "$f"
  done
  [ -e "$words" ] || say "Now list your names, PC names and paths in $words, one regex a line."
  say "Git checks every commit and every push now."
  exit 0
fi
if [ "$mode" = --seen ]; then
  shift
  for f in "$@"; do (cd "$here" && git hash-object --no-filters -- "$f") >> "$seen"; done
  exit 0
fi

# ---- What nobody should publish, whoever it is. Made-up Steam IDs (rows of zeros) and documentation addresses are fine.
find='7656119(?!0000000|8000000|7960265728)\d{10}|\[U:1:(?!12345678\])\d{6,}|STEAM_[01]:[01]:\d{5,}'
find+='|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_\w{20,}|glpat-[\w-]{20}|npm_[A-Za-z0-9]{36}|AKIA[0-9A-Z]{16}|AIza[\w-]{35}|sk-(?:[a-z0-9]{2,8}-){0,2}[A-Za-z0-9_]{20,}|xox[abpr]-[\w-]{10,}'
find+='|discord(?:app)?\.com/api/webhooks/\d+|eyJ[\w-]{10,}\.eyJ[\w-]{10,}|-----BEGIN [A-Z ]*PRIVATE KEY|://(?!127\.|localhost)[\w.%+-]{1,40}:(?:(?![/@"<>${}])[\x21-\x7e]){3,60}@[\w-]'
# E-mail anywhere but at the services commits are made with. (After a / it is a message ID in a mailing list's link.)
find+='|(?<![\w.%+/-])(?!git@github\.com|noreply@|appro@openssl\.org)[\w.%+-]+@(?!users\.noreply\.github\.com|(?:[\w-]+\.)*example\.(?:com|org|net)\b)[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[a-z]{2,6}\b(?!\.?\w)'
# Network: any address that is not this PC itself, a version number of CS2 or an assembly, or made for documentation.
find+='|(?<![\w.])(?!0\.|127\.|\d+\.0\.0\.\d+(?![\d.])|1\.\d\d\.0\.\d|1\.2\.3\.4|1\.1\.1\.1|8\.8\.8\.8|192\.0\.2\.|198\.51\.100\.|203\.0\.113\.|192\.168\.1\.10(?!\d)|2(?:2[4-9]|[345]\d)\.)(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)(?![\w.]*\d)'
find+='|(?<![\w:])(?!(?:00:){5}00)(?i:(?:[0-9a-f]{2}:){5}[0-9a-f]{2})(?![\w:])|(?<![\w:])(?i:2[0-9a-f]{3}:(?!db8)[0-9a-f]{1,4}:(?:[0-9a-f]{0,4}:){1,5}[0-9a-f]{1,4})(?![\w:])'
find+='|/(?:home|Users)/(?!(?:you|user|bob|x|runner|runneradmin|Shared)\b)\w|(?i:[a-z]:\\{1,2}Users\\{1,2}(?!(?:you|user|bob|x|public|default|runner|runneradmin)\b)\w)'

# ---- What this PC knows. Each value as a whole word, in any case; very short ones match by chance in the plugin's DLL.
known=()
add() { local min=$1 v; while IFS= read -r v; do v=${v//\\E/}; [ ${#v} -lt "$min" ] || known+=("$v"); done; }
if [ $ci = 0 ]; then
  grep -q '[^[:space:]]' "$words" 2>/dev/null || die "$words is missing or empty, so names cannot be checked. One Perl regex a line."
  while IFS= read -r w; do [ -z "$w" ] || find+="|(?:$w)"; done < "$words"
  user=$(id -un) data=${CS2M_DATA_DIR:-$HOME/.local/share/cs2-manager}
  add 4 <<< "$HOME"
  add 3 <<< "$user@"
  add 5 < <({ getent passwd "$user" 2>/dev/null | cut -d: -f5 | cut -d, -f1; git config --global user.name; git config --global user.email; } 2>/dev/null)
  zone=$(readlink -f /etc/localtime 2>/dev/null | sed -n 's|.*/zoneinfo/||p' || true)
  case $zone in */*) add 5 <<< "$zone"; add 5 <<< "${zone##*/}" ;; esac
  add 6 < <(findmnt -rno TARGET 2>/dev/null | grep -E '^/(mnt|media|run/media|Volumes)/' || true)
  add 7 < <(ip -o addr 2>/dev/null | grep -oP 'inet6? \K[0-9a-f.:]+' | grep -vE '^(127\.|::1$)' || true)
  add 17 < <(cat /sys/class/net/*/address 2>/dev/null | grep -v '^00:00:00:00:00:00' || true)
  add 20 < <(cat "$HOME"/.ssh/*.pub 2>/dev/null | cut -d' ' -f2 || true)
  add 5 < <(cat "$HOME"/.ssh/*.pub 2>/dev/null | cut -s -d' ' -f3- || true)
  # Steam accounts used here: names, 64-bit IDs and the short account numbers.
  steam=$(cat "$HOME"/.local/share/Steam/config/loginusers.vdf "$HOME"/.steam/steam/config/loginusers.vdf 2>/dev/null || true)
  add 4 < <(grep -oP '"(?:AccountName|PersonaName)"\s+"\K[^"]+' <<< "$steam" || true)
  # The server that runs here: token, password, address, admins and everybody who played on it.
  live=$(cat "$data"/{server,admins,inbox}.json 2>/dev/null || true)
  add 4 < <(grep -oP '"(?:gslt|password|authkey|rconPassword)"\s*:\s*"\K[^"]+' <<< "$live" || true)
  add 4 < <(cat "$data/admins.json" 2>/dev/null | grep -oP '"name"\s*:\s*"\K[^"]+' || true)
  add 4 < <(grep -oP '"(?:player|playerName)"\s*:\s*"\K[^"]+' <<< "$live" || true)
  add 7 < <(grep -oP '\b\d{1,3}(?:\.\d{1,3}){3}\b' <<< "$live" | grep -vE '^(127|0)\.' || true)
  while IFS= read -r id; do
    [ -n "$id" ] || continue
    known+=("$id"); add 6 <<< "$((id - 76561197960265728))"
  done < <(grep -oP '7656119\d{10}' <<< "$steam$live" | sort -u || true)
  # A short PC name is a word like any other: only as it is written, and not between the bytes of a program.
  pc=$(uname -n); pc=${pc%%.*}
  [ ${#pc} -lt 3 ] || for v in "$pc" "${pc^}" "${pc^^}"; do find+="|(?<![A-Za-z0-9\x80-\xff])\Q$v\E(?![A-Za-z0-9\x80-\xff])"; done
  while IFS= read -r v; do [ -z "$v" ] || find+="|(?i:(?<![A-Za-z0-9])\Q$v\E(?![A-Za-z0-9]))"; done < <(printf '%s\n' "${known[@]}" | sort -u)
elif [ -n "${PRIVATE_WORDS:-}" ]; then
  while IFS= read -r w; do w=${w%$'\r'}; [ -z "$w" ] || find+="|(?:$w)"; done <<< "$PRIVATE_WORDS"
fi
# 32 hex digits: a server token or a Steam key. Not the same few digits over and over, as in the tables of a program.
# (Last, so that its group does not renumber those in the list of names.)
find+='|(?<![0-9A-Za-z])(?!([0-9A-Fa-f]{1,8})\g{-1}{3})(?:[0-9A-F]{32}|(?!89504e47)[0-9a-f]{32})(?![0-9A-Za-z])'
rc=0; grep -qP "$find" < /dev/null 2>/dev/null || rc=$?
[ $rc -le 1 ] || die "a line in the list of names is not a valid regex."

# ---- Looking
# A program's text, one string a line: zero bytes end a string, or stand between the letters of UTF-16 (the plugin's DLL).
strings_of() { tr '\0' '\n' < "$1"; echo; { grep -aoP '(?:[\t\x20-\x7e]\x00){3,}[\t\x20-\x7e]?' "$1" || true; } | tr -d '\0'; }
# Lines of the input with something in them. grep reads to the end, and an error of grep is an error here, not "nothing found".
count() {
  local n rc=0
  n=$(grep -acP "$find") || rc=$?
  [ $rc -le 1 ] || { say "STOPPED: the search itself failed."; exit 2; }
  echo "$n"
}
# The readable text inside base64: a piece can start at any of four places, all pieces are decoded in one go.
unbase64() {
  local runs from
  runs=$({ grep -aoP '[A-Za-z0-9+/_-]{16,}' || true; } | tr -- '-_' '+/' | sort -u)
  for from in 1 2 3 4; do
    cut -c$from- <<< "$runs" | sed -E 's/^((.{4})*).{0,3}$/\1/' | base64 -d 2>/dev/null | { grep -aoP '[\t\x20-\x7e]{8,}' || true; }
  done
}
twice() {
  local f a b
  f=$(mktemp); cat > "$f"
  strings_of "$f" > "$f.text"
  a=$(count < "$f.text") && b=$(unbase64 < "$f.text" | count) || { rm -f "$f" "$f.text"; exit 2; }
  rm -f "$f" "$f.text"; echo $((a + b))
}
bad=0
hit() { [ $bad = 1 ] || say "STOPPED: personal information in what would be published."; bad=1; say "  $*"; }
# A name that is itself the hit stays out of the workflow's public log.
shown() { if [ $ci = 1 ] && [ "$(count <<< "$1")" != 0 ]; then echo "(a private name)"; else echo "$1"; fi; }

pictures='\.(gif|jpe?g|png|webp|ico|bmp|tiff?|avif|heic)$'
opaque='\.(gif|jpe?g|png|webp|ico|bmp|tiff?|avif|heic|mp4|webm|mkv|mov|mp3|ogg|wav|pdf|gz|tgz|zip|7z|rar|xz|zst|bz2|tar|vpk|bundle|dem)$'
never='(?:.*/)?(CLAUDE(\.local)?\.md|\.claude/.*|\.env(\..*)?|(server|admins|db|inbox|access|difficulty|window|tournament)\.json|id_(rsa|ed25519|ecdsa)[^/]*|[^/]*\.(pem|key|pfx|bundle|log|mdmp|core|sqlite|private))$'
where() { [ "$mode" = --staged ] && return; git log --format=' in %h' --reverse --find-object="$1" "${revs[@]}" | sed -n 1p; }

# Which files of a "hash path" list have something in them: all at once, and only where there is a hit half by half.
narrow() {
  local n lines h f
  lines=$(wc -l <<< "$1")
  if [ "$lines" = 1 ]; then
    read -r h f <<< "$1"; n=$(git cat-file blob "$h" | twice)
    [ "$n" = 0 ] || hit "$(shown "$f")$(where "$h"): $n line(s) (git show ${h:0:12})"
  elif [ "$(cut -d' ' -f1 <<< "$1" | git cat-file --batch | twice)" != 0 ]; then
    narrow "$(head -n $((lines / 2)) <<< "$1")"
    narrow "$(tail -n +$((lines / 2 + 1)) <<< "$1")"
  fi
}

# Lists of "hash path": $1 = everything to read, $2 = what is new and may hold something this cannot read.
files() {
  local all=$1 new=$2 text h f n
  [ "$(cut -d' ' -f2- <<< "$all" | count)" = 0 ] || while read -r h f; do
    [ "$(count <<< "$f")" = 0 ] || hit "the name of a file: $(shown "$f")"
  done <<< "$all"
  while read -r h f; do hit "$(shown "$f")$(where "$h"): this kind of file stays on the PC"; done < <(grep -iP "^\w+ $never" <<< "$all" | sort -u || true)
  # Pictures: random bytes match short names, so only what cameras and editors write into them.
  while read -r h f; do
    n=$(git cat-file blob "$h" | grep -acP 'Exif\x00\x00|http://ns\.adobe\.com|Photoshop 3\.0|(?:tEXt|zTXt|iTXt|eXIf)[\x20-\x7eMI]|\xff\xfe\x00.[\x20-\x7e]{4}|!\xfe[\x08-\xff][\x20-\x7e]{8}' || true)
    [ "$n" = 0 ] || hit "$(shown "$f")$(where "$h"): the picture carries text or camera data (place, program, author). Save it without"
  done < <(grep -iE "$pictures" <<< "$all" || true)
  text=$(grep -viE "$pictures" <<< "$all" || true)
  [ -z "$text" ] || narrow "$text"
  [ $ci = 1 ] || while read -r h f; do
    grep -qxF "$h" "$seen" 2>/dev/null || hit "$f$(where "$h") is new and cannot be read by this check. Look at it, then: scripts/check-private.sh --seen '$f'"
  done < <(grep -iE "$opaque" <<< "$new" || true)
}
done_() { [ $bad = 0 ] || { say "$1"; exit 1; }; }

case $mode in
  --file)
    shift; cd "$here"
    # Of a program only what can be read: three letters between two instructions are nobody's name.
    readable() { if [ "$(head -c 4096 "$1" | tr -dc '\0' | wc -c)" = 0 ]; then cat "$1"; else strings_of "$1" | { grep -aoP '[\t\x20-\x7e]{6,}' || true; }; fi; }
    for f in "$@"; do [ -r "$f" ] || die "cannot read $f"; n=$(readable "$f" | twice); [ "$n" = 0 ] || hit "$f: $n line(s)"; done
    done_ "Do not hand it out."; say "No personal information in: $*"; exit 0 ;;
  --message)   # what git itself puts into the file starts with #
    [ "$(sed '/^# -* >8/,$d;/^#/d' "$2" | count)" = 0 ] || hit "the commit message"
    done_ "Nothing was committed."; exit 0 ;;
  --staged)
    for who in GIT_AUTHOR_IDENT GIT_COMMITTER_IDENT; do
      [[ $(git var $who) == *"@users.noreply.github.com>"* ]] || hit "$who has a real e-mail address: git config user.email <number>+<name>@users.noreply.github.com"
    done
    all=$(git -c core.quotePath=false diff --cached --raw --no-abbrev --no-renames --diff-filter=ACMT | awk -F'\t' '{split($1, a, " "); if (a[2] != "160000") print a[4] " " $2}')
    [ -z "$all" ] || files "$all" "$all"
    done_ "Nothing was committed."; exit 0 ;;
esac

revs=() names=
case $mode in
  --push) while read -r from sha to _; do [[ $sha =~ ^0+$ ]] || { revs+=("$sha"); names+="$from $to"$'\n'; }; done ;;   # all zeros: a ref is deleted
  *) mapfile -t revs < <(git for-each-ref --format='%(objectname)' refs/tags; git rev-parse HEAD); names=$(git rev-parse --abbrev-ref HEAD; git tag) ;;
esac
[ ${#revs[@]} -gt 0 ] || exit 0
[ "$(count <<< "$names")" = 0 ] || hit "the name of the branch or a tag"

blobs() { git cat-file --batch-check='%(objecttype) %(objectname) %(rest)' | sed -n 's/^blob //p'; }
all=$(git rev-list --objects "${revs[@]}" | blobs)
[ -n "$all" ] || die "nothing to check, something is wrong."
files "$all" "$(git rev-list --objects "${revs[@]}" --not --remotes | blobs)"

zoned=0
while IFS=$'\t' read -r h zones mails; do
  [ "$zones" = "+0000 +0000" ] || [ $ci = 1 ] || zoned=$((zoned + 1))
  for m in $mails; do [[ $m == *@users.noreply.github.com || $m == noreply@github.com ]] || hit "commit $h has a real e-mail address as its author"; done
done < <(git log --date=format:%z --format=$'%h\t%ad %cd\t%ae %ce' "${revs[@]}")
[ $zoned = 0 ] || hit "$zoned commit(s) show your time zone. For the ones not pushed yet: TZ=UTC git rebase --force-rebase --ignore-date origin/main"
if [ "$(git log --format='%an%n%cn%n%B' "${revs[@]}" | count)" != 0 ]; then
  while read -r h; do [ "$(git log -1 --format='%an%n%cn%n%B' "$h" | count)" = 0 ] || hit "the message or author name of commit $h"; done < <(git rev-list "${revs[@]}")
fi
[ "$(git for-each-ref --format='%(refname) %(taggername) %(contents)' refs/tags | count)" = 0 ] || hit "a tag's name, author or message"
while IFS=$'\t' read -r tag mail zone; do
  [ -z "$mail" ] || [[ $mail == *@users.noreply.github.com* ]] || hit "tag $tag has a real e-mail address"
  [ -z "$zone" ] || [ "$zone" = +0000 ] || [ $ci = 1 ] || hit "tag $tag shows your time zone. Make it again with TZ=UTC"
done < <(git for-each-ref --format=$'%(refname:short)\t%(taggeremail)\t%(taggerdate:format:%z)' refs/tags)

done_ "Nothing was pushed. A later commit does not help: the old versions are published too."
say "No personal information in $(wc -l <<< "$all") file versions and $(git rev-list --count "${revs[@]}") commits."
