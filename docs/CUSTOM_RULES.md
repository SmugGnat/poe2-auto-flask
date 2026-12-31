# Custom rules

## Build and test a rule

1. In **Rules**, click **Add Rule** or the pencil. Give the rule a name. Back keeps
   your draft. The three-dot menu renames, duplicates or deletes a rule.
   New rules and copies start disabled.
2. Under **When**, combine conditions with **All** or **Any**. Choose that
   separately for groups. For example, require both **Life ≥ 80%** and
   **Nearby Enemies ≥ 3 · Rare+ · Within 60** in one All group.
3. Set the action under **Then**. Use another rule for a separate action.
   Older rules with multiple When/Then blocks use the first eligible block.
4. Use **Dry Run** to validate the draft and inspect current readings without
   sending input. Correct highlighted fields. **Copy Report** includes reader
   details. See [interpreting results](DEBUGGING.md).
5. Enable each rule you want to run, then **Save**. The Rules tab shows how
   many rules are enabled in the draft. Enable automation with the shortcut
   (default F11) while the game has focus.

Use the six-dot handle to drag a rule into priority order, or focus the handle
and press Up or Down. Rules are checked from top to bottom, and the first
eligible rule takes that turn. Moves between saved rules apply immediately,
even if you discard other edits. New rules and copies start at the bottom and
keep their draft position when you first save them.

Rules from older profiles with the **Custom Rules** switch off appear disabled.
Enable each rule you want to run.

## Actions and intervals

- **Cast Skill** checks the chosen skill’s readiness even if the conditions
  check a different skill. Select a skill, then verify or record its key.
  For Right or Middle Click, click the binding field first. PoE2 can fill
  the key from the hotbar and keyboard/WASD bindings. Reselect the skill if
  you change the binding or move it. A sent key can still be interrupted.
