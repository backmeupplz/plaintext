#!/usr/bin/env bash
# Prints the Homebrew cask of the Mac app (apple/release.sh --direct) for a release from its SHA256SUMS; the release
# workflow writes it to Casks/plaintext.rb in backmeupplz/homebrew-tap:
#   packaging/homebrew/cask.sh 0.1.0 SHA256SUMS > Casks/plaintext.rb
set -euo pipefail
version=$1
sums=$2
dmg=$(awk '$2 == "plaintext-macos.dmg" || $2 == "*plaintext-macos.dmg" { print $1 }' "$sums" | grep .)

cat <<RB
cask "plaintext" do
  version "$version"
  sha256 "$dmg"

  url "https://github.com/backmeupplz/plaintext/releases/download/v#{version}/plaintext-macos.dmg",
      verified: "github.com/backmeupplz/plaintext/"
  name "Plaintext"
  desc "Post-quantum, end-to-end encrypted password manager"
  homepage "https://getplaintext.org/"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on macos: ">= :sonoma"

  app "Plaintext.app"

  zap trash: [
    "~/Library/Application Scripts/com.borodutch.plaintext*",
    "~/Library/Application Scripts/group.com.borodutch.plaintext",
    "~/Library/Containers/com.borodutch.plaintext*",
    "~/Library/Group Containers/ACWP4F58HZ.com.borodutch.plaintext",
    "~/Library/Group Containers/group.com.borodutch.plaintext",
  ]
end
RB
