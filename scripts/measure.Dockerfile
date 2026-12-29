# The pin moves with rust-version by hand (docs/development.md); its trixie python3 is the 3.13 that tools/parity needs.
FROM rust:1.101.0
# This uv version is also pinned in scripts/fixtures.sh, fixtures.ps1, oracle.sh and oracle.ps1: bump all together.
COPY --from=ghcr.io/astral-sh/uv:0.11.14 /uv /uvx /usr/local/bin/
RUN apt-get update && apt-get install -y --no-install-recommends python3 valgrind && rm -rf /var/lib/apt/lists/*
