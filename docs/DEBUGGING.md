# Debugging

## Triage

Record the affected machine, game/build, character mechanic, profile and app
binary. Reproduce on that machine when possible. Fully **Quit** the previous
GUI before testing another build. Closing to tray keeps it running and a second
launch for the same config root restores the first instance.

| Symptom | First check |
| --- | --- |
| Wrong game or settings | `--game`, Steam context and [profile root](PROFILES.md#proton-and-overrides) |
| Missing vitals or pauses | [Warning text and recovery](#failures-and-recovery) |
| One field is N/A | [Zero and unavailable](#zero-and-unavailable) |
| Conditions pass without input | [Action and live gates](#dry-run) |
| Key sent without a completed cast | Animation, targeting, resources and retry interval |
| Stuck hold or missed press | [Input and focus](#input-and-focus) |
| Window or tray issue | [Platform behavior](../app-ui/README.md#window-and-tray) |

## Dry Run

Use **Copy Report** to compare group results, movement, action readiness,
binding and reader details. Dry Run reads the draft without sending input.
It works with the UI focused. Physical input observations still require game
focus. Last gameplay samples and picker history are diagnostic only.

For live execution check the saved profile, master and rule switches, armed
state, allowed area, focus, life, chat, grace period and physical Ctrl. Check
the key or slot, interval, preset priority, exclusive hold and [final validation](SOURCE_LAYOUT.md#decision-flow).
Dry Run shows current movement. Automation tracks continuous running time.

## Zero and unavailable

Check the denominator first. A verified 0/0 pool gives 0 points and no
percentage. For [comparisons](CUSTOM_RULES.md#comparisons-resources-and-area)
check the exact value before rounding. For PoE2 Overflow or missing zero
Rage, see [resources](POE2_SUPPORT.md#resources-and-recovery).

## Failures and recovery

Check status tooltips immediately. After two seconds the sidebar shows a
persistent warning. Preserve the initial cause through focus changes and
reconnect attempts. Recovery clears it.

- **Automation paused** means an armed backend cannot proceed.
- **Game data unavailable** can appear at startup or while disabled.
- **Live display unavailable** affects independent presentation reads only.

Required state failures prevent input and can cause reconnection. Optional
failures usually affect only dependent rules. Capture the first reason and
whether it persists after loading or changing areas.

## Console tools

Packaged `--debug` runs read-only console diagnostics instead of the UI.

```powershell
.\poe-auto-flask.exe --game poe2 --debug --config-dir C:\path\to\profiles-root
```

```sh
./poe-auto-flask.AppImage --game poe2 --debug
./poe-auto-flask.AppImage --game poe1 --debug --nearby
```

The launcher supplies the host profile root. Specify it for manual comparisons.
PoE1 `--nearby` adds a census and boss changes. PoE2 debug includes vitals,
flasks, effects, Rage, nearby data and available Combo readings.
CPU is relative to one logical core. Scan wall time includes read latency.

For actual automation logs **quit the GUI first**. The root console binary's
normal/auto mode can send input when armed and runs independently of the GUI
instance guard. The packaged GUI's `--auto` does not start this console.
Capture terminal output privately and redact before sharing.

## Input and focus

Check game focus, pointer position and physical Ctrl. Price-check overlays
can leave game focus intact. Ctrl pauses automation through 300 ms after
release. Tagged app output is excluded.

Backend and editor leases share one passive Windows listener. It retains only
requested inputs and stops on last release. Missed events invalidate state.
Keep Winit as the Raw Input owner. For unexpected release, compare [hold
start and continuation checks](CUSTOM_RULES.md#hold-a-channelling-skill).

## Live validation

Record a baseline with automation off, then one user-driven transition and
recovery. Compare the same skill, resource, area and timing. Refresh after
character or area changes. Record read-only results separately from actual
automation tests. Preserve useful private evidence before cleaning `target/`.
