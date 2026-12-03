# Custom Rules

Use **Rules** to add skill and flask automation to the selected profile. Each new rule
starts disabled. Turn on the rule and **Custom Rules**, then use **Save**.
The game still needs the configured automation shortcut (default F11).

## Build and Test a Rule

1. Click **+** in the **Custom Rules** bar or use the pencil beside a rule
   to open **Edit Rule**. The back arrow returns to the list with your draft intact.
   The three-dot menu in the list can rename, duplicate or delete a rule.
   Duplicates start disabled.
2. In **When**, choose a condition and its evaluator. For example, group
   **Life ≥ 80%** and **Nearby Enemies ≥ 3**, with a range of 60 and rarity
   **Rare+**, under **All Conditions**. Add other groups when you need
   separate sets of checks. **All Groups** requires every group to match.
   **Any Group** requires one matching group.
3. In **Then**, choose **Cast Skill** or **Use Flask**. To cast a skill, search by
   name or ID, or type an internal ID and press Enter. **Active** marks effects
   present in the latest live reading and skills available to the character,
   including skills on cooldown. **Known** marks IDs supplied by the app. Record the
   same keybind you use in game and set **Minimum Interval** in milliseconds.
   To bind Right Click or Middle Click, click the keybind field first and
   then press the desired mouse button.
   **Use Flask** targets a belt slot and uses its current in-game binding.
   Check the flask in that slot if you change your equipment. Set a minimum
   interval of 1,000 ms or longer for either action.
   **Movement** defaults to **Any**, which allows the action regardless of
   movement. **Running** requires a continuous run for the entered time in
   milliseconds. Use `0` to act as soon as running is detected. **Not Running**
   requires the running animation to be absent.
4. Use **Dry Run** to validate the draft. A connected game also provides the
   readings for each condition and the action's readiness. The results window
   marks conditions as Pass, Fail or Unavailable. **Copy Report** copies the
   results and relevant reader details. Dry Run works while the UI is focused
   and sends no keys.
   For a movement requirement, Dry Run shows the current animation state.
   Continuous run time is tracked during automation.
5. Turn on the rule and **Custom Rules**, then save the profile.

Give each rule a name before saving. Save and Dry Run check unfinished
condition inputs. The error banner stays below the header as you scroll
and clears when you fix the highlighted field. A live Dry Run highlights
**Cast Skill** when the character reader reports that the skill ID is missing.

New rules have one When/Then block. Add another rule for a separate action
with its own conditions. Previously saved rules with multiple blocks can
still edit each block and keep their first-eligible-block execution order.

Built-in flask and skill actions take priority. Custom flask actions use the
same slot guard and charge checks. A slot with an active effect or insufficient
charges cannot be used by a rule. Disabled rules and presets
keep their keybinds and leave those keys available for enabled actions.
With Custom Rules off, its rules leave their keys available as well.
If enabling an action creates a conflict, change that action's keybind
before saving. Validation also checks the automation shortcut and available
game flask bindings. The backend checks current flask bindings before input.

## Conditions

| Condition | Evaluation |
| --- | --- |
| Life, Mana, Shield | Current points or percent of the usable maximum. A verified absent PoE1 Shield pool gives zero points and an unavailable percentage. |
| Buff | Presence, finite remaining duration, or PoE1 stacks. Choose a buff ID or type your own. Stacks use the highest count reported by a matching effect for buffs with per-effect counters. Optionally filter by **Source Skill** when sources are available. Older instance-count checks still count separate effect entries. |
| Nearby Enemies | Count of attackable enemies. Choose a radius from 1–150 grid units and minimum rarity from Normal+ to Unique. |
| Nearby Corpses | Count of targetable corpse candidates within 1–150 grid units. |
| Skill | Presence checks whether the character has the skill. Readiness checks whether it is usable. **Uses Remaining** reads the available cooldown uses for a PoE1 skill. The count requires a verified cooldown record for the selected skill. |
| Area | Compare the named area or internal ID, or choose Combat Area, Hideout or Town. |
| Owned Entity | Count owned deployments or check whether any has a named buff. Choose a **Source Skill** to scope the condition, or leave **Any Owned Entity** selected to check all living, awake deployments. For Bone Offering, choose Buff and enter `offering_defensive`. |
| Exerted Attacks | Check how many attacks remain for a selected PoE1 warcry. An exertion record with an unresolved source makes the condition unavailable. |

Numeric checks use `=`, `≠`, `>`, `≥`, `<` and `≤`. Percentages are compared
before display rounding. Missing observations are unavailable, including
absence and inequality checks. An **Any** group can still match through
another confirmed observation.

For Herald of Agony's Virulence, choose **Buff → Stacks** and
`herald_of_agony_stack`. To refresh a warcry once its exertions are spent,
choose **Exerted Attacks**, select that warcry and compare with `= 0`.
A successful read with no matching buff or exertion reports zero. Dry Run
also shows recorded stack counts, resolved source skills and source IDs for
comparison with the game.

The stack picker offers known stack buffs and live buffs with a displayed
count or multiple recorded stacks. The uses picker shows skills whose live
cooldown records can store multiple uses, even while all uses are recovering.
The Exerted Attacks picker shows detected warcries and offers known warcries
when live data is unavailable. You can also type an internal ID in these pickers.

Pickers keep names observed in the current app session, grouped by game.
**Seen** marks a previously captured entry. Player buffs can also be captured
by the existing automation reads while you play. Rule conditions and **Dry
Run** always read current game state.

Fortification (`fortification`) uses an aggregate player stat. When the game
reports the effect but a usable total is unavailable, Dry Run shows the
condition as unavailable. Existing **Stacks** conditions configured with
`fortify` still check Fortification. Power, Frenzy and Endurance Charges use
the player stats referenced by their buff definitions when available.

Common removable PoE1 ailments are available in the **Buff** picker, including
Bleeding, Corrupted Blood, Poison, Ignite, Chill, Freeze and Shock. For example,
an **Any Conditions** group can check `bleeding` Present or
`corrupted_blood` Stacks ≥ 5, then use the slot holding your cleanse flask.
The flask action uses the selected slot. The flask's own modifier determines
which ailments it can remove. Use Dry Run to check a stack reading against
the game display.

The Source Skill picker reads the current PoE1 character's skills on demand,
including summoning skills with zero active deployments. For example, select
**Raise Spectre** and **Count < 3** to count all deployments from that skill.
Different Spectre species from the same skill count together. The filtered
count uses the player's deployment list. A filtered buff check needs access
to those entities' buff data. If the game data cannot link the selected skill
to a source, the condition is unavailable. Dry Run shows the resolved source
and the observed counts by deployment type and source for comparison with the
game's counters. For an owned-entity buff condition, Reader Details also shows
how many living, awake entities in the selected scope have the effect.

## Skill Names and Colors

The rule editor uses a bundled lookup of skill IDs, English display names
and attribute colors. The lookup uses the Path of Building gem exports
linked in `app-ui/data/poe1-skill-names.tsv` and
`app-ui/data/poe2-skill-names.tsv`. To refresh a table, run
`python3 scripts/update-skill-catalog.py Gems.lua --source SOURCE_URL` and
save the output to the matching game's table.
The editor keeps the original ID for matching. IDs outside the lookup
display with readable casing and a neutral color.

## Game Support

Both games share the editor, profile format and evaluator. PoE1 uses the
existing dispatcher and checks live player identity, area, health, chat,
focus, Ctrl, grace period and action readiness. Nearby and owned-entity
readers run on demand. PoE2 can edit rules and inspect available vitals, area
and buffs in a dry run. PoE2 custom input needs verified skill-readiness and
chat readers.
