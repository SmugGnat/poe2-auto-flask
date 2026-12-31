# PoE Auto Flask

A lightweight flask and skill automation app for **Path of Exile 1 and
Path of Exile 2**, available on **Windows** and **Linux through Steam Proton**.
Configure flask use, set up skill automation and create custom rules to suit
your character from a desktop UI.

## Features

- Life and Mana flasks with fixed or randomized thresholds, optional
  reaction delays, repeat intervals and Critical Life recovery.
- Utility and unique flask options, plus ready-made skill settings for PoE1.
- Custom skill, flask and input rules based on resources, buffs, nearby enemies,
  movement, held/pressed keys and more, with options suited to each game.
- Dry Run to check your rules and copy a report of the results.
- Profiles for different characters and builds.
- Live character status, adjustable UI scale and system tray support.

## Download

Get the latest build from the [Releases page](https://github.com/SmugGnat/poe2-auto-flask/releases).

| Platform | File |
| --- | --- |
| Windows x64 | `poe-auto-flask.exe` |
| Linux / Steam Proton | `poe-auto-flask.AppImage` |

The app checks GitHub for a newer stable release at startup and every 8 hours
while open. Click the blue update badge above the profile selector to open
the release page in your browser. Downloads and installation are manual.

### Windows

Download and open `poe-auto-flask.exe`. No installation is required.

### Linux / Steam Proton

Start the game through Steam, then open `poe-auto-flask.AppImage`.
Make it executable before the first launch:

```sh
chmod +x poe-auto-flask.AppImage
./poe-auto-flask.AppImage
```

The app automatically uses the running game's Proton setup.
If both games are running, choose one when launching:

```sh
./poe-auto-flask.AppImage --game poe1
```

Use `--game poe2` for Path of Exile 2. The same options are available on Windows.

## Getting started

1. Start your game and open PoE Auto Flask.
2. Select or create a profile on the **Profiles** page.
3. On **Flasks**, edit the fixed percentages or click **Life** or **Mana**
   to expand [advanced recovery options](docs/PROFILES.md#advanced-recovery).
4. Use **Skills** for PoE1 presets, or **Rules** to create your own automation
   for either game. Check that skill keybinds match your in-game bindings.
5. Click **Save**, return to the game and press **F11** to enable automation.
   Press it again to disable automation.

Automation starts disabled. It pauses when the game loses focus, while you
are in town or while your character is dead. After switching profiles,
press the shortcut again to enable automation for the selected profile.

Open **Settings** from the Auto Flask menu to change the enable/disable
shortcut, UI scale, tray preference or whether automation is allowed in hideouts.
Closing the window sends the app to the tray by default; choose **Quit** to exit.

## Custom rules

Use **Rules** to decide when a skill, flask or generic input should be used.
Combine conditions in groups that require **All** or **Any** to match, then
choose **Cast Skill**, **Use Flask** or **Input** for the action.

For example, a rule can use a skill when Life is below a threshold and enemies
are nearby, or summon a minion when none of that type are present. Available
conditions depend on the selected game.

Enable individual rules and save your profile. Drag the six-dot handles on
Rules or Profiles to reorder entries. Moves save immediately. The first
eligible rule in the list takes priority.
Use **Dry Run** to see which conditions pass or fail before enabling automation.
**Copy Report** lets you share the results when troubleshooting.

See the [custom rules guide](docs/CUSTOM_RULES.md) for conditions, examples
and game-specific options.

## Build from source

Install Rust through `rustup`; the repository selects its required toolchain.
Run the following commands from the repository root.

### Windows application

Requires Windows x64 and the Visual Studio C++ build tools.

```powershell
cargo build --locked --release --manifest-path app-ui/Cargo.toml --target x86_64-pc-windows-msvc
./scripts/package-windows.ps1
```

The packaged application and license notices are written to
`dist/poe-auto-flask.exe` and `dist/LICENSES.txt`.

### Linux AppImage

Build the launcher on Linux:

```sh
cargo build --locked --release --manifest-path linux-launcher/Cargo.toml
```

Copy the Windows application's `poe-auto-flask.exe` and `LICENSES.txt` into
`windows-artifact/`, then package the AppImage:

```sh
bash scripts/package-appimage.sh windows-artifact \
  linux-launcher/target/release/poe2-auto-flask-linux-launcher \
  dist/poe-auto-flask.AppImage
```

Development builds are also available from the repository's **Build** workflow
on `develop`. For contributor checks and project organization, see the
[development guide](docs/DEVELOPMENT.md) and [source layout](docs/SOURCE_LAYOUT.md).
The [build and release guide](docs/BUILD_AND_RELEASE.md) covers contributor
validation, cross-compilation and packaging in more detail.

## License

Licensed under **GPL-3.0-only**. See [LICENSE](LICENSE) and
[acknowledgements](ACKNOWLEDGEMENTS.md). Packaged builds include dependency
and font licenses in `LICENSES.txt`.

PoE Auto Flask is an unofficial third-party project.
