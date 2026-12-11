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
   including skills on cooldown. **Known** marks IDs supplied by the app. In PoE2,
   selecting a skill fills the keybind when the live hotbar and the current
   keyboard or WASD bindings identify a supported key. You can also record your
   binding manually. Set **Minimum Interval** in milliseconds.
   To bind Right Click or Middle Click, click the keybind field first and
   then press the desired mouse button.
   **Use Flask** targets a belt slot and uses its current in-game binding.
   PoE2 offers the Life and Mana slots. Custom flask actions share the
   charge checks, active-effect checks and one-second per-slot guard used
   by the Life and Mana presets. Each custom rule uses its own conditions
   and can run with its flask preset turned off.
   Check the flask in that slot if you change your equipment. The minimum
   interval defaults to 1,000 ms. PoE2 skill rules accept values as low as
   300 ms, and PoE1 rules start at 1,000 ms.
   **Movement** defaults to **Any**, which allows the action regardless of
   movement. **Running** requires a continuous run for the entered time in
   milliseconds. PoE2 also counts sustained sprinting as running. Use `0`
   to act as soon as running is detected. In PoE2, **Idle** accepts a
   standing-still animation or a normal sprint stop. Dodge rolls, sprint
   collisions, casts and attacks block it. In PoE1, **Idle** uses the
   existing Not Running check and passes when the recognized run animation
   is absent. Both use the existing `not_moving` profile value.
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
| Runic Ward | Current PoE2 Ward in points or percent of maximum. A verified zero maximum gives zero points and an unavailable percentage. |
| Buff | Presence, finite remaining duration, or stacks. Choose a buff ID or type your own. Stacks use the highest count for buffs with a shared counter. PoE2 adds records when the buff's game data indicates independently stacking effects, such as Purple Flames of Chayula and Rip's Blood Remnants. Optionally filter by **Source Skill** when sources are available. Older instance-count checks still count separate effect entries. |
| Rage | Current PoE2 Rage in points. |
| Nearby Enemies | Count of attackable enemies. Choose a radius from 1–150 grid units and minimum rarity from Normal+ to Unique. |
| Nearby Corpses | Count of targetable corpse candidates within 1–150 grid units. |
| Skill | Presence checks whether the character has the skill. **Cooldown Uses** in PoE2 and **Uses Remaining** in PoE1 read the available cooldown uses. PoE2 lists shared weapon-set skills once and reads their current set’s count. PoE2 **Cooldown Uses** lists skills with multiple player cooldown uses. For commands, **Readiness** and **Cast Skill** check the linked entity’s cooldown and the game’s unusable status for the assigned hotbar slot. PoE2 **Combo** compares the selected skill’s current points. **Ammo** compares its magazine count, including zero when empty. **Glory** compares the selected skill’s current whole Glory points. |
| Area | Compare the named area or internal ID, or choose Combat Area, Hideout or Town. |
| Owned Entity | Count owned deployments or check whether any has a named buff. Choose a **Source Skill** to scope the condition, or leave **Any Owned Entity** selected to check all living, awake deployments. For Bone Offering, choose Buff and enter `offering_defensive`. |
| Exerted Attacks | PoE1 only. Check how many attacks remain for a selected warcry. An exertion record with an unresolved source makes the condition unavailable. |

Numeric checks use `=`, `≠`, `>`, `≥`, `<` and `≤`. Percentages are compared
before display rounding. Missing observations are unavailable, including
absence and inequality checks. An **Any** group can still match through
another confirmed observation.

The picker only offers conditions supported by the selected game. Runic Ward
and Rage are PoE2 entries; PoE1 Rage uses **Buff → Stacks**. Exerted Attacks
is a PoE1 entry; PoE2 empowerments use **Buff → Stacks** as described below.

For Herald of Agony's Virulence, choose **Buff → Stacks** and
`herald_of_agony_stack`. To refresh a warcry once its exertions are spent,
choose **Exerted Attacks**, select that warcry and compare with `= 0` in PoE1.
In PoE2, use **Buff → Stacks** with `display_num_empowered_attacks` and select
the warcry as **Source Skill**.
A successful read with no matching buff or exertion reports zero. Dry Run
also shows recorded stack counts, resolved source skills and source IDs for
comparison with the game.

