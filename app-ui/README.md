# PoE Auto Flask UI

The production Windows executable links Slint and the Rust backend directly.
Linux runs the same executable through Proton.

## Source files

| Path in `app-ui/` | Responsibility |
| --- | --- |
| `ui/main.slint` | Pages, controls, popups, tooltips and tray menu |
| `src/main.rs` | Editor, callbacks, profiles, placement and presentation lifecycle |
| `src/updates.rs` | Stable release checks and browser handoff |
| `src/rules_ui.rs` | Rule drafts, selection, validation and reports |
| `src/rules_ui/inspection.rs` | Read-only picker and Dry Run worker |
| `src/input_ui.rs` | Key and mouse recording |
| `src/skill_names.rs`, `data/*-skill-names.tsv` | Catalogs, names and colors |
| `src/backend_host.rs` | Backend lifetime, status bridge and telemetry formatting |
| `src/desktop.rs`, `src/tray.rs` | Console, instance guard, window behavior and tray actions |
| `build.rs` | Slint compilation, icon and version resources |

## Threads and ownership

Slint owns the main thread. `BackendHost` starts the automation thread.
Exchange owned snapshots and lifecycle commands via bounded Rust channels
(eight entries each). Retain the latest pending status on overflow. Coalesce
UI notifications. Keep one automation loop in process.

The status bridge uses an independent read-only session for presentation.
It cannot block automation or authorize input. The rule inspection worker
has its own session and one replaceable pending request. Invalidate results
on draft, selection or visibility changes. The worker waits when idle.

## Visibility and shutdown

| State | Behavior |
| --- | --- |
| Visible | `Presentation` checks files and geometry every two seconds. Sidebar polls at most twice a second. |
| Covered by selected fullscreen game | Suspend presentation. An open PoE2 window can still capture buff names with automation off. An open rule editor can retain gameplay input for preview. |
| Minimized or in tray | Stop presentation timers, telemetry, preview leases and picker capture. Clear queued inspections. Discard late results. |
| Restored | Refresh status and files, restart timers and preserve unsaved drafts. |

During suspension, dismiss popups and tooltips, cache backend status without
scheduling Slint updates and continue automation, its input leases and shutdown
handling. A visible second-monitor window stays live.

Close hides to tray by default. Quit stops and joins the backend.
Native Windows waits for reconnection. Under Proton exit with the game.
A second launch with the same configuration directory restores the first GUI.

## Controls and layout

Use opaque charcoal surfaces, restrained blue accents, bundled Inter and
the shared app icon. Keep opening and hover animations brief. Use the shared
51 px collapsed card height and 8 px gaps. Use the pointing hand on clickable
controls, the text cursor for editable fields and the standard arrow on
information icons and other tooltip-only areas.

Rules and Profiles share a pinned creation bar and a list of separate cards.
New entries and copies append at the bottom. Drag the six-dot handle or
focus it and press Up or Down. The lifted row follows the pointer in both
directions. Only the vertical position determines the drop slot. Escape
cancels a drag. Reordering saves immediately. Keep the active profile and
any unrelated draft fields intact.
Disabled rules stay at 50% on hover. Only the individual control under the
pointer highlights. Inactive profiles dim to 60% and brighten on hover.
The active profile keeps a muted blue background and its Active badge.
Both lists use a vertical three-dot menu. Keyboard focus restores full
contrast. Dropping an inactive profile dims it until the pointer leaves
and re-enters. The arrow keys still follow the moved row. Add bars share the enabled card colors and change only their fill on
hover. The info icons belong beside the page titles.

The Rules and Profiles grips use Slint's standard move cursor. Windows
supplies the four-arrow cursor and Proton handles its Linux mapping.

- Dropdowns fit inside the window. Show up to eight rows or seven plus search.
  Shrink to results without flipping direction while open. Keep the checked
  selection visible. Highlight only hover or keyboard navigation.
- Nearby sliders span 1–150 grid units, default 60. Snap gently near 60 and
  100. Show the value above the enlarged thumb on hover or drag.
