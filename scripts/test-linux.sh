#!/usr/bin/env bash
# Build and test phonestra-core + phonestra-cli on Linux, from this Mac, in a container (D-014).
#
#   scripts/test-linux.sh           # cargo clippy + test in a Linux container
#   scripts/test-linux.sh --device  # also run phonestra-cli against the phone attached to the Mac
#
# Needs Docker via colima (`colima start`). The container is aarch64 Linux (native on Apple
# Silicon). USB can't be passed into colima's VM, so for --device the container's adb client talks
# to the **Mac's** adb server (ADB_SERVER_SOCKET). Inside a Lima VM, the Mac's localhost is
# reachable as 192.168.5.2. The session uses the forward tunnel: `adb forward` opens the port on
# the Mac, and the CLI connects to it through the same address (--tunnel-host).
#
# The Mac's adb server only listens on 127.0.0.1; Lima's user-mode network forwards 192.168.5.2
# to it. Both adb builds must speak the same server protocol ("Android Debug Bridge version
# 1.0.41"), or the container's client would ask the Mac's server to restart. The script checks
# that first.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE="rust:1-bookworm"
HOST_FROM_VM="${PHONESTRA_HOST_FROM_VM:-192.168.5.2}"
DEVICE=0; [ "${1:-}" = --device ] && DEVICE=1

command -v docker >/dev/null || { echo "docker CLI not found (brew install docker colima)"; exit 1; }
docker info >/dev/null 2>&1 || { echo "Docker is not running: colima start"; exit 1; }

run() {
  # Separate target dir (named volume) so Linux and macOS builds never mix; cargo registry cached.
  docker run --rm --network host \
    -v "$ROOT:/src" -w /src \
    -v phonestra-linux-target:/target -e CARGO_TARGET_DIR=/target \
    -v phonestra-cargo-registry:/usr/local/cargo/registry \
    "$IMAGE" bash -euo pipefail -c "$1"
}

echo "==> Linux: clippy + tests"
run 'uname -m; rustc --version; rustup component add clippy >/dev/null 2>&1;
     cargo clippy --workspace --exclude phonestra-gtk --all-targets -- -D warnings && cargo test --workspace --exclude phonestra-gtk'

[ "$DEVICE" = 1 ] || exit 0

mac_adb="$(adb version | sed -n 1p)"
echo "==> Linux: phonestra-cli against the Mac's adb server ($mac_adb)"
run "apt-get update -qq >/dev/null && apt-get install -y -qq adb >/dev/null
     linux_adb=\$(adb version | sed -n 1p)
     echo \"container: \$linux_adb\"
     [ \"\$linux_adb\" = '$mac_adb' ] || { echo 'adb protocol versions differ; refusing to talk to the Mac adb server'; exit 1; }
     export ADB_SERVER_SOCKET=tcp:$HOST_FROM_VM:5037
     cargo build -q -p phonestra-cli
     /target/debug/phonestra-cli devices
     /target/debug/phonestra-cli stream --seconds 6 --tunnel forward --tunnel-host $HOST_FROM_VM \
        --launch phonestra.spike/.AnimActivity --out /target/linux-stream.h265
     ls -l /target/linux-stream.h265"