The stack picker offers known stack buffs and live buffs with a displayed
count or multiple recorded stacks. The uses picker shows skills whose live
cooldown records can store multiple uses, even while all uses are recovering.
The Exerted Attacks picker shows detected warcries and offers known warcries
when live data is unavailable. You can also type an internal ID in these pickers.

PoE2 **Combo**, **Ammo** and **Glory** pickers show eligible skills on the current
character. You can still type an internal ID to prepare a rule for another
skill. Ammo entries use the firing skill's name, such as Crossbow Shot or
Armour Piercing Rounds. Each ammo type keeps its own count. For example,
**Skill → Ammo → Crossbow Shot = 0** can trigger a reload action.

PoE2 **Monster Power** predicts the selected warcry's Power using its effective
skill range, nearby monster contributions and resolved Power modifiers. The
picker lists character skills marked by the game as counting enemy Power;
manual IDs remain available. For example, **Skill → Monster Power → Infernal
Cry ≥ 20** can control when to cast it. Comparisons use whole-number thresholds;
observed Power can be fractional. Dry Run includes the effective radius and
number of contributing enemies. The cast action still checks readiness.

The first implementation supports ordinary living enemies, Power modifiers,
minimum Power and infinite Power. Variants counting allies, corpses or only
heavily stunned enemies report **N/A** with an explanation until validated.
Reads run only for requested conditions and are refreshed before dispatch.

PoE2 command readiness follows the summoned entity's cooldown. It also respects
blocking minion effects declared by the game's command metadata, such as a
Reaver already being enraged. Both the Skill readiness condition and Cast Skill
use these checks; no eligible command target means no key is sent.
Commands that require another allied minion also check for a living eligible
deployment other than the commanded minion. As in the game, this readiness
check does not guarantee that the target meets a cast's flat Life threshold.

Glory is separate from buff stacks. **Readiness** already checks whether a
hotbar skill can be used, including its Glory requirement. Choose **Glory**
when another condition needs the amount itself. Dry Run also reports the
skill's required Glory. The Glory reader runs only when a rule or an editor
inspection requests it.

Pickers keep names observed in the current app session, grouped by game.
**Seen** marks a previously captured entry. Player buffs can also be captured
by existing automation reads while you play. PoE2 can also capture buffs
while automation is disabled if the app window is open, even when the game
covers it. Minimize or close to tray to suspend that capture. Rule
conditions and **Dry Run** always read current game state.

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
PoE2 uses the granted skill ID when the live reader can identify it. Saved
rules that use older action IDs still match. IDs outside the lookup display
with readable casing and a neutral color.

## Game Support

Both games share the editor, profile format and evaluator. PoE1 uses the
existing dispatcher and checks live player identity, area, health, chat,
focus, Ctrl, grace period and action readiness. Nearby and owned-entity
readers run on demand. PoE2 Dry Run can read vitals, area, Rage, charge
and buff stacks, nearby enemies and corpse candidates, living owned
deployments, cooldown uses, and run animation. Owned-entity conditions query
all living, awake deployments in PoE2, or only deployments from the selected
**Source Skill**. The selector includes equipped totem and minion summoning
skills even before they have summoned anything. To maintain a totem, choose
**Owned Entity → Count**, select its **Source Skill**, compare with **= 0**,
and cast that skill in **Then**. Unavailable source reads block the condition.
Its skill Dry Run shows the visible
keyboard and mouse bar under **Reader Details** when the game exposes it.
The bundled skill catalog also lets you edit a PoE2 rule while disconnected.
PoE2 custom skill actions use the shared dispatcher and confirm the saved key
still targets the skill on the current hotbar before pressing it. If you move
the skill or change its key in game, select it again to update the rule.
PoE2 readiness checks the game’s hotbar state for requirements such as Combo,
Ward and Power Charges. Explicit Combo and Ward conditions remain available
for custom thresholds. The reader resolves stat and movement animation IDs by
name from the running client’s loaded data.
The PoE2 input checks also require closed chat and a verified absence of grace
period. PoE2 Dry Run reports the selected flask's binding, charges, and
active-effect status.
