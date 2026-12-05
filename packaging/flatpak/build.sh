#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Build a local, committed candidate; never install or change host permissions.
set -euo pipefail

if [[ $# != 1 ]]; then
    echo "Usage: bash packaging/flatpak/build.sh NEW_OUTPUT_DIRECTORY" >&2
    exit 2
fi
root=$(git -C "$(dirname "${BASH_SOURCE[0]}")" rev-parse --show-toplevel)
if [[ -n $(git -C "$root" status --porcelain --untracked-files=normal) ]]; then
    echo "Use a clean checkout of the intended candidate." >&2
    exit 2
fi
commit=$(git -C "$root" rev-parse HEAD)
out=$(realpath -m -- "$1")
case "$out/" in
    "$root/"*) echo "Output must be outside the source checkout." >&2; exit 2 ;;
esac
mkdir -- "$out" # Refuse an existing directory; no destructive cleanup.
mkdir -- "$out/source"
git -C "$root" archive "$commit" | tar -xf - -C "$out/source"
printf '%s\n' "$commit" > "$out/commit.txt"
id=io.github.lehs_dev.rs_notes
cp "$out/source/packaging/flatpak/$id.json" "$out/manifest.json"

# Fetch only locked dependencies in the host preparation stage. Cargo's
# generated replacement configuration and verified vendor tree are copied
# into the SDK build; no runtime network permission or build network access.
(
    cd "$out/source"
    mkdir .cargo
    cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml
    cargo metadata --offline --locked --format-version 1 > "$out/cargo-metadata.json"
)

cd "$out"
flatpak-builder --user --sandbox --repo=repo --default-branch=core-013 build manifest.json
flatpak build-bundle repo "$id.flatpak" "$id" core-013
echo "Candidate: $commit"
echo "Bundle: $out/$id.flatpak"
