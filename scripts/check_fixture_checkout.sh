#!/bin/sh
set -eu

cd "$(git rev-parse --show-toplevel)"
fixtures=crates/eikogram-postscript-core/tests/fixtures
checkout=$(mktemp -d)
trap 'rm -rf "$checkout"' EXIT

# Compare the same index with and without autocrlf enabled.
for autocrlf in false true; do
  git ls-files -z -- "$fixtures" |
    git -c core.autocrlf="$autocrlf" checkout-index -z --stdin --prefix="$checkout/$autocrlf/"
done
diff -qr "$checkout/false/$fixtures" "$checkout/true/$fixtures"