- **Use Flask** uses the current binding for a belt slot, even with that
  preset off. Check the flask after changing equipment. The action checks
  charges, active effects and the game's input guards. In PoE2, Life and
  Mana each share a [recovery guard](POE2_SUPPORT.md#resources-and-recovery)
  with their corresponding preset. Rules use their own conditions and
  Minimum Interval. A successful Life or Mana rule use also restarts that
  resource's [preset timing](PROFILES.md#advanced-recovery) and samples its
  next threshold in both games.
- **Input** taps a key, chord or mouse button once. It skips skill and flask
  checks but retains global safety checks. It leaves physically held inputs
  alone. Sequences and holds are unavailable for this action.

**Minimum Interval** defaults to 1,000 ms. All actions accept up to 300,000 ms.
The minimum is 300 ms in PoE2 and 1,000 ms in PoE1.

Built-in actions have priority. Disabled rules and presets retain their
bindings without reserving them. Resolve conflicts when enabling actions,
including the automation shortcut and current game flask bindings.

## Movement

- **Any** is the default and allows every movement state.
- **Running** requires continuous running for the entered milliseconds,
  including sprinting in PoE2. Set 0 to act immediately.
- **Idle** in PoE1 checks that the run animation is absent. In PoE2 it accepts
  standing still or a normal sprint stop. Rolls, sprint collisions, attacks
  and casts block it when starting an action.

Dry Run shows the current animation. Automation tracks elapsed run time.

## Hold a channelling skill

**Cast Skill → Hold** appears for detected channels, including supported
PoE2 readied stances. It defaults off. A saved Hold stays editable offline.
If detection fails, the app will never substitute a tap.

Use **Buff → Stacks < 20** to release at 20 stacks. The cast and same-skill
readiness conditions gate the start. Once channeling, the rule keeps checking
other conditions. A single Pressed or Released event stays valid for that
attempt. Down, Held and recent-press windows keep updating. In PoE2, position
during the channel lets Idle continue stationary casts and Running continue
moving casts.

All other automated actions, including flasks, wait during a hold. The
**Minimum Interval** starts on release. Maximum hold time is 30 seconds.
A watchdog releases input if validation stops for 500 ms.

A hold ends on failed conditions, focus loss, physical Ctrl, chat, death,
grace, disallowed areas, stale or missing required data, configuration changes
or shutdown. PoE2 weapon-set, hotbar and binding changes also cancel it.
Mouse channels require the pointer over the game. Safety checks continue
while hidden.

## Input conditions

Record a key, modifier, chord or mouse button (Left, Right, Middle, Mouse 4
or 5). The recording click is ignored. Numpad digits are distinct. Escape
cancels recording, so select Esc from the list. Map vendor-specific buttons
to standard inputs first. Conditions do not reserve output keys.

| Mode | Match |
| --- | --- |
| Down / Up | Currently held / released |
| Held | Held continuously for the entered duration, default 500 ms |
| Pressed | One new press for blank or 0 ms, otherwise any press within the window |
| Released | One new release |

Single events get one opportunity. A blocked action discards the event.
Other modes can repeat at the action interval. Quick taps between 100 ms
checks are captured. Keyboard repeat and automated output do not count.

Only foreground gameplay counts. Changing focus or profiles, or losing valid
game state, clears events. Physical Ctrl pauses automation until 300 ms after
release. A Ctrl hold cannot trigger during that pause. A long enough Pressed
window can still match afterward.

With the editor focused, Dry Run reports unavailable input, even for Up.
A timestamped previous sample is diagnostic only. Draft capture continues
when the game covers the editor and stops on leaving it, minimizing or hiding.
Saved active rules keep their own capture.

## Comparisons, resources and area

Use `=`, `≠`, `>`, `≥`, `<` or `≤`. Comparisons precede display rounding.
Missing data cannot satisfy absence or inequality. Another confirmed condition
can still satisfy Any.

- Life, Mana and Shield accept points or percent of usable maximum. A verified
  zero pool gives 0 points and unavailable percent.
- PoE2 adds Runic Ward (points or percent), Rage and Darkness (points).
  See [resource limits](POE2_SUPPORT.md#resources-and-recovery). For PoE1
  Rage use **Buff → Stacks**.
- Area accepts a name, internal ID, Combat Area, Hideout or Town.

## Weapon Set

In PoE2, choose **Condition → Weapon Set → = → 2** to cast only while set 2
is active. Use **All** with any other requirements. The check runs before
the cast, so a skill can still switch sets when it fires. All six comparisons
work. For example, **Weapon Set ≠ 1** allows sets 2 and 3.

The picker offers 1 and 2, and adds 3 when the connected character's active
set or skill records confirm it. Saved set 3 conditions stay intact offline.
Dry Run shows the active set. An unavailable reading matches no comparison.

## Recent Actions

In PoE2, choose **Recent Actions → Hit an Enemy**. **Yes** matches when
you hit an enemy in the past four seconds. **No** matches when the game
reports that you haven't. If the game omits this information, Dry Run
shows **N/A** and neither choice matches.

To refresh the conditional minion damage bonus with Engage, use an **All**
group with **Hit an Enemy → No** and **Nearby Enemies ≥ 1**. Choose
**Cast Skill → Engage** and test with Dry Run. The check covers any hit
credited to you. Pressing the key alone doesn't count.

## Skills and counters

**Present** checks whether the character has the skill. **Ready** checks
usability. PoE2 can require a current hotbar assignment. **Uses Remaining**
(PoE1) and **Cooldown Uses** (PoE2) show skills with multiple cooldown uses,
including when all are recovering.

PoE2 also offers **Combo**, **Ammo**, **Glory** and **Monster Power** under
Skill. Pickers filter eligible character skills. For example, **Ammo →
Crossbow Shot = 0** can trigger a reload. **Monster Power → Infernal Cry ≥ 20**
compares a fractional estimate against a whole threshold. Dry Run shows
radius and contributors. See [counter limits](POE2_SUPPORT.md#readiness-and-counters).

## Buffs and stacks

Choose Present, Absent, Stacks or Time Left. **Source Skill** filters by
the skill applying the effect. A successful read with no match gives zero
stacks. **Time Left** uses the longest finite duration. The next stack might
expire sooner. Older instance-count rules count separate records.

| Example | Condition |
| --- | --- |
| Virulence | Stacks of `herald_of_agony_stack` |
| PoE1 Fortification | Stacks of `fortification` (also accepts `fortify`) |
| PoE1 warcry refresh | **Exerted Attacks** for the warcry `= 0`. Unresolved sources give N/A. |
| PoE2 empowerment | Stacks of `display_num_empowered_attacks` with the warcry as Source Skill |
| PoE1 cleanse | Any of `bleeding` Present or `corrupted_blood` Stacks ≥ 5, then Use Flask |

Check the flask’s actual removal modifiers. The PoE1 picker also includes
Poison, Ignite, Chill, Freeze and Shock.

## Nearby enemies and corpses

Choose 1–150 grid units and a minimum enemy rarity. **Count** ignores any
saved buff selection. **Buff** filters each eligible enemy by effect.
**Nearby Enemies ≥ 1 · Rare+ · Within 60 · blinded · Absent** requires a
Rare or Unique enemy without Blind. An empty area fails. Unreadable effects
give N/A. Buildup may lack a named effect.

**Nearby Corpses** counts targetable candidates in range. The game may
still reject a corpse.

## Owned entities

Use **Any Owned Entity** or select a summoning **Source Skill**, even before
summoning. Raise Spectre counts all species from that skill together.
An unresolved source gives N/A.

- **Count < 3** with **Distance ≤ 75** counts matching living, awake summons
  within 75 grid units. Distant totems allow replacements. Distance accepts
  0–150 and applies before counting. Missing required positions give N/A.
  Switching Distance off remembers its settings and counts at any distance.
- **Buff** tests whether any scoped summon has the effect, such as
  `offering_defensive`. A separate buff source filters who applied it.

## Picker badges and names

Search by name or ID, or type an ID and press Enter. PoE2 lists **Hotbar**
first. **Active** means currently observed, including skills on cooldown.
**Seen** means observed earlier this session in that game. **Known** marks
bundled entries. Some listed skills are triggered or internal.

PoE2 can capture buffs with automation off while the window is open, even
behind the game. Minimizing or hiding suspends that preview. Automation can
also collect names during play. Conditions and Dry Run use fresh readings.
