# Development conventions

These conventions apply to the backend, UI and Linux launcher. Code should be
straightforward Rust, with each game retaining its own readers and policies.

## Modules and naming

- Use domain names for modules and descriptive names for snapshots and results.
  Reserve `debug` for diagnostics; production snapshots must not have debug names.
- Keep game-specific observations and preflight checks inside that game's module.
  Shared infrastructure owns scheduling, configuration and validated dispatch.
- Use child modules when a responsibility or test suite becomes substantial.
  Prefer normal Rust module paths over sibling files loaded with `#[path]`.
- Keep each game's pointer, byte, vector and string helpers consistent locally.
  Similar engine layouts do not justify sharing game-memory interpretations.
- Preserve errors until the presentation boundary. Use `Result` for failed reads
  and `Option` for a valid absence; document multi-state observation caches.
- Cache immutable discoveries. Preserve error kinds, back off transient failures,
  and invalidate discoveries when their owning process/session is replaced.

## Formatting and readability

Run `cargo fmt` for all three manifests. Group imports as standard library,
external crates, crate paths and parent/sibling paths. Keep imports before
production items and use the narrowest useful visibility.

Break dense expressions into named intermediate steps. Formatting alone does
not make positional arrays or long nested calls self-explanatory. Prefer named
fields for domain values that are consumed across module boundaries. Keep
instruction patterns compact and grouped when that improves review; explicit
formatter exceptions should be limited to these data declarations.

## Tests

- Keep short unit suites inline, in a `#[cfg(test)] mod tests` at the end.
- Move suites longer than roughly 150 lines, or substantial fixture builders,
  into `<module>/tests.rs`. Crate-root tests live in `src/tests.rs`.
- Avoid placing production code after test modules. Test-only API helpers may
  remain beside the implementation they support.
- Preserve private access through child unit-test modules. Public integration
  tests are for public interfaces, not a workaround for file organization.
- Exercise observable behavior, malformed inputs, stale identities and recovery.
  Use owned memory buffers for reader tests; tests must not depend on a live game.
- Tests and file moves do not provide meaningful release-size savings.

## Validation and size experiments

Use the checks below and the [source build instructions](../README.md#build-from-source).
Use the official Slint skill for UI work and inspect a render after visual edits.
Keep refactors separate from behavioral fixes and preserve unsaved UI drafts.

Compare size experiments in separate build directories. Record the effective
profile, target, feature set and artifact sizes. The UI manifest controls its
release profile; profiles from path dependencies do not override it. Keep the
normal build's supported features and artwork intact until a measured candidate
has been reviewed and validated. Do not trade away safety checks or failure
recovery for fewer bytes.

See [the build-size review](BUILD_SIZE.md) for measured candidates and the
current delivery's unchanged production settings.

## Local checks

Run these checks from the repository root on Windows with the MSVC C++ build
tools installed. The repository pins the required Rust toolchain.

```text
cargo fmt --all -- --check
cargo fmt --manifest-path app-ui/Cargo.toml -- --check
cargo clippy --locked --target x86_64-pc-windows-msvc --all-targets -- -D warnings
cargo clippy --locked --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc --all-targets -- -D warnings
cargo test --locked --target x86_64-pc-windows-msvc
cargo test --locked --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc
```

On Linux, also check the launcher and desktop launch routing:

```sh
cargo fmt --manifest-path linux-launcher/Cargo.toml -- --check
cargo clippy --locked --manifest-path linux-launcher/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path linux-launcher/Cargo.toml
python3 scripts/test-app-run.py
```

Build and package using the root README. Validate locally before pushing.
The **Build** workflow checks affected components and assembles artifacts on
`develop` and `main`; documentation-only changes do not trigger it.
Promote validated changes from `develop` to `main` after review. Release
publishing is a separate explicit operation using the **Release** workflow.
