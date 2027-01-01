#!/usr/bin/env bash
set -euo pipefail

[[ "$GITHUB_REF" == refs/heads/main && "$GITHUB_RUN_ATTEMPT" == 1 ]]
printf '%s' "$MANIFEST" > manifest.json
printf '%s' "$SIGNATURE" | base64 -d > manifest.sig
openssl pkeyutl -verify -rawin -pubin -inkey .github/pages-ed25519.pub \
    -in manifest.json -sigfile manifest.sig

version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
jq -e --arg repo "$GITHUB_REPOSITORY" --arg sha "$GITHUB_SHA" --arg version "$version" '
    .destination == ($repo + ":github-pages") and .library == $sha and .version == $version
    and (.site | test("^[a-f0-9]{40}$")) and (.asset | test("^[0-9]+$"))
    and (.sha256 | test("^[a-f0-9]{64}$"))
' manifest.json > /dev/null
asset=$(jq -r .asset manifest.json)
hash=$(jq -r .sha256 manifest.json)
url="repos/$GITHUB_REPOSITORY/releases/assets/$asset"
gh api "$url" -H 'Accept: application/octet-stream' > artifact.tar
echo "$hash  artifact.tar" | sha256sum --check
# Asset IDs are unique. Consume this one before deployment so the signature cannot be replayed.
gh api --method DELETE "$url"
