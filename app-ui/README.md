# PoE Auto Flask UI

This is the production Rust/Slint settings UI, compiled into the same Windows
executable as the automation backend. Linux packages that executable in an
AppImage and runs it through the selected game's active Steam Proton.
This file is the UI architecture and behavior reference.
Start at the [development guide](../docs/DEVELOPMENT.md) for a new task;
[Source layout](../docs/SOURCE_LAYOUT.md) maps backend ownership and
[Debugging](../docs/DEBUGGING.md) separates UI, reader and automation failures.

## Runtime ownership

| Component | Responsibility |
| --- | --- |
| Slint main thread | Presentation, settings drafts, profile operations, window and tray |
| Automation thread | Existing game readers, input, safety gates and 100 ms decision loop |
| Status bridge thread | Coalesced backend status and demand-driven read-only telemetry |
| Rule inspection worker | On-demand catalogs and Dry Run, with one replaceable pending request |
| Instance listener | Waits for a second launch to request window restoration |
| Native Linux launcher | Discovers the live Proton environment and launches the Windows app |

`poe2-auto-flask` is a shared Rust library. `BackendHost` starts the backend
with bounded Rust channels (eight status snapshots and eight commands).
Statuses contain owned data without sharing backend or UI handles. Full status
queues retain the latest pending state for later delivery. The UI coalesces
notifications to avoid an event-loop backlog. There is no separate helper
process, IPC service, webview or native Linux frontend.

The backend remains authoritative for connection and automation. The UI
persists settings through the same `ProfileStore` and validators used by the
backend; its existing once-per-second configuration check applies changes.
UI telemetry never authorizes input or blocks the automation loop.

## Presentation and editing

Slint **1.19.0** is pinned alongside `slint-build`; all crates use the root
Rust **1.100.0** toolchain. The Linear-inspired UI uses opaque charcoal
surfaces, restrained blue accents and bundled Inter Variable. The same blue
icon is used by the sidebar, tray, Windows executable and AppImage.

- **Flasks:** Life/Mana recovery, PoE1 utility selection and Writhing Jar.
- **Skills:** shown for PoE1 only; alphabetical presets for Bladefall of Trarthus, Blood Rage,
  Bone Offering, Convocation, Focus, Immortal Call, Molten Shell, Spirit Offering
  and Steelskin.
- **Profiles:** creation at the top, active selection and Rename / Duplicate /
  Reset / Delete menus. Reset confirms inline and restores backend defaults.
  The last profile for each game is protected.
- **Settings:** profile-specific Enable in hideouts, plus the app-wide
  Enable / Disable Key, UI Scale and Close to system tray preferences.
- **Auto Flask menu:** Settings and Quit. The tray offers Open, Settings and Quit.
- **Rules:** above Profiles in navigation; profile-owned rule list and a
  full-panel editor with condition groups, actions and a copyable Dry Run report.

Enabled skill headers have a muted disclosure arrow. Clicking the name or
header space folds or unfolds options without disabling the skill or changing
its draft. The toggle stays independent; enabling a skill opens its options.
Fold state saves immediately under `[ui.skills]` in `settings.toml`, so it
survives restarts without changing the automation profile or its dirty state.

Skills defaults to the supported presets detected on the current PoE1
character, including skills on cooldown and presets with automation off.
Use **Show all** to edit a preset the character does not currently have.
The full catalog is also available when detection is unavailable. Detection
runs on the existing read-only telemetry poll while the Skills page is
visible. The displayed list stays in place during unsaved edits and refreshes
after Save or Discard. Removing a skill from the character preserves its
profile settings and fold state. Match each preset's keybind to the game.

Immortal Call, Molten Shell and Steelskin offer Maximum Life and Maximum
Shield percentages. Either can trigger the skill, with Life taking priority.
Shield defaults to 0% (off) and is ignored if the character has no Shield pool.
Hover its label for guidance. Existing Guard effect, cooldown and shared
attempt checks apply to both triggers.

Focus appears when the character has the gear-granted skill. Either its Life
or Shield threshold can trigger it. Set either threshold to 0% to turn that
condition off. At least one threshold is required when Focus is enabled.

