#!/usr/bin/env bash
# Builds the Windows app and drives it with commands from stdin, without taking focus.
# Usage: JIRST_DIR='C:\some\folder' scripts/drive.sh <<<'screenshot C:\some\file.png'
# Commands: https://docs.rs/gpui-kit (feature "driver"). Without JIRST_DIR it uses the owner's data.
set -euo pipefail
: "${JIRST_DIR:?Set JIRST_DIR to a Windows folder for the test data}"
export JIRST_DIR GPUI_KIT_DRIVER=stdin WSLENV="JIRST_DIR:GPUI_KIT_DRIVER:${WSLENV-}"
exec "$(dirname "$0")/win.sh" run -q -p jirst --features driver -- "$@"
