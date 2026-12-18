# PoE2 support

PoE2 has its own readers, bindings, interpretation and automation policy.
It shares the rule editor, persistence, comparisons and validated input
dispatcher with PoE1. Similar game mechanics do not imply shared data layouts.

See [Source layout](SOURCE_LAYOUT.md), [Custom rules](CUSTOM_RULES.md),
[Profiles](PROFILES.md) and [Debugging](DEBUGGING.md). Detailed client research
belongs in the private local guide.

## Current scope

| Feature | Current behavior |
| --- | --- |
| Connection and sidebar | Character name, area, Life, Mana and Shield; independent presentation session |
| Recovery flasks | Two slots, Life and Mana thresholds, bindings, charges, active effects and repeat guards |
| Skill presets | PoE1 only; the Skills navigation entry is hidden for PoE2 |
| Custom actions | Cast Skill, Use Flask and generic Input; opt-in detected channel holds |
| Resources | Life/Mana/Shield, Runic Ward, Rage and Darkness |
| Player effects | Presence, time left, stacks and optional source-skill filtering |
| Nearby | Living eligible enemies by range/rarity, optional buff filter, and separate corpse candidates |
| Owned entities | Count or buff checks, optional summoning-skill scope; Count has an optional distance comparison |
| Skill observations | Present/Absent, readiness, cooldown uses, Combo, Ammo, Glory and supported Monster Power |
| Other conditions | Area and physical input; action movement requirements |
| Safety | Focus, pointer where needed, physical Ctrl, area, chat, grace, death, identity and freshness |

Unavailable required observations block input. A condition failure or unavailable
optional reader does not establish that every reader has failed.

## Resources and recovery

Thresholds use the usable resource pool. Life and Mana recovery presets default
to enabled at 60% and 30%; the overall automation switch still starts disabled.
The selected input mode's game configuration provides flask bindings.

Life/Mana actions require a valid slot, sufficient charges and no blocking
active recovery effect. Built-in recovery takes priority over custom rules.
Custom flask actions share the same checks and one-second per-slot guard,
but use their own conditions and can run with the preset off.

Overflow can legitimately raise current Life, Mana or Shield above the ordinary
maximum. Preserve that value and maximum; do not clamp it or reject the session
solely because current exceeds maximum. Ordinary identity and sanity checks remain.

A verified absent Shield pool displays 0/0. Points evaluates to zero; Percent
is unavailable because its denominator is zero. Ward follows the same
zero-maximum percentage rule. Depleted current with a positive maximum is zero,
not unavailable.

Rage and Darkness are resource conditions. They are not inferred by applying
the PoE1 buff interpretation. Darkness exposes current points and includes its
maximum in Dry Run details.

Known follow-up: zero Rage can be omitted from the flat resource observation
before generation and report N/A. Local research has established a computed
zero on an affected character; that fallback is not yet wired into the current
reader. Do not silently default missing values to zero. See the private
handoff for evidence and scope.

## Skills, weapon sets and bindings

The reader distinguishes a granted skill, its weapon-set variants and the
skills bound on the current hotbar. It accepts the third weapon set unlocked
by an ascendancy. Shared grants select the active set's variant; unrelated
grants with the same name remain ambiguous. A skill granted by another set
can still be eligible when the current hotbar binds it.

Unknown active-set state is unavailable for skill readiness and dispatch.
Do not merge every same-name record or reject a usable cross-set skill merely
because its grant belongs to another set.

Editor skill pickers place current hotbar entries first with a distinct
**Hotbar** badge. Available character skills, previously seen entries and
bundled known IDs remain accessible. Choosing a hotbar skill fills a supported
binding from the game's keyboard/WASD configuration. Saved keys are checked
again against the current hotbar before input; moving a skill or changing
its binding can require reselecting it in the editor.

A listed skill is not necessarily a manually castable skill. The character's
data includes triggered/internal skills. The picker remains permissive, while
action readiness and binding checks fail closed. English display names and
colors come from the game-specific bundled catalog; unknown IDs receive
readable casing and neutral color. Catalog colors do not mean PoE2 uses
PoE1's gem system.

## Readiness and counters

Both the Skill readiness condition and Cast Skill action use composed
readiness. It checks cooldowns and the game's current hotbar unusable state,
including linked command readiness when applicable. The game's signal covers
requirements such as Combo, Ward and Power Charges without separate
skill-specific thresholds in the action.

A condition checking Skill A can precede an action casting Skill B; B still
requires its own readiness. Repeated requests share skill/hotbar snapshots and
discovery results; live usability can still be revalidated. Final checks run
again before actual dispatch.