Profile changes appear in a **Save / Discard** footer on every page. Invalid
or unsaved drafts block profile switching. Selecting another utility first
captures the current utility's draft and then loads that utility's own state.
Recognized profile fields unexposed by a control survive saves. Stale profile revisions are
rejected rather than overwriting external edits. Creating a profile activates
it; duplicating another profile leaves the current selection unchanged.
Reset changes automation settings, preserving the profile's identity and
global preferences.

Numeric inputs filter invalid text and use the shared backend range checks
when saved. Skill and custom rule keybind fields record letters, digits,
F1–F12, Right Click or Middle Click with one optional Ctrl, Shift or Alt
modifier. Numpad digits are normalized to digits. Click the field before
recording a binding. Mouse actions require the pointer over the focused
game window. The app-wide automation key is a single letter, digit or
F1–F12, defaulting to F11.
Changing that key or the active profile disables automation until a fresh
press in the focused game.

Nearby sliders cover **1–150 grid units**, default to **60**, and gently snap
around 60 and 100. The hovered/dragged thumb grows and displays its value in a
tooltip. Selectors stay inside the window and show up to eight options, or
seven results plus the search field in searchable pickers. They keep the
current choice visible and support keyboard navigation. Only the
hovered/navigated choice is highlighted; the selected choice has a check.
Enabled flask/skill names use the relevant PoE colors. Animations are limited
to brief opening and interaction transitions.

Rules adds opt-in, profile-owned skill, flask and input actions with condition groups
and a read-only dry run. Edit Rule uses the main panel and keeps drafts when
you return to the list. The condition picker hides entries unsupported by the
selected game. Nearby Enemies can count only enemies with or without a selected
buff/debuff; its searchable picker retains captured enemy effects for the session. See [Custom rules](../docs/CUSTOM_RULES.md) for conditions and
per-game availability.

New rule names start empty with placeholder text. Adding a condition does not
immediately flag its unfinished fields. Save and Dry Run validate the draft;
the fixed error banner remains below the header while scrolling, and affected
fields are highlighted. Errors identify Group and Condition rather than legacy
branch/row implementation terms. Fixing a field clears its relevant error.

The rule list uses an Enabled badge: green when both the rule and master switch
are on, muted when the master is off. It is independent of automation arming.
Pickers use distinct Hotbar (PoE2), Active, Seen and Known badges. Captured
names are suggestions, not live condition results. Searchable popups size to
their current results and retain their opening direction until dismissed.
Dry Run uses uniform Pass/Fail/N/A badges and separates conditions from action
readiness and relevant reader details. Copy Report produces shareable text.

Input conditions share Down / Up / Held / Pressed / Released choices across both
games. Held defaults to 500 ms; Pressed uses an empty/zero duration for a single
press event, or a positive recent-press window. The recorder supports standard
keyboard keys, modifiers/chords and five mouse buttons; an adjacent list also
allows selecting keys such as Esc. Input outputs tap through the existing
validated dispatcher without skill/flask readiness checks.

Cast Skill exposes **Hold**, off by default, for detected channelling skills.
It is persisted per action. Detection and Dry Run run on the inspection worker;
Slint only displays the classification. Saved Hold remains visible without a
live classification so it can be turned off. Changing the selected skill or
action type clears Hold. See the custom rules guide for channel conditions,
exclusive scheduling, release gates and the 30-second limit.

Owned Entity Count exposes an optional **Distance** toggle, comparison and
grid-distance field. Off preserves the existing count without position reads.
On counts only matching living, awake deployments that pass the distance
comparison, scoped to the selected Source Skill when provided. Each game
retains its own entity and position readers; missing positions remain unavailable.

The editor owns a process-scoped input-preview lease for the selected draft.
It can retain gameplay input while the game covers the open editor, with no
Slint updates. Leaving the editor, minimizing or closing releases this lease.
Backend leases for enabled Input conditions remain independent. One passive
Windows listener runs outside Slint; notifications do not run game reads or
suppress input. Winit keeps ownership of its Raw Input registration. Dry Run
can show a dated last-game sample but cannot use it to authorize input.

The inspection worker reuses a separate read-only session for the selected
game process. Requests replace pending work rather than starting new threads.
Changes to the draft, selection or visibility invalidate outstanding results.
Minimizing clears queued work; an already running bounded read can finish
without updating the hidden UI. The worker waits without polling when idle.

## Sidebar data

