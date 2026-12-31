# Profiles and settings

Use the shared Rust `ProfileStore` and validators for all TOML edits.

## Storage layout

| Platform | Root |
| --- | --- |
| Windows | `%APPDATA%\poe2-auto-flask\` |
| Linux | `$XDG_CONFIG_HOME/poe2-auto-flask/` or `~/.config/poe2-auto-flask/` |

## Global settings

Each game has its own active profile and profile order in `settings.toml`.

```toml
schema_version = 1
active_poe1 = "poe1-default"
active_poe2 = "poe2-default"
profile_order_poe1 = ["poe1-default", "poe1-mapping"]
automation_key = "F11"

[ui]
hide_to_tray_on_close = true
scale_percent = 150

[ui.window]
x = 120
y = 160
width = 780
height = 552

[ui.skills]
molten_shell_expanded = false
```

- `automation_key` defaults to F11. Use a letter, digit or F1–F12.
- `profile_order_poe1` and `profile_order_poe2` are optional lists of profile
  IDs. Profiles without a saved position appear afterward, sorted by name
  and then ID. Missing IDs are skipped. Create and Duplicate append to the
  game's current list. Rename keeps the profile's position, and reordering
  keeps the active profile and its rules loaded. Older versions that reject
  unknown fields need both order keys removed before downgrading.
- Omit `ui.scale_percent` for System or choose 100, 125, 150, 170, 175 or
  200. Scaling applies at startup.
- Store normal physical geometry in optional `ui.window`. Omit coordinates
  if unavailable. Skill sections default to expanded. The Life and Mana
  cards start collapsed. Their headers save `ui.life_expanded` and
  `ui.mana_expanded` immediately for both games.

## Profile files

Example `profiles/poe1-mapping.toml`

```toml
schema_version = 1

[profile]
id = "poe1-mapping"
name = "Mapping"
game = "poe1"

[general]
enable_in_hideout = false

[health]
enabled = true
threshold_percent = 60.0

[mana]
enabled = true
threshold_percent = 30.0
```

Match the filename stem to `profile.id` using lowercase ASCII letters,
digits, hyphens and underscores. Rename changes only the display name.
Reject nondefault PoE1 settings on PoE2 profiles. See [PoE1](POE1_SUPPORT.md)
and [PoE2](POE2_SUPPORT.md) for game settings. [config.example.toml](../config.example.toml)
illustrates the legacy format.

## Advanced recovery

On **Flasks**, click the Life or Mana header to show more settings. The
switch at the right enables the preset. Advanced settings start off for
both games, including profiles created before these options were added.
Each resource uses its own timers and its unreserved maximum.

| Option | Allowed values | Behaviour |
| --- | --- | --- |
| Random Threshold | 1–99% | Pick a threshold when automation starts and after each successful input for this resource. The card shows the current value for the matching active profile while there are no unsaved changes. Switching this off restores the saved fixed threshold. |
| Reaction Delay | 0–10,000 ms | Pick one delay when the resource first reaches the threshold. Recovery above it or a pause cancels the pending reaction. |
| Repeat Interval | 100–300,000 ms | Pick a minimum wait after each successful use. Elapsed time alone cannot trigger another flask. |
| Critical Life | 1–99% | At or below this value, skip the normal threshold and reaction delay. The first critical use can bypass the configured repeat interval. Life must rise above the critical value before another early use. |

Equal endpoints give a fixed value. The minimum cannot exceed the maximum.
The engine checks these conditions about every 100 ms. Reaction and repeat
timers can overlap. Input still requires a valid flask, charges, fresh
checks and the game's settling guard. See [PoE1](POE1_SUPPORT.md#selection-recovery-and-charge-costs)
and [PoE2](POE2_SUPPORT.md#resources-and-recovery) for active effects.

For example, this Life preset normally waits 100–300 ms after reaching its
chosen threshold. At 25% Life it can act immediately if the guard allows it.

```toml
[health]
enabled = true
threshold_percent = 60.0
random_threshold = { enabled = true, min = 40.0, max = 60.0 }
reaction_delay = { enabled = true, min_ms = 100, max_ms = 300 }
repeat_interval = { enabled = true, min_ms = 1000, max_ms = 1500 }
critical_enabled = true
critical_percent = 25.0
```

The same range fields work under `[mana]`. Only Life supports a critical
trigger. The sampled thresholds and running timers stay in memory.

## Rule persistence contract

Omitting `custom_rules` gives an empty, disabled list. Use the shared
types in `src/rules.rs` for rules and bounds, `src/input/condition.rs` for
input settings and `src/profiles.rs` for versions and durable writes.

The editor retains the legacy `custom_rules.enabled` field for compatibility.
If false, all rows appear off. The first explicit activation enables only
that rule. Reordering writes the saved rules in their new order immediately,
preserving pending edits. New rules join the saved list on their first Save.

### PoE2 totem example

Append this to a PoE2 profile to summon a Ballista when enemies are nearby
and fewer than three Ballistas are within 75 units. Check the key before enabling.

```toml
[custom_rules]
enabled = true

