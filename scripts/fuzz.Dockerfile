# The pin moves with rust-version by hand (docs/development.md); the CI fuzz job installs the same two things natively.
FROM rust:1.101.0
RUN rustup target add x86_64-unknown-linux-gnuasan \
 && cargo install cargo-fuzz --version 0.13.2 --locked