The compact sidebar contains the quick profile selector, connection and
automation indicators, optional character name, Life/Mana/Shield and area.

- Game text reports connection health. Its tooltip describes connection/errors.
- The dot is green when automation is enabled and red when disabled. Its
  tooltip owns temporary focus/area pause reasons and shortcut information.
- Successful settings acknowledgements remain internal; errors are displayed
  when action is needed.
- Failed automation/state reads retain their detailed reason in the status
  tooltips immediately. After two seconds, a compact amber warning identifies
  **Automation paused** or **Game data unavailable**. Reconnect reports retain
  the initial failure so a generic retry cannot hide the original cause.
- Independent presentation failures use **Live display unavailable** and never
  report that automation stopped. Recovery clears the warning. The automation
  dot continues to show the enabled/disabled setting, including while paused.
  Focusing the UI preserves unresolved backend failures for inspection.
- Vitals use unreserved maxima and comma grouping, such as `4,364/4,364`.
  Verified absent Shield displays `0/0` in either game; unavailable data uses
  a dash. A zero maximum has no defined percentage in rule conditions.
- Character names are shown for either game when the current player can be verified.

The bridge opens an independent read-only session through the validated game
adapters and samples at most **twice per second while visible**. Failed reads
clear telemetry, with slower retries after attach/read failures. The name is
validated against the current player before display. A name failure
omits only the name. Game data is interpreted by the backend, outside `.slint`.

## Hidden/minimized lifecycle

`Presentation` owns the editor's two-second metadata/geometry timer. Profile
draft notifications update dirty state immediately, independently of that
timer. When hidden, minimized or fully covered by the selected fullscreen game:

- Stop editor refresh and live sidebar telemetry.
- Cache backend status without scheduling Slint updates.
- Dismiss menus/tooltips and stop tooltip timers.
- Continue the independent automation thread and explicit shutdown handling.

Restore requests fresh backend data, reconciles external files and restarts
the editor timer without discarding unsaved drafts. A visible UI on another
monitor continues to display live data. While an open window is covered by
PoE2, the read-only bridge can still collect buff names for the Rules editor
with automation disabled. It stops this capture on minimize or close to tray.

Normal launch is a Windows GUI program without a console. `--debug` attaches
a console (or allocates one if needed) and runs existing read-only diagnostics
instead of starting the UI. Explicit Quit requests backend shutdown and waits
for completion. Closing hides to the tray by default; that preference can be
disabled. Native Windows waits/reconnects; under Proton the app exits with
the game so Steam can release the session. One instance is allowed per
configuration directory; a second launch restores the existing window.

## Storage and window behavior

The shared profile root is `%APPDATA%\poe2-auto-flask\` on native Windows,
and `$XDG_CONFIG_HOME/poe2-auto-flask/` or `~/.config/poe2-auto-flask/` on
Linux. `--config-dir PATH` takes precedence over `POE2_AUTO_FLASK_PROFILE_DIR`.
The launcher maps the host root through Wine's Z: drive. Manual Proton
launches can discover inherited HOME/XDG paths; if unavailable, supply the
root explicitly rather than creating a second store inside the prefix.
See [Profiles](../docs/PROFILES.md) for schema and migration.

Global preferences and last normal window placement live in **settings.toml**:

```toml
[ui]
hide_to_tray_on_close = true

