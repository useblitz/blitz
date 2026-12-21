set windows-shell := ["cmd.exe", "/D", "/C"]
export RUSTDOCFLAGS := "-D warnings"

default:
    @just --list

# Put the pinned OpenConsole beside the programs built with a profile. Without it, Blitz uses
# the ConPTY built into Windows.
[windows]
conpty profile="debug":
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts\conpty.ps1 target\{{profile}}

[unix]
conpty profile="debug":

run: conpty
    cargo build --locked --bin blitz-server
    cargo run --locked --bin blitz

release: (conpty "release")
    cargo build --locked --release --bin blitz --bin blitz-server

dist: (conpty "dist")
    cargo build --locked --profile dist --bin blitz --bin blitz-server

# Launch Blitz temporarily like a fresh install using an isolated temp profile.
# Leaves existing user settings, data, plugins, downloads, logs and keys untouched.
fresh *args: conpty
    cargo build --locked --bin blitz --bin blitz-server
    cargo run --locked -q -p blitz-ui --example fresh -- {{args}}

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check

lint:
    cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

test:
    cargo test --locked --workspace --all-features

nextest:
    cargo nextest run --locked --workspace --all-features
    cargo test --locked --workspace --all-features --doc

docs:
    cargo doc --locked --workspace --all-features --no-deps

deps:
    cargo deny --locked check -D warnings

check: fmt-check lint test docs deps