Readiness for an unbound skill can be unavailable. A manual ID or an entry
in a catalog does not promise a hotbar usability reading.

Optional counters remain useful for custom thresholds:

- **Cooldown Uses** lists player skills with multiple cooldown uses. Shared
  weapon-set variants appear once. The count shown on some command icons is
  a minion count and is not exposed as cooldown uses.
- **Combo** reads the selected skill's counter. Mantra and Tempest Bell need
  not represent that counter in their tracker buffs in the same way.
- **Ammo** reads a firing skill's current magazine, including zero. Separate
  ammunition skills retain separate counts.
- **Glory** reads whole Glory points and reports the requirement in Dry Run.
  An action remains blocked by readiness until the game's requirement passes,
  even when a lower custom Glory threshold has passed.
- **Monster Power** predicts Power for a supported skill using its effective
  range, enemy contributions and resolved modifiers. Ordinary living enemies,
  minimum/infinite Power and supported modifiers are implemented. Variants
  counting allies, corpses or only heavily stunned enemies remain unavailable.

The counter pickers filter to eligible character skills and permit typed IDs.
Counter and Power reads are demand-driven; readiness does not require an
explicit counter condition.

## Commands and owned entities

Command readiness follows the player's command to eligible living owned
entities and their corresponding skill cooldowns. Game-declared blocking
effects and eligible allied targets also matter. Examples validated include
Death from Above, Gas Arrow, Enrage and Explosive Demise.

A command being usable does not guarantee the game will find a target
meeting every targeting requirement. Explosive Demise can animate without
exploding a high-Life minion. The app respects game readiness rather than
inventing a special-case success guarantee.

Owned Entity Source Skill selects the summoning skill responsible for the
deployment. It can select a skill before anything has been summoned.
Multiple minions from that skill count together. Source filtering applies
to all supported owned deployments, not only totems.

For upkeep, Count < 3 with Distance ≤ 75 counts only matching living, awake
summons within that distance. Distant summons do not prevent replacements.
With Distance off, the existing unrestricted count applies and no position
read is required for that filter. Unreadable required positions remain unavailable.

A Source Skill on a **buff** instead identifies the skill that applied the
effect. In an Owned Entity buff condition these are separate scopes:
which summons to inspect, and which skill supplied the effect.

## Effects and enemies

Buff lists include readable debuffs. On-screen buildup is not always a named
effect. Pickers retain observed names for the session; conditions use fresh
readings, not picker history.

Stacks use game-specific interpretation. Shared counters use the applicable
counter; independently stacking effects are aggregated when their definitions
specify that behavior. This handles effects such as Purple Flames without
a rule hardcoded to that name. Remaining duration uses the longest matching
finite record, not necessarily the next stack to expire.

Source-scoped empowered attacks use Buff → Stacks and the corresponding
warcry. PoE1's separate Exerted Attacks picker is hidden here.

Nearby Enemies counts eligible hostile living entities by grid distance and
minimum rarity. These are game distances, not a fixed screen rectangle.
The optional Buff mode counts only matching enemies with/without the chosen
effect. An unreadable effect list is unavailable, never assumed empty.
Targetable is not a universal proof of damageability; unsupported boss phases
and encounters require live validation. Corpse candidates remain a separate
observation, not proof of consumability.

## Movement, holds and input

Any allows normal action scheduling. Running includes normal running and
sprinting, with a continuous duration. Idle accepts standing still and the
normal sprint-stop transition, while rejecting dodge rolls, sprint collisions
and ordinary attacks/casts. It is not a long-idle timeout.

For an active channel hold, position distinguishes a stationary cast from a
moving cast so Idle can continue stationary channeling. Hold starts only when
readiness passes, then continuously validates conditions and safety.
Only one automated hold runs; other actions wait. Release, watchdog, input
ownership and maximum duration are described in [Custom rules](CUSTOM_RULES.md).

Input conditions and generic Input actions work in both games. Generic Input
retains global safety but intentionally bypasses skill/flask readiness.
Physical Ctrl pauses automation; app-generated Ctrl is excluded.

## Coverage and maintenance

Live checks have covered multiple characters with resources, overflow,
effects, stacks, movement/chat, nearby rarity/corpses, owned entities,
Combo/Ammo/Glory, commands, hotbar readiness and three weapon sets.
The maintainer has tested actual automation separately from read-only probes.

This is not certification of every skill, modifier, command, animation or
encounter. Unsupported Power variants, generic owned-entity vital comparisons
and automatic cast-success confirmation are not implemented. Keep new
game-specific work here and preserve PoE1 behavior unless explicitly requested.
