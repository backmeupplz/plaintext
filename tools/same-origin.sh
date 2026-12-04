#!/bin/sh
# Nothing on getplaintext.org loads from another origin (DESIGN "The web app"):
# the web app's storage is readable by every page on the origin, so one script,
# stylesheet or frame from elsewhere on any page there could reach it. Fails on
# any cross-origin load under docs/ (links to other sites are fine), tags split
# across lines included. Every page also needs a CSP <meta> at the top of
# <head> whose scripts may only come from the origin (or match a hash):
# Cloudflare can add scripts in transit (its Web Analytics beacon did), and
# only the page's own CSP stops them.
set -u
cd "$(dirname "$0")/../docs" || exit 1
bad=$(find . -type f \( -name '*.html' -o -name '*.htm' -o -name '*.css' -o -name '*.js' -o -name '*.mjs' -o -name '*.svg' \) -exec perl -0777 -ne '
  my $away = qr{\s*=\s*["\x27]?\s*(?:https?:)?//}i;
  my @hits;
  # Anything that loads: src, data, poster, srcset (any entry), and href on <base>, <image> and <use>.
  push @hits, [$-[0], $&] while /<(?:script|img|iframe|frame|embed|object|source|video|audio|track|input)\b[^>]*?\b(?:src|data|poster)$away[^"\x27\s>]*/gis;
  push @hits, [$-[0], $&] while /<(?:img|source)\b[^>]*?\bsrcset\s*=\s*["\x27][^"\x27]*\/\//gis;
  push @hits, [$-[0], $&] while /<(?:base|image|use)\b[^>]*?\b(?:xlink:)?href$away[^"\x27\s>]*/gis;
  # <link> loads too, unless it only names a page (rel exactly canonical or alternate).
  while (/<link\b[^>]*>/gis) { my ($at, $t) = ($-[0], $&); push @hits, [$at, $t] if $t =~ /\bhref$away/i && $t !~ /\brel\s*=\s*(["\x27]?)(?:canonical|alternate)\1(?=[\s>\/])/i }
  push @hits, [$-[0], $&] while /url\(\s*["\x27]?\s*(?:https?:)?\/\/[^)]*\)|\@import\b[^;]*/gi;
  push @hits, [$-[0], $&] while /(?:\bfrom|\bimport\s*\(?|importScripts\s*\()\s*["\x27`]\s*(?:https?:)?\/\/[^"\x27`]*/g;
  if ($ARGV =~ /\.html?$/) {
    # Only <meta> and <title> may come before it in the first <head>: a script above it runs unchecked.
    (my $doc = $_) =~ s/<!--.*?-->//gs;
    my ($csp) = $doc =~ /\A(?:(?!<head\b).)*<head\b[^>]*>(?:\s*<meta\b[^>]*>|\s*<title>[^<]*<\/title>)*?\s*<meta\s+http-equiv\s*=\s*["\x27]?Content-Security-Policy["\x27]?\s+content\s*=\s*"([^"]*)"/is;
    my %d;
    /^\s*(\S+)\s*(.*?)\s*$/s and $d{lc $1} //= $2 for split /;/, $csp // "";
    $d{"script-src"} //= $d{"default-src"} // "*";
    if (!defined $csp) { push @hits, [0, "no Content-Security-Policy <meta> at the top of <head>"] }
    else { for my $k (grep { defined $d{$_} } qw(script-src script-src-elem script-src-attr)) { push @hits, [0, "CSP lets scripts come from elsewhere: $k $d{$k}"] if grep { !/^\x27(?:self|none|wasm-unsafe-eval|sha(?:256|384|512)-[A-Za-z0-9+\/=]+)\x27$/ } split " ", $d{$k} } }
  }
  my $src = $_;
  for my $h (sort { $a->[0] <=> $b->[0] } @hits) { (my $what = $h->[1]) =~ s/\s+/ /g; printf "%s:%d: %s\n", $ARGV, 1 + (substr($src, 0, $h->[0]) =~ tr/\n//), $what }
' {} +)
[ -z "$bad" ] && exit 0
echo "Everything on getplaintext.org loads from getplaintext.org itself (DESIGN \"The web app\"). Found:"
echo "$bad"
exit 1