- Filter numeric input while editing and apply backend bounds on save.
  Skill bindings accept letters, digits, F1–F12, Right/Middle Click and one
  optional Ctrl, Shift or Alt. Normalize numpad digits for skills. Preserve
  distinct numpad keys for [Input](../docs/CUSTOM_RULES.md#input-conditions).

## Profile editing

Use the shared [profile store](../docs/PROFILES.md#save-and-reload).
Update the Save / Discard footer immediately on all pages. Block profile
switching with invalid or unsaved changes. Create activates the new profile.
Duplicate keeps the current selection. Confirm Reset inline and protect the
last profile per game. Place creation above the list.

The Flasks page uses independent Life and Mana cards for both games. Edit
the fixed threshold from the header or expand the card for random thresholds,
reaction delay and repeat interval. Each advanced option dims when off.
Its switch stays usable while the parent flask is enabled. Turning an option
on reveals its values between the label and switch. Critical Life has one
threshold. Its info icon stays beside the label even when the option is
off and explains the early use and reset. Recovery switches match the
Rules page styling and support Tab navigation and Space or Enter to toggle.
Random Threshold replaces the fixed field with a range and can show the
current sample for the active saved profile. The header arrow brightens
only while its card is expanded. Keyboard focus has a separate outline.
Card folds are stored immediately in `settings.toml`. Use Save or Discard for recovery settings.

Capture the current utility draft before switching to another flask.
Hide Skills navigation for PoE2. PoE1 lists alphabetical presets detected
during visible Skills telemetry, including disabled and cooling-down skills.
Show all on request or failed detection. Freeze the list during unsaved
edits. Preserve hidden settings. Enabled headers collapse separately from
the toggle. Enabling expands options. Persist fold state immediately in
`settings.toml` without dirtying the profile.

## Rule editor

Rules sits above Profiles. Each switch controls a single rule. The header
counts enabled rules in the current draft. Legacy profiles with the group
disabled start with every switch off. The pencil opens the editor with all
conditions collapsed. Select a condition to edit it. A new rule starts with
its first condition expanded. Back keeps the draft. New names use an empty
field with placeholder text. Keep group
and condition errors below the header while scrolling. Highlight the field,
avoid premature errors for new empty inputs and clear corrected errors.
Save and Dry Run validate the draft. Report badges use equal widths.

Filter unsupported choices by game. Keep picker history separate from live
data. Show Hold for detected channels or an existing saved Hold, including
offline. Changing skill or action type clears it. See [rule behavior](../docs/CUSTOM_RULES.md).

### Skill names and colors

Use the granted skill ID when available in PoE2. Preserve older action IDs.
For unknown IDs use readable casing and neutral text. Catalog colors describe
presentation only. To refresh a catalog, run
`python3 scripts/update-skill-catalog.py Gems.lua --source SOURCE_URL`
from the repository root with that game’s Path of Building export. Save
stdout to the matching `app-ui/data/*-skill-names.tsv`.

## Sidebar

A background worker checks the GitHub latest release endpoint at launch
and every 8 hours. A newer stable version reveals a badge above the profile
selector. It opens the fixed GitHub release page in the default browser.
Network errors are silent.

Game text indicates connection. The dot indicates armed state, including
during temporary pauses. Keep pause reasons and shortcut information on
the dot tooltip. Suppress routine save acknowledgements. See [read failures](../docs/DEBUGGING.md#failures-and-recovery).

Verify player identity before displaying a name. A failed name read omits
only the name. Show unreserved maxima with comma grouping (`4,364/4,364`),
verified absent Shield as `0/0`, unavailable data as a dash. Clear stale
telemetry and back off after failures.

## Window and tray

Hover over the info circle beside UI Scale for scaling options and the
restart reminder. System follows Windows/Proton DPI. Changes apply on restart.
`SLINT_SCALE_FACTOR` overrides both. Center the first window. Clamp restored
placement to an available monitor. Persist normal physical geometry only.
Preserve coordinates if positioning is unavailable.

Use Winit software by default for consistent Proton glyphs. Keep
`--renderer=femtovg` available. Prepare the hidden HWND with dark background
erasure, placement and a rounded region before showing. Avoid transparent
surfaces and synchronous region repaints. Invalidate once on activation.

- Native Windows clears caption styling and suppresses native frame painting
  on activation changes while forwarding focus to Winit.
- Wine places only our UI below the selected foreground fullscreen game,
  without activating either window. Preserve this click-through fix.
- The tray uses a native-size executable icon. Slint draws the scaled menu
  beside the pointer. Escape or focus loss dismisses it. Open and Settings
  restore and activate the main window.

Known Proton issues include occasional repeated right-clicks for the menu
and incomplete Alt+Tab redraw under KWin. Taskbar/tray activation or
minimizing and restoring redraws the window.

## UI verification

Use the official Slint skill for Slint and Rust integration. Follow
[UI checks](../docs/BUILD_AND_RELEASE.md#ui-verification). Non-release builds
retain compiler metadata for click tests in `src/tests.rs`. Release builds omit it.
