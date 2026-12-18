# Debugging and live validation

Start with the [development guide](DEVELOPMENT.md), the affected game's support
guide and relevant code. Detailed game-discovery procedures and captures are
kept in the private local research guide.

## Identify the actual environment

Record game, platform, character mechanic, active profile, app build and exact
symptom. A report from another machine cannot be verified by reading this
machine's process or configuration.

Quit through the app menu before testing a replacement. Closing to tray
keeps the worker alive. One instance is allowed per configuration root;
a new filename may just restore an older instance.

On Linux derive Steam root, active compatdata and Proton from the selected
running game. Do not reuse an old PID or assume a prefix. AppIDs are 238960
for PoE1 and 2694490 for PoE2. Use explicit game selection if both run.

For settings problems, check config root and selected per-game profile first.
Preserve files and unsaved drafts. See [Profiles](PROFILES.md).

## Classify the symptom

| Observation | Investigate |
| --- | --- |
| Sidebar disappears and automation pauses | Required state reads and persistent warning details |
| Sidebar fails but automation continues | Independent presentation session |
| Conditions pass without action | Action readiness, key/slot, global gates, interval, priority and final validation |
| Input logged without completed cast | Animation, resources, targeting and game behavior |
| One field is N/A | That field's availability/semantics, not automatically the whole session |
| Rebuilt UI appears unchanged | Running instance, launcher payload and artifact identity |
| Wrong game or profile | Explicit selection, Steam context and configuration root |

Do not weaken unrelated gates to make one observation look valid.

## Dry Run

Dry Run validates the draft and reads current conditions without input.
It intentionally works while the settings UI is focused; opening the editor
must not make every condition fail for lack of game focus.

Read the Action section as well as the badges. Conditions may pass while the
action is missing, unavailable, not ready or bound to another slot. Automatic
execution also needs global/individual enables, allowed area, focus, closed
chat, verified grace state and fresh final validation.

Copy Report includes group/condition results and relevant action, binding,
movement and reader details. Editor validation errors are separate from
live observation availability.

The inspection worker cannot send input. Picker history is a list of
suggestions, never a cached observation authorizing a rule.

## Zero and unavailable

Unreadable does not mean absent. Absence/inequality conditions do not pass on
missing data. Any groups can still pass through another confirmed condition.

A verified Shield pool of 0/0 has zero points but no defined percentage.
Shield Points is 0; Shield Percent is N/A. Current zero with positive maximum
is genuine depletion. Ward uses the same zero-maximum percentage rule.

PoE2 Overflow can raise Life/Mana/Shield above the normal maximum. Preserve
the actual current and ordinary maximum; do not reject the session solely
for that relationship. Identity and sanity checks still apply.

Known pending behavior: the PoE2 flat resource list can omit zero Rage before
it has been generated. That can yield N/A while the existing computed
observation establishes zero. Positive Rage/full-pool handling works.
This finding alone is not evidence of a game-update break. The private
handoff records the evidence and follow-up.

## Console tools

Normal production launch opens the GUI. Debug runs read-only console
diagnostics instead of it:

    .\poe-auto-flask.exe --game poe2 --debug --config-dir C:\path\to\profiles-root

Linux:

    ./poe-auto-flask.AppImage --game poe2 --debug
    ./poe-auto-flask.AppImage --game poe1 --debug --nearby

The launcher supplies the normal profile root. For manual diagnostics, pass
the GUI's root explicitly when comparing settings. Otherwise the supported
legacy console override can select another source; see [Profiles](PROFILES.md).

PoE1 nearby diagnostics are opt-in and require PoE1 debug mode. They include
a bounded nearby/corpse census and change-oriented boss reports. PoE2 debug
includes vitals, flasks/effects, Rage, nearby observations and available Combo
information. It does not expose every editor field.

Capture terminal output locally when useful. There is no promised automatic
rotating diagnostic log. Review private captures before posting them publicly.

For actual automation decision logs, build the root console application and
run its normal/auto backend mode with an explicit profile root. That mode
can send input once armed and is not read-only. The packaged GUI's auto
option does not create a console automation session.

Quit the GUI before starting console automation. Its single-instance guard
does not prevent a separately launched console worker; two automation
workers against the same game can produce misleading or duplicate input.

Debug CPU is process usage relative to one logical core. Scan wall time is
elapsed read duration, not CPU consumption. The maintainer handles final
external performance assessment; do not benchmark routinely between fixes.

## Failures and recovery

Backend read failures reach tooltips immediately. After two seconds a
persistent warning appears, retaining the initial cause through retries.

Automation paused means the enabled backend cannot proceed. Game data
unavailable can appear at startup/while disabled. Live display unavailable
describes only presentation. The dot retains enabled/disabled meaning.

Recovery clears warnings. Brief transitions should not flash a persistent
warning. Focusing the UI preserves unresolved backend failure information.

Optional failures usually deny dependent rules; required state failures stop
input and can reconnect. Loading/character-change failures differ from a
stable area's sustained failure. Keep the initial reason and recovery sequence.

## Input, focus and holds

Physical Ctrl pauses automation, with a 300 ms release delay. The app's tagged
output is excluded. A price-check overlay may remain over the game without
taking conventional focus; inspect physical-input, pointer and focus checks.

Input observation uses a demand-driven passive listener. Backend/editor leases
share one thread; the last lease stops it. Stale/missed events are unavailable.
Do not introduce a second Raw Input owner beside Winit.

For a hold, distinguish start readiness from ongoing conditions and release.
Minimum Interval starts at release. Safety/freshness loss, movement,
binding/weapon-set changes, watchdog and duration limits can release it.
See [Custom rules](CUSTOM_RULES.md).

## Regression and delivery

Add owned-data regression coverage for confirmed failures where useful.
Include ambiguity, stale identities and recovery, not only a successful sample.
Run appropriate local checks before delivering a replacement.

Record base commit/patch, build identity, game build, transitions, tests,
artifacts and hashes. A read-only observation does not prove actual automation.
Keep comparisons in separate directories.

UI work uses the official Slint skill, compilation and inspected renders;
appearance alone does not verify callbacks or persistence. Known Proton/KWin
redraw and tray-menu focus issues are in the [UI guide](../app-ui/README.md).

Preserve durable private research under .local/development before removing
target captures or temporary probes.
