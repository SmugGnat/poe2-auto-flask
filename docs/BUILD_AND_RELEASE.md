# Build, validation and release

Commands run from the repository root unless stated otherwise. See the root
README for the [user-facing build instructions](../README.md#build-from-source).

## Toolchains and targets

Rust 1.100.0 applies to all crates via `rust-toolchain.toml`. Pin Slint
and slint-build together (1.19.0). Keep manifests, three independent lockfiles
and CI aligned. Avoid unrelated dependency or renderer changes.

Backend and UI require `x86_64-pc-windows-msvc`. Native Linux checks cover
the launcher and omit Windows implementations. Ship the `app-ui` executable.

## Formatting

    cargo fmt --all -- --check
    cargo fmt --manifest-path app-ui/Cargo.toml -- --check
    cargo fmt --manifest-path linux-launcher/Cargo.toml -- --check

Omit the final check arguments to apply formatting.

## Windows checks

Requires Windows x64 and Visual Studio C++ build tools.

    cargo clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
    cargo clippy --locked --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc --all-targets -- -D warnings
    cargo test --locked --target x86_64-pc-windows-msvc
    cargo test --locked --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc

Input hook tests need a Windows desktop. Distinguish setup failures from
assertions. Preserve listener configuration requests under contention and
keep callbacks nonblocking.

## Linux checks

    cargo clippy --locked --manifest-path linux-launcher/Cargo.toml --all-targets -- -D warnings
    cargo test --locked --manifest-path linux-launcher/Cargo.toml
    python3 scripts/test-app-run.py

The Python suite verifies desktop/terminal launch routing. These checks do
not replace Windows backend/UI tests.

## Cross-compilation and Proton tests

Use cargo-xwin with a cached Windows SDK on Linux.

    cargo xwin test --locked --target x86_64-pc-windows-msvc --no-run
    cargo xwin test --locked --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc --no-run
    cargo xwin clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
    cargo xwin clippy --locked --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc --all-targets -- -D warnings

Run every test executable printed by successful builds, including separate
library and console suites. Use `proton runinprefix` with a disposable test
prefix and valid Steam client root. Never use the game prefix for tests.
Run suites sequentially with `--test-threads=1` for shared desktop and
Slint state. See private ENVIRONMENT.md for the local runner. Avoid concurrent
cargo-xwin setup against one cache.

## UI verification

Use pinned-version docs. Check a preview, testing-backend render or running
app at default/minimum size and different scales. Inspect popups, hover and
focus. Test callbacks, persistence and lifecycle separately. Keep preview-only
APIs and renderer features out of production.

## Build and package

### Windows

    cargo build --locked --release --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc
    ./scripts/package-windows.ps1

For cross-compilation use `cargo xwin build`. Package the UI binary
`poe2-auto-flask-ui.exe` as `poe-auto-flask.exe`. Collect project, locked
dependency, Slint and Inter licenses. Versioned supplements live in
`packaging/licenses`. Reuse local notices only with unchanged inputs.
Collect fresh notices for releases.

### Linux

    cargo build --locked --release --manifest-path linux-launcher/Cargo.toml
    bash scripts/package-appimage.sh windows-artifact linux-launcher/target/release/poe2-auto-flask-linux-launcher dist/poe-auto-flask.AppImage

The Windows artifact directory contains poe-auto-flask.exe and LICENSES.txt.
Packaging verifies pinned tool checksums. APPIMAGETOOL and APPIMAGE_RUNTIME
can provide already downloaded local tools.

Extract a completed AppImage to a disposable directory and compare
usr/lib/poe2-auto-flask/poe2-auto-flask.exe with the standalone EXE.
Extraction is not application launch.

The shipping Cargo profile belongs to `app-ui`. See [size measurements](BUILD_SIZE.md).

## Local delivery

Keep test builds in a named ignored directory with notices, instructions,
base commit, diff, validation scope and hashes. A test build can keep the
current version. [Quit the previous instance](DEBUGGING.md#triage) first.

## CI and promotion

Build runs on qualifying pushes and PRs to `develop` and `main`. Documentation
alone skips automatic builds. Component filters select relevant jobs.
AppImage packaging needs fresh Windows and launcher artifacts. Manual Build
runs all checks.

Before authorized promotion check remote ancestry and preserve newer work.
Fast-forward when possible. Never force-push. A requested skip-CI marker
applies only to that promotion. Manual Release remains available.

## Versions and release notes

The root Cargo package supplies Settings and Windows file/product versions.
Update the three manifests and their own-package lockfile entries together.
Include user-facing additions and fixes in `docs/releases/MAJOR.MINOR.PATCH.md`
without a `v` prefix in the filename.

That file in the selected commit is the sole release body, including reruns.
Preparation rejects missing or blank notes before building. Publishing uses
the contents unchanged.

## Manual Release

The maintainer normally dispatches [Release](../.github/workflows/release.yml)
with `MAJOR.MINOR.PATCH`. Pushing a version tag also triggers publishing.

1. A new manual release selects current `main`. An existing `vMAJOR.MINOR.PATCH`
   tag selects its original commit, which must be on `main`. Later edits to
   notes on `main` cannot change that commit. Never move a release tag.
2. Verify all three versions and [release notes](#versions-and-release-notes).
   Run Windows and Linux checks, builds and packaging.
3. The publish job creates the tag if needed and publishes `poe-auto-flask.exe`,
   `poe-auto-flask.AppImage` and `LICENSES.txt`.
