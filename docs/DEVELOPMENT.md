# Development guide

This is the entry point for contributors and coding assistants. Source code
and the current working tree take precedence over documentation.

## Start a new task

1. Read [AGENTS.md](../AGENTS.md). Check the branch, working tree and recent
   commits before editing. Preserve existing uncommitted work.
2. Establish the requested outcome and affected game. Investigation, local
   implementation, branch promotion and release publishing are separate scopes.
3. Read the relevant guide below, then the implementation and its tests.
4. If present, read .local/development/HANDOFF.md for current local work,
   validation, artifacts and unresolved findings. It is private.
5. Reproduce the smallest useful failure. Distinguish a failed condition,
   unavailable data, blocked input and a cast the game did not complete.
6. Validate locally and report evidence and limits. Update the affected docs
   and private handoff so the next chat can continue without conversation history.

Read the relevant sections for the task; loading every guide for each small
change is unnecessary. Old chat claims and old artifacts are not evidence of
the current source or running application.

## Reading map

| Task | Read |
| --- | --- |
| Ownership, threading, scheduling | [Source layout](SOURCE_LAYOUT.md) |
| UI, Rust/Slint integration, tray, window or scaling | [UI architecture](../app-ui/README.md) and the official Slint skill |
| Settings, profiles, migration, persistence | [Profiles](PROFILES.md) |
| Conditions, actions, input, holds | [Custom rules](CUSTOM_RULES.md) |
| Game behavior | [PoE1](POE1_SUPPORT.md) or [PoE2](POE2_SUPPORT.md) support |
| Reproduction, reports, logs, live tests | [Debugging](DEBUGGING.md) |
| Toolchains, checks, packaging, CI, promotion | [Build and release](BUILD_AND_RELEASE.md) |
| Size experiments | [Build-size review](BUILD_SIZE.md) |
| Detailed live-client research | Private .local/development/RESEARCH.md and ENVIRONMENT.md, when present |

The root [README](../README.md) is for app users. Keep implementation details,
diagnostic procedures and development history in the contributor guides.

## Ownership

The Windows executable directly links Slint and the Rust backend. The native
Linux launcher runs it through the selected game's active Proton environment.
There is one authoritative automation loop.

Each game owns its readers, interpretation, bindings, observations and policy.
A similar engine does not establish compatible data layouts. Shared code owns
typed results, configuration, scheduling, comparisons and validated dispatch.
Do not make a PoE1 parser serve PoE2 or the reverse.

UI code renders owned values and forwards edits. It must not parse game data,
authorize input or perform synchronous live reads.

For reader work, prefer validated structure relationships and named definitions
over fixed executable locations or arbitrary numeric identities. Keep access
read-only, bounded and scoped to the current process/player. Reuse existing
discovery owners rather than adding independent repeated searches. The private
research guide explains the established routes and remaining compatibility points.

Public branding is PoE Auto Flask. Existing crate names, configuration
directories and internal executable names retain historical names for
compatibility. Public assets are poe-auto-flask.exe, poe-auto-flask.AppImage
and LICENSES.txt. Avoid an unrelated rename during a fix.

## Code conventions

- Use domain names and descriptive snapshot/result types. Reserve debug names
  for diagnostics.
- Prefer straightforward Rust, small dependencies and justified abstractions.
- Use ordinary child modules for substantial responsibilities. Existing
  platform shims are not a reason to add unrelated path-attribute modules.
- Group imports as standard library, external crates, crate paths and
  parent/sibling paths. Keep imports before production items and visibility narrow.
- Prefer named fields when values cross module boundaries. Compact declarative
  data tables can remain compact; dense logic needs named intermediate steps.
- Preserve error kind and useful context. Use Result for fallible reads and
  Option for valid absence at those boundaries. Evaluator observations use
  None for unavailable data; do not confuse that with a confirmed absence.
  Document caches that distinguish unrequested, failed and successful observations.
- Never turn unread/stale data into zero, false, absent or ready. A verified
  empty observation is different from a failed query.
- Cache immutable discoveries for their owning process/session. Preserve
  invalidation, bounded retries and transient-error backoff.
- Optional work is demand-driven. No enabled consumer means no recurring
  scan, listener or presentation timer for that feature.

## Change a feature end to end

A condition can affect schema, per-game support, validation, observation,
editor controls, collapsed wording, Dry Run and persistence. An action also
affects binding checks, intervals, readiness, final dispatch and hold lifecycle.
Check those boundaries together.

Check both games explicitly and hide unsupported picker entries. Preserve
settings hidden by a detected-skill filter. Use ProfileStore and shared
validators; preserve atomic saves, external-edit conflicts and manual TOML editing.

Use the validated dispatcher for every output. Generic Input bypasses
skill/flask readiness but retains normal safety gates. A successful input
request does not confirm completion of a game cast or animation.

Starting and continuing a hold are different decisions. Preserve exclusive
scheduling, release gates, physical-input ownership, watchdog and duration limit.
See [Custom rules](CUSTOM_RULES.md).

## Tests and validation

Keep short suites in a cfg(test) module at the end. Move suites longer than
roughly 150 lines, or substantial fixture builders, into the module's child
tests.rs. Crate-root tests live in src/tests.rs. Avoid production items after tests.

Use owned data/buffers for reader regressions. Cover observable behavior,
malformed data, stale identity, ambiguity and recovery. Tests must not need a
running game. Keep private access through child tests rather than widening
production APIs for fixtures.

Use the [build guide](BUILD_AND_RELEASE.md) for commands. Native Linux checks
do not exercise the Windows backend. UI edits require compilation and an
inspected render as well as behavioral verification.

Record actual live coverage; one character does not validate every mechanic.
Documentation-only work needs consistency/link checks, not a new app build.
Do not weaken a failed test merely to make local validation or CI pass.

## Performance and size

Preserve lightweight scheduling and the hidden presentation lifecycle.
Reuse observations and process-scoped caches; avoid continuous optional work.

The maintainer assesses final runtime performance externally. Do not insert
routine CPU benchmarking between development steps unless requested. Existing
read-only diagnostic CPU output remains supported.

Size work is separate. Keep safety, artwork, fonts, notices and renderer
support intact unless a measured candidate is approved. Record effective
profiles/features and use separate artifacts. [Historical measurements](BUILD_SIZE.md)
are not approval to apply an experiment.

## Documentation and handoff

Keep one primary home per topic and link to it. Update behavioral contracts
with the code, including known limitations.

Public docs cover the app, architecture, development and builds. Detailed
game-discovery research and captures stay private. Historical release notes
belong under docs/releases, not in the main README. Release consumes the
matching version file directly; include it with the version update.

When a private handoff exists, update branch/worktree status, pending work,
test/build results, artifacts and unresolved findings. Preserve durable
research before cleaning target or temporary directories. Do not depend on
an old PID, a temporary script, a deleted capture or a previous chat.
