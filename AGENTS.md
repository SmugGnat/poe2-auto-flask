# PoE Auto Flask

One Windows Rust/Slint app for PoE1 and PoE2. Linux launches it through Steam Proton.

## Read by task

Start here. If the task is clear from source, skip additional guides.
Use `rg -n '^##' FILE` to locate the relevant section, then read that range.
Follow links only when needed. Avoid rereading unchanged material in a chat.

| Working on | Start here |
| --- | --- |
| Rust conventions, test placement, adding features | [Development](docs/DEVELOPMENT.md) |
| Finding code, scheduling, dispatch, Linux launcher | [Source layout](docs/SOURCE_LAYOUT.md) |
| Game behavior or readers | [PoE1](docs/POE1_SUPPORT.md) or [PoE2](docs/POE2_SUPPORT.md) |
| Rule logic, input, holds, examples | [Custom rules](docs/CUSTOM_RULES.md) |
| UI, editor, tray, window | [UI](app-ui/README.md) |
| Profiles, settings, migration | [Persistence](docs/PROFILES.md) |
| Reproduction, Dry Run, logs | [Debugging](docs/DEBUGGING.md) |
| Checks, packaging, CI, versions, release notes | [Build and release](docs/BUILD_AND_RELEASE.md) |
| Binary size experiments | [Measurements](docs/BUILD_SIZE.md) |

If `.local/development/` exists, use `HANDOFF.md` only to resume work,
`RESEARCH.md` for reader investigations and `ENVIRONMENT.md` for local tooling.
Keep detailed research and captures private there. Never force-add them.
Preserve useful evidence before cleaning build directories.

## Working rules

- Before editing, check branch, status and recent commits. Preserve local work.
  Use `develop` by default. Switch, commit, push, tag or publish only as authorized.
- Check relevant code and tests. Source wins. Keep changes scoped, update the
  affected guide and record pending work in the local handoff when present.
- Keep game readers separate and memory read-only. No injection, game writes,
  drivers, services or elevated app privileges. Reject stale or unknown data.
  Use validated dispatch and preserve focus, area, chat and other safety gates.
- Use only `proton runinprefix` with the game's live prefix.
- Use the official Slint skill for Slint files and their Rust integration.
  Compile and inspect a render for UI changes.
- Validate locally. Run relevant formatting, Clippy, tests and builds before
  pushing. Skip CI only when requested after local checks pass.
