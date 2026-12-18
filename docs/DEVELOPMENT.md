# Development conventions

[AGENTS.md](../AGENTS.md) maps tasks to guides.

## Rust style

- Prefer simple Rust, small dependencies, descriptive names and narrow visibility.
  Use ordinary child modules. Keep production types free of diagnostic names.
- Group imports before production items in standard library, external, crate
  and parent/sibling order. Use named fields across module boundaries.
  Reserve compact formatting exceptions for data tables.
- Preserve error kinds and context. At reader boundaries use `Result` for
  failure and `Option` for valid absence. The evaluator uses `None` for
  unavailable data. Never manufacture zero, absence or readiness on failure.
- Readers should use validated structures and named definitions. Bound reads
  and retries. Document cache ownership, invalidation and distinctions between
  unrequested, failed and successful observations. Keep optional work on demand.

## Adding a condition or action

1. Define the schema, defaults, supported games, bounds and validation in
   `src/rules.rs`. Preserve older profiles and round-trip inactive settings.
2. Implement observations in the affected game. Connect the shared evaluator
   in `src/rule_runtime.rs`. Check unavailable data and fresh dispatch validation.
3. For actions, cover key conflicts, priority, interval, readiness and cancellation.
   For holds, distinguish start checks from ongoing conditions and safe release.
4. Update editor controls, filtering, summaries, errors and Dry Run together.
   Hide unsupported choices. Retain drafts and settings hidden by filters.
5. Check both games where shared behavior changed. Document visible behavior
   in [Custom rules](CUSTOM_RULES.md) and game-specific limits in the relevant guide.

## Test placement

Keep short unit suites in a final `#[cfg(test)] mod tests`. For roughly 150+
lines or substantial fixtures, use a child module such as `skills/tests.rs`
beside the parent `skills.rs`. Crate-root tests use `src/tests.rs`.
Keep private access through child tests. Reserve integration tests for public APIs.

Use owned fixtures independent of a running game. Cover observable outcomes,
invalid input, ambiguity, stale state and recovery. Distinguish read-only
checks from user-tested automation. Report actual coverage and remaining gaps.
The maintainer measures final performance externally. Skip routine CPU benchmarks.

## Documentation

Keep the root README focused on usage, features and source builds. Give each
behavior one primary guide and link to specific sections elsewhere. For
docs-only edits check links, examples, privacy and `git diff --check`.
The maintainer's optional `.local/development/check_docs.py` covers these checks.
Keep handoffs brief. Record pending work, evidence locations and next steps.
Archive completed investigations privately outside the working summary.
