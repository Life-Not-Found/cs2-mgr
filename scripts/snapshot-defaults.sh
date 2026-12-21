#!/usr/bin/env bash
# Makes the gamemodes of a running manager the ones new installs start with (the settings
# we ship): writes crates/daemon/defaults/gamemodes.json from GET /api/presets, without dates and with settings the
# catalog no longer knows left out. Then: cargo test (checks every gamemode in it) and commit.
#   scripts/snapshot-defaults.sh [manager url]      default http://127.0.0.1:7878 (CS2M_TOKEN if the manager has one)
set -euo pipefail
url=${1:-http://127.0.0.1:7878}
out="$(dirname "$0")/../crates/daemon/defaults/gamemodes.json"
auth=()
[ -n "${CS2M_TOKEN:-}" ] && auth=(-H "Authorization: Bearer $CS2M_TOKEN")
curl -fsS "${auth[@]}" "$url/api/presets" \
  | jq '[.presets[] | del(.created, .lastUsed) | .overrides |= with_entries(select(.key != "cs2m_cmd_route"))]' > "$out.tmp"
mv "$out.tmp" "$out"
echo "wrote $out: $(jq -r 'map(.name) | join(", ")' "$out")"
