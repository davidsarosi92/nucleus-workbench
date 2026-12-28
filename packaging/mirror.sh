#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only

# A release's files copied to where the app and install.sh look first, an
# S3-compatible bucket (DigitalOcean Spaces, by the release workflow):
#
#   releases/<tag>/…           the release's files; never changed again
#   latest/…                   the newest release's (none with a suffix, as
#                              v1.0.0-rc.1), the older ones' removed; the
#                              packages by a name without the version too,
#                              which a website can always link to
#   install.sh, install.ps1    the newest release's
#
#   bash packaging/mirror.sh <dist dir> <bucket> <endpoint URL> <tag>
#
# With the aws command, its credentials in AWS_ACCESS_KEY_ID and
# AWS_SECRET_ACCESS_KEY.
set -euo pipefail

dist=$1 bucket=$2 endpoint=$3 tag=$4
# Spaces ignores the region; the command wants one.
export AWS_DEFAULT_REGION=${AWS_DEFAULT_REGION:-us-east-1}

s3() {
  local try
  for try in 1 2 3; do
    aws s3 "$@" --endpoint-url "$endpoint" --only-show-errors --no-progress && return 0
    echo "aws s3 $1 failed (try $try of 3)" >&2
    [ "$try" = 3 ] || sleep $((try * 15))
  done
  return 1
}

s3 cp "$dist/" "s3://$bucket/releases/$tag/" --recursive --acl public-read \
  --cache-control "public, max-age=31536000, immutable"
case $tag in *-*) echo "$tag has a suffix: latest/ is kept"; exit 0 ;; esac
latest=$(mktemp -d)
trap 'rm -r "$latest"' EXIT
cp "$dist"/* "$latest/"
v=${tag#v}
for f in "$latest"/nucleus-workbench[-_]"$v"[-_]* "$latest"/workbench-cli-"$v"-*; do
  n=$(basename "$f")
  # nucleus-workbench_0.5.0_amd64.deb: nucleus-workbench_amd64.deb
  n=${n/[-_]$v/}
  cp "$f" "$latest/${n/workbench-1./workbench.}"
done
# update.json last: what it names is there by then.
s3 sync "$latest/" "s3://$bucket/latest/" --delete --exclude update.json --acl public-read \
  --cache-control "public, max-age=300"
# As text, which irm hands to iex as a string.
for f in install.sh install.ps1; do
  s3 cp "$(dirname "$0")/$f" "s3://$bucket/$f" --acl public-read \
    --cache-control "public, max-age=300" --content-type "text/plain; charset=utf-8"
done
s3 cp "$dist/update.json" "s3://$bucket/latest/update.json" --acl public-read \
  --cache-control "public, max-age=300" --content-type application/json
