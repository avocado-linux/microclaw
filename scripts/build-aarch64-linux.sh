#!/usr/bin/env bash
# Build microclaw for aarch64-linux-gnu from a macOS host (or any host with
# Docker + an arm64 architecture). Runs cargo + npm inside a `rust:1.93-bookworm`
# container; no cross-compile — the host is arm64 macOS, the container is
# arm64 linux, so it's a native build under emulation-free conditions.
#
# Artifact lands at: target-aarch64-linux/release/microclaw
#
# First build pulls the rust image (~1 GB) and the cargo registry (~few hundred
# MB) into named docker volumes; subsequent builds are ~30 s incremental.
#
# scp the resulting binary into a running avocado VM with:
#   SSH_PORT=$(cat ~/.avocado/vm/ssh-port)
#   scp -i ~/.avocado/vm/ssh-key -P "$SSH_PORT" \
#       target-aarch64-linux/release/microclaw \
#       root@127.0.0.1:/usr/bin/microclaw
#   ssh -i ~/.avocado/vm/ssh-key -p "$SSH_PORT" root@127.0.0.1 systemctl restart microclaw

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# Persist cargo registry + target/ across runs.
docker volume create microclaw-cargo-registry >/dev/null
docker volume create microclaw-cargo-target   >/dev/null

# The host-side target dir is overlaid by the docker volume so we don't have to
# rebuild from scratch every container run. The aarch64-tagged subdir keeps the
# container's artifacts out of the host's macOS-targeted cargo cache.
HOST_TARGET="$REPO_ROOT/target-aarch64-linux"
mkdir -p "$HOST_TARGET"

docker run --rm \
  -v "$REPO_ROOT":/work \
  -v microclaw-cargo-registry:/usr/local/cargo/registry \
  -v microclaw-cargo-target:/work/target \
  -w /work \
  rust:1.93-bookworm \
  bash -c '
    set -euo pipefail

    # First-run system deps. apt-get update is cheap once cached; the install
    # is a no-op on subsequent runs.
    apt-get update -qq
    apt-get install -y --no-install-recommends \
      libssl-dev pkg-config curl ca-certificates >/dev/null 2>&1

    # microclaw v0.1.58 wants node >=20 (vite 6 chokes on 18). nodesource
    # ships debian packages.
    if ! command -v node >/dev/null 2>&1 || ! node --version | grep -q "^v20\\."; then
      curl -fsSL https://deb.nodesource.com/setup_20.x | bash - >/dev/null 2>&1
      apt-get install -y --no-install-recommends nodejs >/dev/null 2>&1
    fi

    # Build the web UI once, then the rust binary. We let the cargo build.rs
    # re-run the web build on stale source; the MICROCLAW_SKIP_WEB_BUILD flag
    # is only useful when web/dist is up to date (saves the npm cold start).
    cargo build --release --bin microclaw
  '

# Copy the binary out of the docker volume to a host-visible path.
docker run --rm \
  -v microclaw-cargo-target:/work/target \
  -v "$HOST_TARGET":/out \
  rust:1.93-bookworm \
  cp /work/target/release/microclaw /out/microclaw

# Mirror the expected layout so callers don't need to know about the volume.
mkdir -p "$HOST_TARGET/release"
cp "$HOST_TARGET/microclaw" "$HOST_TARGET/release/microclaw"

echo
echo "Built: $HOST_TARGET/release/microclaw"
ls -la "$HOST_TARGET/release/microclaw"
