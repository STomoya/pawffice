[windows]
set shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

msrv := "1.89.0"
nightly := "nightly-2026-12-24"

# List the recipes
default:
    @just --list

# Everything a pull request must pass
check: fmt-check lint test msrv deny fuzz-check py-lint py-types py-test

# Format the code
fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all --check

lint:
    cargo clippy --workspace --all-targets --locked -- -D warnings

test:
    cargo test --workspace --locked

# Build with the oldest supported Rust version
msrv:
    cargo +{{ msrv }} check --workspace --locked

deny:
    cargo deny check

advisories:
    cargo deny check advisories

# Check that the fuzz targets still compile
fuzz-check:
    cargo +{{ nightly }} check --manifest-path fuzz/Cargo.toml --locked

# Fuzz one target, for example: just fuzz drawing_xml 600
fuzz target seconds="60":
    cargo +{{ nightly }} fuzz run {{ target }} -- -max_total_time={{ seconds }} -timeout=10

# Format the Python code
py-fmt:
    uv run --locked ruff format

py-lint:
    uv run --locked ruff format --check
    uv run --locked ruff check --no-fix

py-types:
    uv run --locked pyrefly check

# Build the binding and run pytest, for example: just py-test 3.15
py-test python="3.11":
    uv run --locked --python {{ python }} pytest

# Build a wheel for this machine into dist/
wheel:
    uv run --locked --group build maturin build --release --out dist
