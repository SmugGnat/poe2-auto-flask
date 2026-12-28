# PoE2 support

PoE2 uses two recovery slots and [custom rules](CUSTOM_RULES.md). Built-in
skill presets are PoE1 only. See the [PoE2 source map](SOURCE_LAYOUT.md#poe2)
for implementation ownership.

## Resources and recovery

- Life and Mana presets compare the usable pool. Read bindings from the
  selected game input mode. Require a valid slot, sufficient charges, no
  blocking recovery effect and a settled slot.
- Presets and **Use Flask** rules share a separate guard for each slot.
  After a successful input, wait at least 100 ms and check for spent charges,
  a resource increase or fresh loss of that resource. Unchanged readings keep
  the slot blocked even after a second. The other slot remains independent.
  Active effects still block use after the guard clears. A custom-rule input
  error retains a one-second retry delay because delivery may be partial.
- [Advanced recovery](PROFILES.md#advanced-recovery) applies independently
  to Life and Mana. Critical Life cannot bypass an active flask effect or
  the state-aware guard.
- Overflow can raise Life, Mana or Shield above maximum. Preserve both
  amounts. Keep identity and sanity checks in place.
- A verified absent Shield or Ward pool gives 0 points and unavailable
  percent. A depleted pool with a positive maximum gives 0%.
- Rage and Darkness use resource values. Dry Run includes maximum Darkness.
  Before generating Rage, the current value may be missing and report N/A.
  The computed fallback remains pending. Never infer zero from a failed read.

## Skills, weapon sets and bindings

Support all three weapon sets when unlocked. Resolve variants of one grant
against the active set. Preserve a skill granted by another set if bound on
the current bar. Unrelated grants with the same name remain ambiguous.
Unknown active set blocks both readiness and dispatch.

The [Weapon Set condition](CUSTOM_RULES.md#weapon-set) displays indices 0–2
as sets 1–3. Read the selector again before dispatch and require the skill
snapshot to agree. The picker checks live player skill grants for a third
set when another set is active. Picker history cannot confirm availability.

The character can have triggered or internal skills with no usable binding.
Before input, verify the saved key still points to the intended skill on the
current hotbar. See [picker behavior](CUSTOM_RULES.md#picker-badges-and-names).

## Readiness and counters

Skill readiness and Cast Skill combine cooldown, the current hotbar’s
unusable state and linked command checks. The hotbar signal covers costs
such as Ward, Combo, Glory and Power Charges. Unbound skills can give N/A.
Share snapshots during evaluation and revalidate before dispatch.

Explicit counters are demand-driven. Passing a custom threshold never waives
readiness. A Glory ≥ 150 rule still waits for a skill requiring 200.

| Counter | Interpretation |
| --- | --- |
| Cooldown Uses | Multiple player cooldown uses. Shared weapon-set variants appear once. A command icon can show a minion count instead. |
| Combo | Per-skill tracker. The buff counters for Mantra and Tempest Bell can differ from Combo. |
| Ammo | Magazine of the firing skill, including zero. Each ammo type keeps its own count. |
| Glory | Whole points. Dry Run includes the requirement. |
| Monster Power | Estimate from effective radius, living enemy contributions, supported modifiers and minimum/infinite Power. Ally, corpse and heavy-stun-only variants give N/A. |

## Commands and owned entities

Check the corresponding skill cooldown on eligible living summons. Respect
blocking effects such as an already enraged Reaver. Commands needing another
allied minion require a separate living deployment. Explosive Demise can
still animate without exploding a target above its Life threshold.

Live checks covered Death from Above, Gas Arrow, Enrage and Explosive Demise.
Generic minion Life conditions and cast-success confirmation are unsupported.
For [summoning skill and distance](CUSTOM_RULES.md#owned-entities), skip
position reads when Distance is off.

## Effects and enemies

Shared buff counters use the highest matching value. Sum independent
records only when their definitions specify stacking, as for Purple Flames
and Blood Remnants. Use the matching warcry as the source for
[empowered attacks](CUSTOM_RULES.md#buffs-and-stacks).

Use [Recent Actions → Hit an Enemy](CUSTOM_RULES.md#recent-actions) for
modifiers such as increased minion damage if you've hit recently. The game
reports the player's hit state separately from the modifier amount. This
condition has no corresponding player or minion buff and provides no
remaining duration. Characters without a relevant modifier may lack the
hit state entirely.

Filter hostile living enemies by grid distance and rarity before requesting
effects. Grid distance is independent of screen bounds. Targetable enemies
may still be invulnerable during encounter phases. Verify new cases live.

## Movement

Use animations for [action start](CUSTOM_RULES.md#movement), then position
for [active channels](CUSTOM_RULES.md#hold-a-channelling-skill). This lets
an Idle channel continue through a stationary cast animation.