[[custom_rules.rules]]
id = 1
name = "Nearby Ballistas"
enabled = false

[[custom_rules.rules.branches]]
mode = "all"

[[custom_rules.rules.branches.groups]]
mode = "all"

[[custom_rules.rules.branches.groups.conditions]]
field = "nearby_enemies"
evaluator = "at_least"
value = 1
radius = 60
rarity = 0

[[custom_rules.rules.branches.groups.conditions]]
field = "owned_entity_count"
evaluator = "less"
value = 3
entity_skill = "ArtilleryBallistaPlayer"
radius = 75

[custom_rules.rules.branches.groups.conditions.distance]
enabled = true
evaluator = "at_most"

[custom_rules.rules.branches.action]
skill = "ArtilleryBallistaPlayer"
key = "R"
interval_ms = 1000
```

### Limits and fields

Rule IDs are unique and nonzero per profile. Limits are 32 rules, 8 blocks
per rule, 8 groups per block and 16 conditions per group. Branch and group
`mode` accept `all` or `any`.

All actions use `interval_ms` and optional `movement`.

| Action | Fields |
| --- | --- |
| Cast Skill | `skill`, `key`, optional `hold = true` for detected channels |
| Use Flask | `flask_slot` (one-based, key from game settings) |
| Input | `input = true`, `key` |

Movement defaults to Any. When enabled use `mode = "moving"` with
`min_run_ms` or `mode = "not_moving"` for [Idle](CUSTOM_RULES.md#movement).
Only skill actions allow Hold. The armed state is never persisted.

- Input conditions use `field = "input"`, `evaluator = "equal"`, `value = 1`
  and an `input` table with `key`, `mode` and `duration_ms`.
- Nearby Enemies uses `enemy_buff` with `enabled`, `id` and `present`.
- Owned Entity Count uses `distance.enabled` and `distance.evaluator`
  (default `at_most`) against `radius` (0–150) before comparing the count.
  Both optional filters default off. Keep their saved choices while disabled.

Preserve recognized fields even when hidden. Validation can reject unknown
fields. Reserialization may change comments and formatting.

## Migration and defaults

1. Prefer the profile root’s `config.toml`, then one beside the executable.
   Validate it, create defaults for both games, strip PoE1 fields from the
   PoE2 copy and write `settings.toml`. Leave the original untouched and
   stop reading it after migration.
2. Resume interrupted migration only if existing defaults match the validated
   source. Reject conflicting files, unknown schemas and corrupt/missing
   active profiles.
3. Import `window-state.toml` only if settings lack valid placement. Remove
   the old file only after a successful atomic save.

Fresh installs, new profiles and Reset enable Life at 60% and Mana at 30%.
Hideouts and optional presets start off. Reset keeps identity and global
settings. Automation starts disarmed.

## Save and reload

- Save validates the `ProfileEdit` revision and rejects stale writes.
  Discard restores stored settings. Create files exclusively. For replacements
  flush a same-directory temporary file to disk and replace atomically.
- While visible, the editor checks file metadata every two seconds. Reload
  external changes only outside drafts and profile operations. Resume on
  restore. Placement saves must respect external settings changes and leave
  unrelated profile changes detectable.
- The backend polls global settings and the active game’s profile every second.
  Only the editor lists the directory. UI preferences leave automation intact.
  Switching profiles rebuilds rules and disarms automation. Changing the
  shortcut reserves its base key against enabled PoE1 skill bindings and
  requires fresh foreground activation.

## Proton and overrides

The GUI always uses profiles. `--config-dir PATH` takes precedence over
`POE2_AUTO_FLASK_PROFILE_DIR`, which the AppImage sets to the host profile
root. Unix paths map through Wine’s Z: drive. Pass the host path explicitly
when the prefix lacks HOME/XDG.

For the development console and packaged `--debug` without `--config-dir`,
`POE2_AUTO_FLASK_CONFIG` selects a legacy file without migration. The Linux
launcher preserves this diagnostic override. Normal GUI storage is unaffected.
