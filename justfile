set windows-shell := ["cmd.exe", "/D", "/C"]
export RUSTDOCFLAGS := "-D warnings"

default:
    @just --list

run:
    cargo build --locked --bin blitz-server
    cargo run --locked --bin blitz

release:
    cargo build --locked --release --bin blitz --bin blitz-server

dist:
    cargo build --locked --profile dist --bin blitz --bin blitz-server

# Start like a fresh install: deletes settings, saved tabs, plugins, downloads, logs and stored
# keys. Quit Blitz first. Options: --keep-downloads, --dry-run.
[confirm("Reset Blitz to a fresh install? Settings, saved tabs, plugins, downloads, logs and stored keys are deleted.")]
reset *args:
    cargo run --locked -q -p blitz-ui --example reset -- {{args}}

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
