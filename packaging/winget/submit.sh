#!/bin/sh
# Offers a filled package version (packaging/windows-packages.sh) to microsoft/winget-pkgs in a pull request from the
# fork of the GitHub account gh is signed in as (GH_TOKEN: a token that can fork and open pull requests on public
# repositories). One package per pull request, as winget-pkgs asks:
#   packaging/winget/submit.sh OUT/winget/BorodutchLabs.Plaintext.CLI
# Moderators take the oldest open pull requests first, and a new package waits weeks for them, longer than our releases
# are apart. So while our oldest one for the package is open, each release goes into it (new files, title and text), it
# keeps its place in the queue, and any others of ours for the package are closed. Its branch keeps the name of the
# version it was opened with.
# The commit goes on top of the fork's own master, which is never synced: winget-pkgs' newer commits change its
# .github/workflows, and GitHub refuses a branch that brings those in without the token's `workflow` scope (a 404 when
# creating the ref). The pull request still shows only these files. A re-run does nothing once the version is merged;
# before that it points the branch at a fresh commit of these files if they changed (each push restarts winget-pkgs'
# validation), and leaves everything alone if one of our open pull requests has a newer version.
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
owner=${fork%%/*}
# our open pull requests for this package, oldest first: number, version
prs=$(gh api --paginate "repos/$up/issues?creator=$owner&state=open&sort=created&direction=asc&per_page=100" --jq ".[]
  | select(.pull_request and (.title | startswith(\"New version: $id version \"))) | [.number, (.title | sub(\".* \"; \"\"))] | @tsv")
pr=$(printf '%s\n' "$prs" | head -n 1 | cut -f1)
offered=$(printf '%s\n' "$prs" | cut -f2 | sort -V | tail -n 1) # the newest of them
branch=$id-$version
if [ -n "$pr" ]; then
  if [ "$(printf '%s\n' "$offered" "$version" | sort -V | tail -n 1)" != "$version" ]; then
    echo "$id $offered is in an open pull request already, newer than $version"; exit 0
  fi
  branch=$(gh api "repos/$up/pulls/$pr" --jq .head.ref)
fi
base=$(gh api "repos/$fork/git/ref/heads/master" --jq .object.sha)
base_tree=$(gh api "repos/$fork/git/commits/$base" --jq .tree.sha)
tree=$(for f in "$dir"/*.yaml; do
  jq -n --arg p "$path/$(basename "$f")" --rawfile c "$f" '{path: $p, mode: "100644", type: "blob", content: $c}'
done | jq -s --arg b "$base_tree" '{base_tree: $b, tree: .}' | gh api "repos/$fork/git/trees" --input - --jq .sha)
commit=$(gh api "repos/$fork/git/commits" -f message="New version: $id version $version" -f tree="$tree" \
  -f "parents[]=$base" --jq .sha)
title="New version: $id version $version"
body="$id $version: the manifests that packaging/winget in https://github.com/backmeupplz/plaintext fills for each release."
[ -z "$pr" ] || gh api -X PATCH "repos/$up/pulls/$pr" -f title="$title" -f body="$body" >/dev/null
if head=$(gh api "repos/$fork/git/ref/heads/$branch" --jq .object.sha 2>/dev/null); then
  [ "$(gh api "repos/$fork/git/commits/$head" --jq .tree.sha)" = "$tree" ] ||
    gh api -X PATCH "repos/$fork/git/refs/heads/$branch" -f sha="$commit" -F force=true >/dev/null
else
  gh api "repos/$fork/git/refs" -f ref="refs/heads/$branch" -f sha="$commit" >/dev/null
fi
[ -n "$pr" ] || pr=$(gh api "repos/$up/pulls" -f title="$title" -f head="$owner:$branch" -f base=master \
  -f body="$body" --jq .number)
echo "https://github.com/$up/pull/$pr"
for old in $(printf '%s\n' "$prs" | tail -n +2 | cut -f1); do
  gh api "repos/$up/issues/$old/comments" -f body="Superseded by #$pr, which has $version now." >/dev/null
  gh api -X PATCH "repos/$up/pulls/$old" -f state=closed >/dev/null
  echo "closed #$old"
done