[ui.window]
x = 120
y = 160
width = 780
height = 552
```

**Settings → Window → UI Scale** applies to both games after quitting and
reopening Auto Flask. **System** follows the scale reported by Windows or
Proton. Fixed values set an absolute app scale. An explicit
`SLINT_SCALE_FACTOR` environment override takes priority.

Placement saves only when changed, using the profile store's atomic replacement
and external-edit protection. It is independent of profile Save/Discard and
does not disable automation. An existing `window-state.toml` is imported only
when no valid placement is already stored; it is removed after the settings
save succeeds. No new standalone window-state file is created.

The first window is centered on the available monitor. Saved placement is
clamped to a currently available monitor. Minimized/maximized geometry does
not replace normal geometry. Where positioning is unavailable, preserve saved
coordinates and update size only.

The default renderer is Winit software. `--renderer=femtovg` is available for
comparison; software avoids the uneven glyph rasterization seen under Proton.
The native window is opaque and borderless. Before its first show on Windows,
placement, rounded region and a dark native background-erasure handler are
prepared while the HWND is hidden. This avoids exposing the default backing
surface before Slint's first visible frame. Rounded regions do not request
a separate synchronous native repaint. Win32 regions provide rounded corners
under Proton without requesting a transparent alpha surface.
On native Windows the main window clears the Win32 caption style so the
system title bar cannot paint over Slint's custom header. It also suppresses
native frame painting during activation changes while forwarding focus
notifications to Winit. The Wine/Proton frame behavior remains separate.
Activation invalidates the full client area once. A Wine-only stacking
workaround adjusts our UI beneath the backend-selected foreground fullscreen
game without activating either window; it does not change the game's window.

**Known issue:** returning through Alt+Tab under Proton/KWin can leave parts
of the UI undrawn. Taskbar/tray activation or minimizing and restoring redraws
correctly. The cause remains unconfirmed.

The Windows and Proton tray icon uses a native-size image from the executable.
Its context menu uses the same Slint rows, font and scale as the main window.
It opens beside the tray pointer. When focused, it dismisses on Escape or
loss of focus.
Open and Settings restore and activate the main window.
Occasionally Proton requires another right-click before the menu appears;
this minor focus issue remains unresolved and is distinct from restoration.

## Source files

| File | Responsibility |
| --- | --- |
| `ui/main.slint` | Pages, shared controls, menus, tooltip state, tray |
| `src/main.rs` | Editor drafts, callbacks, persistence, presentation lifecycle |
| `src/input_ui.rs` | Broad rule-input recording and key/button formatting |
| `src/skill_names.rs`, `data/*-skill-names.tsv` | Per-game names, aliases, attribute colors and catalog entries |
| `src/rules_ui.rs` | Rule drafts, selection, validation and on-demand previews |
| `src/rules_ui/inspection.rs` | Bounded inspection queue and reusable read-only reader |
| `src/backend_host.rs` | Automation worker lifetime, status bridge, telemetry formatting |
| `src/desktop.rs` | Console attachment, instance event/mutex, Win32 repaint/stacking |
| `src/tray.rs` | Notification icon and tray menu actions |
| `build.rs` | Slint compilation, Windows icon and version resources |
| `../src/runtime.rs` | Owned backend snapshots and bounded command/status channels |
| `../src/telemetry.rs` | Independent presentation-only reader |
| `../src/profiles.rs` | Durable profiles, global preferences and atomic/conflict-safe saves |

Short unit suites stay at the end of their module; longer suites live in child
`tests.rs` files. See [development conventions](../docs/DEVELOPMENT.md).

## Build, packaging and validation

See the [root build instructions](../README.md#build-from-source) for a short
source-build guide and [Build and release](../docs/BUILD_AND_RELEASE.md) for
formatting, Clippy, both Windows test suites, launcher checks and isolated
Proton execution.
Use the official Slint skill for `.slint` work; compile and inspect a render
after UI edits. Non-release builds retain compiler metadata for click-level
Slint regression tests. Release builds omit that test metadata.

The local Windows executable is
`app-ui/target/x86_64-pc-windows-msvc/release/poe2-auto-flask-ui.exe`.
Build and Release package it as `poe-auto-flask.exe`. The
`poe-auto-flask.AppImage` bundles the same executable.
The launcher maintains a host-side copy and uses `proton runinprefix`.
Desktop launch has `Terminal=false`; only explicit `--debug` opens a terminal.

All three lockfiles are versioned and workflows use `--locked`. The root Cargo
package supplies the Settings version and Windows file/product versions.
Packaging includes project/dependency licenses, Slint's license directories,
the Inter font license and version-specific supplements under
`../packaging/licenses/`.

Local validation includes Rust tests under isolated Proton, Linux launcher
and desktop launch-routing tests, release cross-builds and AppImage assembly.
User live PoE1/Proton testing confirmed profiles, settings, status/name data,
automation, tray/minimize behavior and the fullscreen click-through fix.
User live PoE2 testing also covers resource/buff reads, skill counters, hotbar
readiness, command skills, owned entities, movement and custom flask/skill
actions. Coverage depends on the characters available; it does not establish
support for every skill or encounter. Performance is assessed externally by
the user after the final build.
