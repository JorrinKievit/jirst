#!/usr/bin/env bash
# What a fresh Ubuntu needs to build and test Jirst, or with "run" to start it on a screen that isn't there.
set -euo pipefail
sudo apt-get update -qq
case ${1-} in
run) sudo apt-get install -qq -y xvfb mesa-vulkan-drivers libvulkan1 libxkbcommon-x11-0 libwayland-client0 libfontconfig1 >/dev/null ;;
*) sudo apt-get install -qq -y clang mold pkg-config libasound2-dev libfontconfig-dev libwayland-dev libxkbcommon-x11-dev \
  libx11-xcb-dev libxcb1-dev libssl-dev libzstd-dev libvulkan1 mesa-vulkan-drivers fonts-dejavu-core >/dev/null ;;
esac
