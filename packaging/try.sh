#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Dávid Sárosi
# SPDX-License-Identifier: AGPL-3.0-only

# Installs the packages just made as a user would, starts the app each time
# and sees that it stays up. For the release workflow: on a machine of its
# own, as it installs system-wide and removes again.
#
#   bash packaging/try.sh <folder with the packages and SHA256SUMS>
set -euo pipefail

from=$1
here=$(cd "$(dirname "$0")" && pwd)
WORKBENCH_DATA=$(mktemp -d)
export WORKBENCH_DATA

stays() { # what, command…
  local what=$1 pid i
  shift
  "$@" & pid=$!
  for i in $(seq 1 12); do
    sleep 1
    kill -0 $pid 2>/dev/null || { echo "$what: it ended after $i s" >&2; exit 1; }
  done
  # It got as far as making its own store.
  [ -n "$(ls -A "$WORKBENCH_DATA")" ] || { echo "$what: nothing in its data folder" >&2; exit 1; }
  kill $pid
  wait $pid 2>/dev/null || true
  echo "$what: runs"
}

# The command line, out of its archive: a table made, and read again.
speaks() { # its archive
  local at out
  at=$(mktemp -d)
  case $1 in
  # Windows's own tar reads it; Git's shell there has no unzip.
  *.zip) "$SYSTEMROOT/System32/tar.exe" -xf "$(cygpath -w "$1")" -C "$(cygpath -w "$at")" ;;
  *) tar -xzf "$1" -C "$at" ;;
  esac
  (
    cd "$at"
    mkdir db
    echo "CREATE TABLE t (id int PRIMARY KEY); INSERT INTO t VALUES (7);" > t.sql
    cli=$(ls -d workbench-cli-*/workbench-cli*)
    "./$cli" run ./db t.sql
    out=$("./$cli" export ./db "SELECT id FROM t" --no-header | tr -d '\r')
    [ "$out" = 7 ] || { echo "workbench-cli: gave $out" >&2; exit 1; }
  )
  echo "workbench-cli: runs"
}
speaks "$(ls "$from"/workbench-cli-*)"

case $(uname -s) in
Darwin)
  WORKBENCH_DOWNLOAD_URL=$from sh "$here/install.sh"
  stays install.sh "$HOME/Applications/Nucleus Workbench.app/Contents/MacOS/workbench"
  at=$(mktemp -d)
  hdiutil attach -quiet -nobrowse -mountpoint "$at" "$from"/*.dmg
  codesign --verify --deep --strict "$at/Nucleus Workbench.app"
  stays .dmg "$at/Nucleus Workbench.app/Contents/MacOS/workbench"
  hdiutil detach -quiet "$at" ;;
Linux)
  WORKBENCH_DOWNLOAD_URL=$from sh "$here/install.sh"
  stays install.sh xvfb-run -a "$HOME/.local/bin/nucleus-workbench"
  sudo apt-get install -y "$from"/*.deb
  stays .deb xvfb-run -a nucleus-workbench
  sudo apt-get remove -y nucleus-workbench
  [ ! -e /opt/nucleus-workbench ] || { echo ".deb: left something in /opt" >&2; exit 1; }
  rpm -qlp "$from"/*.rpm > "$WORKBENCH_DATA/rpm.txt"
  grep -qx /opt/nucleus-workbench/workbench-update "$WORKBENCH_DATA/rpm.txt" ;;
*)
  WORKBENCH_DATA=$(cygpath -w "$WORKBENCH_DATA")
  WORKBENCH_DOWNLOAD_URL=$(cygpath -w "$from") powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$here/install.ps1")"
  app="$LOCALAPPDATA/Programs/Nucleus Workbench"
  grep -q msi "$app/installed-by"
  [ -e "$app/workbench-update.exe" ]
  stays .msi "$app/workbench.exe"
  # Again over itself, as an update does; then removed.
  WORKBENCH_DOWNLOAD_URL=$(cygpath -w "$from") powershell -NoProfile -ExecutionPolicy Bypass -File "$(cygpath -w "$here/install.ps1")"
  powershell -NoProfile -Command "\$p = Start-Process msiexec -Wait -PassThru -ArgumentList '/x', '$(cygpath -w "$(ls "$from"/*.msi)")', '/quiet', '/norestart'; exit \$p.ExitCode"
  [ ! -e "$app/workbench.exe" ] || { echo ".msi: the app is there after its removal" >&2; exit 1; }
  (cd "$from" && powershell -NoProfile -Command "Expand-Archive -Path (Get-Item nucleus-workbench-*.zip) -DestinationPath zip")
  stays .zip "$from/zip/nucleus-workbench/workbench.exe" ;;
esac
