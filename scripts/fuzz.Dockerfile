# The pin moves with rust-version by hand (docs/development.md); the CI fuzz job installs the same two things natively.
# shortcut: rust:1.101.0 is not on Docker Hub yet; switch to FROM rust:1.101.0 and drop the rustup line once the tag exists.
FROM rust:1.100.1
RUN rustup default 1.101.0
RUN rustup target add x86_64-unknown-linux-gnuasan \
 && cargo install cargo-fuzz --version 0.13.2 --locked
