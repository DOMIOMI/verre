#!/usr/bin/env bash
# Builds the GPUI prototype on Linux and runs its scenarios on a virtual X
# server with Mesa's software Vulkan. Needs a Rust toolchain and, on Ubuntu:
#
#   sudo apt-get install build-essential pkg-config cmake libxkbcommon-dev \
#     libxkbcommon-x11-dev libwayland-dev libvulkan-dev libfontconfig-dev \
#     libfreetype-dev libxcb1-dev libx11-xcb-dev libssl-dev \
#     mesa-vulkan-drivers xvfb xauth imagemagick fonts-noto-cjk
#
# Run from this folder. The build goes to a copy under ~/verre-native-eval so
# that a checkout on a Windows drive stays fast and clean.
set -euo pipefail
source_dir=$(cd "$(dirname "$0")" && pwd)
work=$HOME/verre-native-eval
mkdir -p "$work/gpui" "$work/run"
chmod 700 "$work/run"
rm -rf "$work/common" "$work/gpui/src"
cp -r "$source_dir/common" "$work/common"
cp -r "$source_dir/gpui/src" "$source_dir/gpui/Cargo.toml" "$source_dir/gpui/Cargo.lock" "$work/gpui/"
cd "$work/gpui"
"${CARGO:-$HOME/.cargo/bin/cargo}" build --release
ls -l target/release/verre-eval-gpui

export XDG_RUNTIME_DIR=$work/run DISPLAY=:99
Xvfb :99 -screen 0 1280x900x24 >"$work/xvfb.log" 2>&1 </dev/null &
server=$!
trap 'kill $server 2>/dev/null || true' EXIT
sleep 2
for scenario in idle scroll stream select; do
    echo "== $scenario"
    timeout -s KILL 300 target/release/verre-eval-gpui --scenario "$scenario" --hold 3 \
        >"$work/$scenario.txt" 2>"$work/$scenario.err" </dev/null &
    app=$!
    if [ "$scenario" = idle ]; then
        sleep 2.5
        pid=$(pgrep -f 'release/verre-eval-gpui --scenario idle' | tail -1 || true)
        [ -n "$pid" ] && grep -E '^(VmRSS|Threads)' "/proc/$pid/status"
    fi
    wait "$app" || echo "exit $?"
    cut -c1-700 "$work/$scenario.txt"
done
grep -ihE 'vulkan|llvmpipe|adapter|software' "$work"/*.err | sort -u | head -5 || true
