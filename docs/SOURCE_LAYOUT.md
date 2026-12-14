# Source layout

Game-specific memory, bindings and decisions belong in `src/poe1/` or
`src/poe2/`. The root `src/` owns cross-game infrastructure and orchestration.
The UI and launcher consume the existing backend; they do not implement
another automation loop or game-memory parser.

## Crates and entry points

| Location | Responsibility |
| --- | --- |
| Root `Cargo.toml`, `src/lib.rs` | Shared backend/configuration library |
| `src/main.rs` | Development console entry point and read-only diagnostics |
| `app-ui/` | Production Windows GUI executable, including backend thread |
| `linux-launcher/` | Native Linux Steam/Proton discovery and app launch |

All three crates inherit `rust-toolchain.toml` and have committed lockfiles.
The shipped Windows executable is built from `app-ui/`, not the root console
binary. The AppImage bundles that same Windows application.

## Shared Rust modules

| Files | Responsibility |
| --- | --- |
| `backend.rs`, `launch.rs`, `game.rs` | Startup, CLI options, explicit/Steam game identity and attach/reconnect |
| `runtime.rs`, `runtime/failure.rs` | Bounded status/command channels, authoritative snapshots and owned read-failure reports |
| `engine.rs`, `action.rs` | Single 100 ms automation lifecycle and validated input dispatch |
| `session.rs`, `game_state.rs`, `area.rs` | Adapter dispatch, per-tick common vitals/snapshots and area contract |
| `config.rs`, `profiles.rs`, `file_watch.rs` | Configuration validation, global/profile persistence and file-change checks |
| `bindings.rs`, `input.rs` | Shared INI/key parsing, Windows Documents lookup and input primitives |
| `input/condition.rs`, `input/keys.rs`, `input/monitor.rs` | Shared input-rule schema/names and process-scoped event snapshots |
| `input/monitor/listener.rs` | Demand-driven passive Windows keyboard/mouse notifications on their own message thread |
| `process.rs`, `entity.rs`, `platform.rs` | Windows process reads, named components and platform checks |
| `rules.rs`, `rule_runtime.rs`, `rule_runtime/channel.rs` | Profile rule schema, validation, observation and dispatch scheduling |
| `discovery_cache.rs`, `movement.rs` | Recoverable immutable-discovery caches and continuous-motion timing |
| `enemy_buffs.rs` | Owned effect lists and per-enemy range/rarity/buff matching; game readers retain parsing ownership |
| `telemetry.rs` | Independent presentation-only read session, outside automation |
| `diagnostics.rs` | Read-only diagnostics and failure/CPU reporting |

Windows-only readers/input are gated by `cfg(windows)`. `poe1/shared.rs`
exposes configuration/types to non-Windows builds without compiling memory
readers. See [UI architecture](../app-ui/README.md) for frontend ownership.

## Game-specific modules

Both games use `mod.rs`, `reader.rs`, `adapter.rs`,
`area.rs`, `flasks.rs`, `buffs.rs`, `bindings.rs`, `automation.rs` and `debug.rs`.
These modules have matching responsibilities and game-specific behavior.
Two-slot PoE2 and five-slot PoE1 behavior stay distinct.

PoE1 additionally owns utility/skill configuration, charge-cost/recovery
classification, duplicate rotation, chat, movement, nearby counts, optional
character-name reads and skill readiness. Its `state.rs` caches demand-driven
tick data and one shared pre-dispatch verification. `skill_rules.rs` holds
preset rules and attempt guards. `player_name.rs` owns character names.
`nearby_filters.rs` holds encounter exclusions and temporary-state eligibility
rules used by the nearby census. `nearby/diagnostics.rs` adds opt-in boss
observations and change reports; automation never consumes these observations.

PoE2's additional readers remain separate from PoE1:

| Files in `src/poe2/` | Responsibility |
| --- | --- |
| `skills.rs`, `hotbar.rs` | Live skills, weapon sets, cooldowns, bindings, chat and hotbar usability |
| `requirements.rs`, `combo.rs`, `ammo.rs`, `glory.rs` | Optional skill costs and counters |
| `commands.rs`, `entities.rs` | Linked command readiness, nearby enemies/corpses and owned deployments |
| `buffs.rs`, `stats.rs` | Status effects, source matching and game-specific resource/stack values |
| `movement.rs`, `player_name.rs` | Game-specific movement interpretation and character name |
| `monster_power.rs`, `monster_power/discovery.rs` | Requested Power predictions and cached client rules |
| `observations.rs` | Demand-driven rule observations and action-readiness composition |
| `memory.rs`, `metadata.rs`, `trackers.rs` | Bounded structural reads, cached definitions and per-player tracker selection |

Long unit suites use child paths such as `poe1/decision/tests.rs` and
`poe2/skills/tests.rs`. Short suites stay at the end of their module.
See [development conventions](DEVELOPMENT.md) for the repository-wide policy.

## Runtime boundaries

- The automation engine runs every 100 ms, checks process/configuration once
  per second and bindings every two seconds.
- The common session caches vitals once per decision tick. Game-specific
  adapters own their own validated caches and invalidation.
- Selected actions share one fresh preflight snapshot; focus is still checked
  around each dispatched key. No stale observation authorizes input.
- PoE1 proximity/corpse scans run only on demand, at most once per 750 ms.
  No enabled consumer means no monster scan.
- PoE2 retains its two-slot charge/effect reader and guard. Custom rule
  observations run on demand, with fresh pre-dispatch checks. Optional entity
  and counter readers do no work without an enabled consumer or inspection.
- Immutable discoveries belong to the current process/session. Transient
  discovery errors back off before retrying; unsupported layouts fail closed.
- Visible UI telemetry uses another read-only session at most twice per second.
  Hidden/minimized UI stops presentation polling. It never holds a lock over
  automation reads or sends input.
- Skill holds use one exclusive runtime state and an owned-input watchdog,
  with start readiness separate from continuous condition/safety validation.
  `input/held.rs` owns releases; game-specific metadata classifies channels.
- Input-rule capture has separate backend/editor leases on one passive listener.
  Only referenced inputs are retained; the last lease stops its thread. App-tagged
  output is ignored, and a missed notification invalidates observation state.
- Rule inspections use one independent reader and one replaceable pending
  request. The worker waits when idle and rejects stale UI results.
- Linux process/Steam discovery occurs at launch, outside all automation ticks.

See [PoE1 support](POE1_SUPPORT.md) for game-specific safety and limitations,
[Profiles](PROFILES.md) for persistence and the [root README](../README.md)
for checks, artifacts and the `develop` → `main` release workflow.
