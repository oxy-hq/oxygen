#!/usr/bin/env bash
# Runs on the laptop. Copy the private cargo git dependencies (oxy-hq/*) from the laptop's cargo cache to the box.
# Usage: seed-cargo-git.sh <slug>. Needs AWS_PROFILE=oxy-playground and a running lease.
set -euo pipefail
slug=${1:?usage: seed-cargo-git.sh <slug>}
root=$(git rev-parse --show-toplevel)
cd "$root"
cargo_home=${CARGO_HOME:-$HOME/.cargo}

# Lines look like: source = "git+https://github.com/oxy-hq/<repo>[.git]?...#<rev>"
entries=()
while IFS= read -r line; do entries+=("$line"); done < <(
  sed -nE 's#^source = "git\+https://github.com/oxy-hq/([^/?\#"]+)([?\#][^"]*)?\#([0-9a-f]+)"$#\1 \3#p' Cargo.lock |
    sed -E 's#\.git # #' | sort -u
)
[ "${#entries[@]}" -gt 0 ] || { echo "no oxy-hq git sources in Cargo.lock" >&2; exit 1; }

missing=0
dirs=()
for entry in "${entries[@]}"; do
  repo=${entry% *}
  rev=${entry#* }
  # Cargo keeps one bare clone per source URL, so a repository can have several (with and without
  # .git, an old URL). Take the one that holds this revision, not the first one listed.
  found="" clones=0
  for d in "$cargo_home"/git/db/"$repo"-*/; do
    [ -d "$d" ] || continue
    clones=$((clones + 1))
    if git --git-dir="${d%/}" cat-file -e "${rev}^{commit}" 2>/dev/null; then
      found=${d%/}
      break
    fi
  done
  if [ -z "$found" ]; then
    if [ "$clones" = 0 ]; then
      echo "missing bare clone for $repo in $cargo_home/git/db/" >&2
    else
      echo "revision $rev of $repo is in none of the $clones bare clones $cargo_home/git/db/$repo-*" >&2
    fi
    missing=1
    continue
  fi
  if grep -E '^[[:space:]]*url[[:space:]]*=.*@' "$found/config" >/dev/null 2>&1; then
    echo "refusing: $found/config" >&2
    exit 1
  fi
  dirs+=("git/db/$(basename "$found")")
done
if [ "$missing" != 0 ]; then
  echo "Run 'cargo fetch' in this repo on the laptop to populate $cargo_home/git/db, then retry." >&2
  exit 1
fi

tarball=$(mktemp "${TMPDIR:-/tmp}/cargo-git-db.XXXXXX")
trap 'rm -f "$tarball"' EXIT
if tar --no-xattrs -cf /dev/null /dev/null 2>/dev/null; then
  COPYFILE_DISABLE=1 tar --no-xattrs -C "$cargo_home" -czf "$tarball" "${dirs[@]}"
else
  COPYFILE_DISABLE=1 tar -C "$cargo_home" -czf "$tarball" "${dirs[@]}"
fi
echo "seeding ${#dirs[@]} git databases ($(du -h "$tarball" | cut -f1))"
crabbox cp --id "$slug" "$tarball" SANDBOX:/tmp/cargo-git-db.tar.gz
crabbox run --id "$slug" --no-hydrate --no-sync --script scripts/crabbox/install-cargo-git.sh -- /tmp/cargo-git-db.tar.gz
