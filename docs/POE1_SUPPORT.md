# PoE1 support

PoE1 has five flask slots and optional skill presets. See the
[PoE1 source map](SOURCE_LAYOUT.md#poe1) for implementation ownership.

## Supported flasks and bindings

Life and Mana use [profile thresholds](PROFILES.md#profile-files) against
the unreserved pool. Utilities, unique flasks and skills default off.

```toml
[poe1]
quicksilver_min_run_ms = 750

[poe1.utility]
quicksilver = true
granite = true
jade = false

[poe1.nearby.granite]
enabled = true
radius = 60
minimum_count = 1
minimum_rarity = "normal"
```

The 18 utility bases are Diamond, Ruby, Sapphire, Topaz, Granite, Quicksilver,
Amethyst, Quartz, Jade, Basalt, Aquamarine, Stibnite, Sulphur, Silver, Bismuth,
Gold, Corundum and Iron. Unknown bases and ordinary Hybrid flasks remain
manual-only.

Tinctures can share the flask bar with supported flasks. They remain manual
and do not prevent automation from using the other equipped flasks.

Flask keys come from `Documents/My Games/Path of Exile/production_Config.ini`,
using all five `use_flask_in_slotN` entries in the selected input section.
Invalid, ambiguous, missing, controller, mouse-button or duplicate flask
bindings prevent input. Moving a supported flask between slots needs no
helper configuration change.

## Selection, recovery and charge costs

- Eligible Life and Mana actions take priority over utility flasks.
  [Advanced recovery](PROFILES.md#advanced-recovery) timers apply across
  duplicate flasks for each resource. Waiting for Life leaves Mana and
  utilities available. A CI-like Life pool prevents automatic Life flasks.
- Eligible duplicates rotate by least recently used slot. Initial preference
  is most complete remaining uses, then charges, then lowest slot. Histories
  advance only after successful input and reset on enable/session refresh.
- Life/Mana have a one-tick (at least 100 ms), state-aware settling guard.
  Observed charge consumption, recovery or fresh resource loss can release
  the guard. Unchanged charges and resources block repeat input.
- Utilities retain a 350 ms per-slot settling guard. Quicksilver cannot delay
  an emergency Life/Mana response. These are input guards, not game cooldowns.
- Effective charge costs use validated player/flask charge-use modifiers,
  truncated to an integer. Unknown cost data blocks the affected flask.
- Equipped-item modifier classification is cached. Fully instant,
  instant-on-Low-Life and partial/unknown recovery remain distinct.
  Conditional instant waits for actual Low Life (at most 50% of total Life).
- An active same-resource recovery effect normally blocks another flask.
  Only positively identified fully instant Life can bypass an existing
  gradual Life recovery at the configured **Critical Life** percentage.
  With Critical Life off, the cutoff is the smaller of 25% and half the
  current fixed or sampled Life threshold.
  Pending uncorroborated input still blocks that bypass. Mana has no such
  exception. Partial or unknown recovery cannot justify it.

The optional Quicksilver movement requirement accepts **0** (off) or
**100–5000 ms**. It observes continuous Run animation and resets on idle,
casting, stale samples, focus/area changes or disabled automation. It checks
movement again before input. Other flask types are unaffected.

## Nearby conditions

Enabled proximity checks share an on-demand census refreshed at most every
750 ms. Limits include 1,500 map nodes and 512 nearby monsters. Reject partial,
changing or over-budget scans. Cache static information per area and refresh
temporary effects each scan. Life and Mana recovery remain independent.

For presets, radius accepts 1–150 grid units (default 60), count 1–512.
Rarity sets an inclusive minimum. A Unique counts as one. Each table gates
only its own flask. Disabling the filter retains values and allows ordinary
effect maintenance. Reject unknown types and invalid ranges.

### Encounter exclusions

Exclude dead, friendly and untargetable enemies, invulnerable Harbingers,
Tormented Spirits and known noncombat objects in Maven, Sirus, Cortex,
Archnemesis, Ritual and Tier 17 encounters. Standalone Elderslayer variants
remain eligible.

Exclude hidden Unique enemies, bosses frozen during Covens Fate selection,
inactive or defeated Legion targets, captured beasts and protected Betrayal
NPCs. Attackable frozen Legion monsters still count. Targetability alone
cannot prove damageability. Kitava transitions can count before the hidden
effect appears.

## Writhing Jar

The opt-in Writhing Jar rule requires `SummonsWormsOnUse` in equipped mods.
The base alone is insufficient. Unrecognized mods fail closed. When enabled,
it can activate at full Life/Mana if a verified charge cost is available and
normal safety gates pass. Life/Mana recovery has priority.

```toml
[poe1.unique]
writhing_jar = true

[poe1.unique_conditions.writhing_jar.nearby]
enabled = true
radius = 60
minimum_count = 1
minimum_rarity = "normal"
```

The condition table stays separate from the Boolean toggle. Without an
enabled condition, eligibility is charges-only. After successful input the
rule waits for observed charge consumption before allowing another Jar use.
The utility settling guard remains active.

## Skill presets

Presets share the 100 ms scheduler and preflight. Match in-game bindings.
Ctrl, Shift or Alt can modify a key. Enabled skills need distinct bindings.
Reserve the automation shortcut and warn about flask-key conflicts.

| Skill | Additional checks |
| --- | --- |
| Bladefall of Trarthus | Start only while the sustained effect is absent, even for effects without a timer. The game handles costs. |
| Blood Rage | Minimum Life, buff absent and optional nearby enemies (on by default). |
| Bone Offering | Enough corpse candidates and no Bone Offering buff on the player or living, awake deployed minions. |
| Convocation | Wait at least three seconds between automated casts. |
| Focus | Gear-granted skill, Focused absent and Life or Shield at or below threshold. Each accepts 0–99%. Zero disables that check. Enable at least one. Ignore absent Shield. |
| Spirit Offering | Enough nearby corpse candidates and no `offering_spirit` player buff. One-second attempt interval. |

### Guard skills

Immortal Call, Molten Shell and Steelskin trigger at or below either limit.
`threshold_percent` sets Life (1–99%). `shield_threshold_percent` sets
Shield (0–99%, default 0 disables it). Ignore absent or zero-maximum Shield.
Depleted Shield with a positive maximum qualifies.

Life takes priority across guards when both resources qualify. A shared
attempt guard permits one press. Any active Guard effect or failed readiness
prevents another. The game controls shared cooldowns and Immortal Call’s
Endurance Charge consumption.

### Offerings and corpses

```toml
[poe1.skills.spirit_offering]
enabled = true
key = "E"
nearby_radius = 60
nearby_minimum_count = 1
```

The census counts zero-Life, nonfriendly, targetable awake monsters in
range separately. Shattered or consumed corpses can still fail in game.
The app sends a key without aiming. Interrupted casts can retry after the
interval while the buff is absent.

## Buff counters

Fortification uses the aggregate player stat. If the effect is present but
the total is unreadable, return unavailable. Power, Frenzy and Endurance
Charges use the player stats referenced by their buff definitions when
available. See [rule examples](CUSTOM_RULES.md#buffs-and-stacks).
