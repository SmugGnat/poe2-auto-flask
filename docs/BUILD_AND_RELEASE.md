# Build, validation and release

Commands run from the repository root unless stated otherwise. See the root
README for the [user-facing build instructions](../README.md#build-from-source).

## Toolchains and targets

All three crates use Rust 1.100.0 from rust-toolchain.toml, declare the same
minimum compiler and retain independent lockfiles. Slint and slint-build are
both pinned to 1.19.0. Keep manifests, lockfiles and CI aligned.

The backend and UI target x86_64-pc-windows-msvc; the launcher targets native
Linux. The production EXE comes from app-ui, not the root console binary.
Native Linux backend checks do not compile the Windows implementation.

Do not update dependencies, regenerate lockfiles or change renderer features
incidentally.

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

The backend covers decisions, configuration, structural fixtures, input,
holds and dispatch. UI tests exercise actual Slint controls, callbacks,
drafts, validation, persistence, menus and lifecycle.

Input-hook tests need a Windows desktop/input environment. Diagnose setup
failures separately from assertions. Listener startup retains configuration
requests under contention while callbacks remain nonblocking; do not restore
the behavior of dropping setup requests or skip the test to hide a startup failure.

## Linux checks

    cargo clippy --locked --manifest-path linux-launcher/Cargo.toml --all-targets -- -D warnings
    cargo test --locked --manifest-path linux-launcher/Cargo.toml
    python3 scripts/test-app-run.py

The Python suite verifies desktop/terminal launch routing. These checks do
not replace Windows backend/UI tests.

## Cross-compilation and Proton tests

On Linux with cargo-xwin and a cached Windows SDK:

    cargo xwin test --locked --target x86_64-pc-windows-msvc --no-run
    cargo xwin test --locked --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc --no-run
    cargo xwin clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
    cargo xwin clippy --locked --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc --all-targets -- -D warnings

Run the executable paths printed by successful test builds. Inspect all
outputs: the library and console binary can produce separate test executables.
Do not guess a previous hashed path or use stale output after a failed build.

Run tests via Proton runinprefix in a dedicated disposable compatdata
directory, with a valid Steam client root. Run backend and UI sequentially
with --test-threads=1 because desktop/focus and Slint test state are shared.
Never use the live game's prefix for unit tests. Private ENVIRONMENT.md has
the maintainer's runner recipe.

A sandbox denial refreshing cross-compiler cache files is a tool setup issue,
not an app compiler failure. Use authorized cache/access mechanisms rather
than altering app code. Avoid concurrent cargo-xwin setup against one cache.

## UI verification

Use the official Slint skill and the pinned-version docs. Compile UI changes
and inspect a render, using preview/check tools where available or a temporary
testing-backend render/running app otherwise. Existing UI tests demonstrate
platform initialization and control interaction.

Check default/minimum size, scaling, popup placement and hover/focus states.
A render verifies appearance; callbacks, persistence and lifecycle need
behavioral checks. Preview-only APIs and renderer features must not enter
the shipped feature set.

## Build and package

Windows:

    cargo build --locked --release --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc
    ./scripts/package-windows.ps1

Use cargo xwin build for cross-compilation. The internal output is
app-ui/target/x86_64-pc-windows-msvc/release/poe2-auto-flask-ui.exe;
packaging names the public file poe-auto-flask.exe.

Windows packaging collects project, exact registry dependency, Slint and
font licenses. Missing upstream texts have version-specific supplements in
packaging/licenses. Never substitute a short dependency list for full notices.
Reuse notices locally only when the locked dependencies and license inputs
are demonstrably unchanged. Official releases collect them afresh.

Linux:

    cargo build --locked --release --manifest-path linux-launcher/Cargo.toml
    bash scripts/package-appimage.sh windows-artifact linux-launcher/target/release/poe2-auto-flask-linux-launcher dist/poe-auto-flask.AppImage

The Windows artifact directory contains poe-auto-flask.exe and LICENSES.txt.
Packaging verifies pinned tool checksums. APPIMAGETOOL and APPIMAGE_RUNTIME
can provide already downloaded local tools.

Extract a completed AppImage to a disposable directory and compare
usr/lib/poe2-auto-flask/poe2-auto-flask.exe with the standalone EXE.
Extraction is not application launch.

The owning manifest controls a release profile; dependency profiles do not
override app-ui. Production retains thin LTO, one codegen unit, panic abort,
stripped symbols and software plus optional FemtoVG rendering.

## Local delivery

Use a named ignored artifact directory containing the EXE/AppImage, notices,
instructions and validation record. Record base commit, pending patch, tests,
game/live coverage and hashes.

Fully Quit the previous app before testing a replacement. Closing to tray
retains it; a second instance for the same config root restores the first.
A rebuilt file is not proof that its code loaded. Startup disables automation.

A local patch can retain the package version. Label it as a test build rather
than inventing a release version or tag.

## CI and promotion

Build handles pushes/PRs to develop/main and manual dispatch. Its path filters
and component detection exclude documentation extensions. Documentation-only
changes do not start automatic builds. Code/toolchain/packaging select affected
jobs; AppImage packaging needs fresh Windows and launcher artifacts.
Manual Build dispatch runs all checks.

Only Build and Release are current; the old separate UI workflows are gone.
A locally validated commit may use a skip-CI marker when the maintainer asks.
That does not suppress an explicitly dispatched Release. Do not carry a
skip decision over to unrelated tasks automatically.

Develop is the working branch. Inspect remote state and ancestry before an
authorized promotion so newer work is preserved. Never force-push, rewrite
release history or switch branches incidentally. When authorized, one
validated commit can fast-forward both develop and main.

## Versions and release notes

The root Cargo package supplies Settings and Windows file/product versions.
For a requested release version, align all three manifests and own-package
entries in all three lockfiles. Compiler requirements are separate.

User-facing notes live in `docs/releases/MAJOR.MINOR.PATCH.md`, without a `v`
in the filename. Add the requested version's notes in the same commit as the
version update, before promotion to main. Describe visible additions and fixes;
keep implementation details out. Do not restore a README changelog.

## Manual Release

Publishing is separate from local builds and branch pushes. The maintainer
normally dispatches Release with MAJOR.MINOR.PATCH. Do not dispatch it or
create/move tags without explicit authorization.

Current release.yml behavior:

1. A new manual release uses current main and verifies all three versions.
2. An existing version tag selects its tagged commit after verifying main
   ancestry. Reusing a version does not rebuild a newer main under that tag.
3. Windows and Linux checks/builds run, then packaging.
4. The publish job creates the new tag when needed and publishes the EXE,
   AppImage and LICENSES.txt.
5. A pushed version tag also triggers Release; it is not a branch-promotion shortcut.

Release notes come exclusively from the matching version file in
`docs/releases/` at the selected release commit. Preparation rejects a missing,
empty or whitespace-only file before builds start. Publishing copies its
contents unchanged into the GitHub release body, for new releases and reruns.
There is no PR-description, README, generated-note or initial-release fallback.

An existing tag must already contain its notes file. Adding notes to a newer
main commit does not change that tag's source. Do not move the tag to work
around this; use the explicitly agreed release/version procedure.
