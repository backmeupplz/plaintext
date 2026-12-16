#!/bin/sh
# Opens the pull request that adds a filled package version (packaging/windows-packages.sh) to microsoft/winget-pkgs,
# from the fork of the GitHub account gh is signed in as (GH_TOKEN: a token that can fork and open pull requests on
# public repositories). One package per pull request, as winget-pkgs asks:
#   packaging/winget/submit.sh OUT/winget/BorodutchLabs.Plaintext.CLI
# The commit goes on top of winget-pkgs' own master, so the fork never needs syncing. A re-run does nothing once the
# version is merged; before that it points the branch at a fresh commit of these files and reuses an open pull request.
set -eu
dir=$1
id=$(basename "$dir")
version=$(sed -n 's/^PackageVersion: //p' "$dir/$id.yaml")
up=microsoft/winget-pkgs
path=manifests/$(printf %s "$id" | cut -c1 | tr '[:upper:]' '[:lower:]')/$(printf %s "$id" | tr . /)/$version
if gh api "repos/$up/contents/$path" >/dev/null 2>&1; then
  # a version never changes there: a rebuilt zip (a whole-workflow re-run) would fail every install, so say so
  manifest=$(gh api -H 'Accept: application/vnd.github.raw' "repos/$up/contents/$path/$id.installer.yaml")
  theirs=$(printf '%s\n' "$manifest" | tr -d '\r' | sed -n 's/^ *InstallerSha256: //p')
  ours=$(sed -n 's/^ *InstallerSha256: //p' "$dir/$id.installer.yaml")
  printf '%s\n' "$theirs" | grep -qix "$ours" || { echo "$id $version is in $up with sums $theirs, not this release's $ours" >&2; exit 1; }
  echo "$id $version is in $up already"; exit 0
fi
fork=$(gh api -X POST "repos/$up/forks" --jq .full_name) # an existing fork comes back as it is
for i in $(seq 30); do # a new fork takes a moment
  gh api "repos/$fork/git/ref/heads/master" >/dev/null 2>&1 && break
  [ "$i" -lt 30 ] || { echo "the fork $fork isn't ready" >&2; exit 1; }
  sleep 10
done
base=$(gh api "repos/$up/git/ref/heads/master" --jq .object.sha)
base_tree=$(gh api "repos/$up/git/commits/$base" --jq .tree.sha)
tree=$(for f in "$dir"/*.yaml; do
  jq -n --arg p "$path/$(basename "$f")" --rawfile c "$f" '{path: $p, mode: "100644", type: "blob", content: $c}'
done | jq -s --arg b "$base_tree" '{base_tree: $b, tree: .}' | gh api "repos/$fork/git/trees" --input - --jq .sha)
commit=$(gh api "repos/$fork/git/commits" -f message="New version: $id version $version" -f tree="$tree" \
  -f "parents[]=$base" --jq .sha)
branch=$id-$version
if gh api "repos/$fork/git/ref/heads/$branch" >/dev/null 2>&1; then
  gh api -X PATCH "repos/$fork/git/refs/heads/$branch" -f sha="$commit" -F force=true >/dev/null
else
  gh api "repos/$fork/git/refs" -f ref="refs/heads/$branch" -f sha="$commit" >/dev/null
fi
owner=${fork%%/*}
pr=$(gh api "repos/$up/pulls?head=$owner:$branch&state=open" --jq '.[0].html_url // empty')
[ -n "$pr" ] || pr=$(gh api "repos/$up/pulls" -f title="New version: $id version $version" -f head="$owner:$branch" \
  -f base=master -f body="$id $version: the manifests that packaging/winget in https://github.com/backmeupplz/plaintext fills for each release." --jq .html_url)
echo "$pr"
