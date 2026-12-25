#!/usr/bin/env bash
# Looks for personal information in everything a push would publish: every version of every file, commit messages,
# authors, dates and tag names. Git runs it before each push (also from VS Code) and a hit stops the push.
#
#   scripts/check-private.sh --install   once per clone: makes git run it before every push
#   scripts/check-private.sh             check now: this branch and the tags
#   scripts/check-private.sh --ci        in the release workflow: no list of names, no live settings to compare with
#
# The names to look for must not be in this repository themselves: they are in .git/private-words, one Perl regex a line.
set -euo pipefail
export LC_ALL=C
cd "$(git rev-parse --show-toplevel)"
dir=$(git rev-parse --absolute-git-dir)
words=$dir/private-words
say() { printf '%s\n' "$*" >&2; }

if [ "${1:-}" = --install ]; then
  printf '#!/usr/bin/env bash\nexec "$(git rev-parse --show-toplevel)/scripts/check-private.sh" --hook "$@"\n' > "$dir/hooks/pre-push"
  chmod +x "$dir/hooks/pre-push"
  [ -e "$words" ] || say "Now list your names, PC names and paths in $words, one regex a line."
  say "Git checks every push now."
  exit 0
fi

revs=()
case "${1:-}" in
  --hook) while read -r _ sha _ _; do [[ $sha =~ ^0+$ ]] || revs+=("$sha"); done ;;   # all zeros: a ref is deleted
  *) mapfile -t revs < <(git for-each-ref --format='%(objectname)' refs/tags; git rev-parse HEAD) ;;
esac
[ ${#revs[@]} -gt 0 ] || exit 0

# What nobody should publish, whoever it is. Made-up Steam IDs (rows of zeros) and the test address are fine.
find='7656119(?!0000000|8000000|7960265728)\d{10}|\[U:1:(?!12345678\])\d{6,}|(?<![0-9A-Fa-f])[0-9A-F]{32}(?![0-9A-Fa-f])'
find+='|192\.168\.(?!1\.10\b)\d+\.\d+|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_\w{20,}|AKIA[0-9A-Z]{16}|-----BEGIN [A-Z ]*PRIVATE KEY'
find+='|[A-Za-z0-9._%+-]+@(?!users\.noreply\.github\.com|anthropic\.com|example\.)(?:gmail|outlook|hotmail|live|icloud|yahoo|proton|protonmail|gmx|qq|163)\.[a-z]{2,4}\b'
if [ "${1:-}" != --ci ]; then
  if ! grep -q '[^[:space:]]' "$words" 2>/dev/null; then
    say "PUSH STOPPED: $words is missing or empty, so names cannot be checked. One Perl regex a line."
    exit 1
  fi
  while IFS= read -r w; do [ -z "$w" ] || find+="|(?:$w)"; done < "$words"
  for own in "/home/${USER:-$(id -un)}\b" "/Users/${USER:-$(id -un)}\b"; do find+="|$own"; done
  # The token, admins and addresses of the server that runs here.
  live=$(cat "${CS2M_DATA_DIR:-$HOME/.local/share/cs2-manager}"/{server,admins}.json 2>/dev/null | grep -oE '[0-9A-Fa-f]{32}|7656119[0-9]{10}|\b[0-9]{1,3}(\.[0-9]{1,3}){3}\b' | grep -vE '^(127|0)\.' | sort -u || true)
  while IFS= read -r v; do [ -z "$v" ] || find+="|\Q$v\E"; done <<< "$live"
fi
rc=0; grep -qP "$find" < /dev/null 2>/dev/null || rc=$?
[ $rc -le 1 ] || { say "PUSH STOPPED: a line in $words is not a valid regex."; exit 1; }

bad=0
hit() { [ $bad = 1 ] || say "PUSH STOPPED: personal information in what would be published."; bad=1; say "  $*"; }
objects=$(git rev-list --objects "${revs[@]}")
# Pictures are left out: random bytes match short names. Zero bytes go, so that text inside the plugin's DLL is found.
blobs=$(git cat-file --batch-check='%(objecttype) %(objectname) %(rest)' <<< "$objects" | grep '^blob ' | grep -viE '\.(gif|jpe?g|png|webp|ico)$' | cut -d' ' -f2-)
[ -n "$blobs" ] || { say "PUSH STOPPED: nothing to check, something is wrong."; exit 1; }
if cut -d' ' -f1 <<< "$blobs" | git cat-file --batch | tr -d '\0' | grep -aP "$find" > /dev/null; then
  while read -r h f; do
    n=$(git cat-file blob "$h" | tr -d '\0' | grep -acP "$find" || true)
    [ "$n" = 0 ] || hit "$f: $n line(s), first in $(git log --format=%h --reverse --find-object="$h" "${revs[@]}" | sed -n 1p) (git show $h)"
  done <<< "$blobs"
fi
zoned=0
while IFS=$'\t' read -r h zones mails; do
  [ "$zones" = "+0000 +0000" ] || [ "${1:-}" = --ci ] || zoned=$((zoned + 1))
  for m in $mails; do [[ $m == *@users.noreply.github.com || $m == noreply@github.com ]] || hit "commit $h has a real e-mail address as its author"; done
done < <(git log --date=format:%z --format=$'%h\t%ad %cd\t%ae %ce' "${revs[@]}")
[ $zoned = 0 ] || hit "$zoned commit(s) show your time zone. For the ones not pushed yet: TZ=UTC git rebase --force-rebase --ignore-date origin/main"
while read -r h; do
  ! git log -1 --format='%an %cn %B' "$h" | grep -qP "$find" || hit "the message or author name of commit $h"
done < <(git rev-list "${revs[@]}")
! git for-each-ref --format='%(refname) %(contents)' refs/tags | grep -qP "$find" || hit "a tag's name or message"

if [ $bad = 1 ]; then say "Nothing was pushed. A later commit does not help: the old versions are published too."; exit 1; fi
say "No personal information in $(wc -l <<< "$blobs") file versions and $(git rev-list --count "${revs[@]}") commits."
