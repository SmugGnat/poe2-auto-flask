# Source layout

## Entry points

| Path | Role |
| --- | --- |
| `src/lib.rs` | Rust backend and shared configuration. Windows readers and input use `cfg(windows)`. |
| `src/main.rs` | Development console, including [diagnostics](DEBUGGING.md#console-tools) |
| `app-ui/` | Shipped Windows executable. See [UI files](../app-ui/README.md#source-files). |
| `linux-launcher/src/main.rs` | Steam discovery and Proton launch |

## Shared backend

Paths below are relative to `src/`.

| Files | Responsibility |
| --- | --- |
| `backend.rs`, `launch.rs`, `game.rs` | CLI, game selection, attach and reconnect |
| `engine.rs`, `action.rs` | Automation loop and validated dispatch |
| `recovery.rs` | Life and Mana settling, thresholds, reaction delays, repeat intervals and Critical Life |
| `session.rs`, `game_state.rs`, `area.rs` | Adapter selection, tick snapshot, vitals and area contracts |
| `runtime.rs`, `runtime/failure.rs` | Commands, status and failure context |
| `telemetry.rs`, `diagnostics.rs` | Independent sidebar reads and console reports |
| `config.rs`, `profiles.rs`, `file_watch.rs` | Validation, storage and external edits |
| `bindings.rs`, `input.rs` | INI parsing, Windows Documents lookup and input primitives |
| `input/{condition,keys,monitor}.rs`, `input/monitor/listener.rs` | Input schema, key names, snapshots and passive Windows listener |
| `rules.rs`, `rule_runtime.rs` | Rule schema, observations, evaluation and scheduling |
| `rule_runtime/channel.rs`, `input/held.rs` | Exclusive channel state, owned releases and watchdog |
| `process.rs`, `entity.rs`, `platform.rs` | Process reads, named components and platform checks |
| `discovery_cache.rs`, `movement.rs`, `enemy_buffs.rs` | Discovery retries, motion timing and per-enemy effect matching |

## Game adapters

Each of `src/poe1/` and `src/poe2/` owns its own `reader.rs`, `adapter.rs`,
`automation.rs`, `area.rs`, `flasks.rs`, `bindings.rs`, `buffs.rs`, `skills.rs`,
`movement.rs`, `player_name.rs` and `debug.rs`. Share typed results across games.

### PoE1

- `shared.rs` exposes config/types on non-Windows hosts.
- `state.rs` caches tick observations and preflight. `decision.rs`, `rotation.rs`,
  `charge_cost.rs`, `recovery.rs` and `activation.rs` implement flask policy.
- `skill_rules.rs` and `offering.rs` handle presets. `chat.rs` checks chat.
- `nearby.rs` and `nearby_filters.rs` classify encounters. Opt-in boss
  reports in `nearby/diagnostics.rs` have no role in automation.

### PoE2

- `observations.rs` composes readiness and caches requested observations.
  `hotbar.rs` handles slots, usability and chat. `commands.rs` links minion skills.
- `requirements.rs`, `combo.rs`, `ammo.rs`, `glory.rs` and `stats.rs` read
  costs, counters and resources.
- `entities.rs` handles nearby enemies, corpses and owned deployments.
  `monster_power.rs` and `monster_power/discovery.rs` predict warcry Power.
- `memory.rs`, `metadata.rs` and `trackers.rs` handle bounded reads, definitions
  and player counters.

## Decision flow

1. The engine ticks every 100 ms. It checks process/configuration every second
   and bindings every two seconds. Startup, profile switches and shortcut changes
   disarm automation. The toggle (default F11) requires game focus.
2. The adapter checks safety and proposes actions. Vitals are shared within a tick.
   Request optional data only for active consumers. Share skill and hotbar snapshots
   within an evaluation. Immutable discoveries belong to the process/session.
   `DiscoveryCache` retries transient failures after two seconds and retains
   unsupported results until its owner changes.
3. Before dispatch the game policy verifies current identity, bindings and
   required conditions again. The dispatcher checks focus and other input
   gates around validation. Only successful input advances send bookkeeping.
   A cast can still be interrupted in game.
4. An active hold excludes other actions. See [channel rules](CUSTOM_RULES.md#hold-a-channelling-skill).
   Backend status and sidebar reads have [separate failure paths](DEBUGGING.md#failures-and-recovery).

## Game selection

Choose explicitly with `--game poe1` or `--game poe2` if both games run.
Native Windows uses the unique client’s install directory and prompts for
unrecognized locations (console prompt in debug mode). Avoid probing both
game parsers for selection.

## Linux launcher

Discover the running game's Steam root, compatdata and selected Proton at
launch. AppIDs are 238960 (PoE1) and 2694490 (PoE2).
Keep the AppImage's Windows executable copy under the host data directory.
Leave the game prefix intact and avoid requiring Steam launch options or
Protontricks. Use [profile overrides](PROFILES.md#proton-and-overrides) for
host settings. Desktop launch keeps the terminal hidden except for debug mode.
