# Build-size review

Historical local comparison on 2026-12-11, using the then-unreleased PoE2
development work based on version 1.1.2. These are not current artifact sizes.
No size experiment has been adopted in the production manifests.

## Measured candidates

All builds use Rust 1.100.0, Slint 1.19.0 and the same resolved dependency
versions for Windows x86-64. Release settings are thin LTO, one codegen unit,
abort-on-panic and stripped symbols. The normal build uses optimization level
3 and includes software plus optional FemtoVG rendering. The AppImages include
the same Linux launcher, artwork and complete license notices.

Experiments use separate temporary manifests and saved outputs, reusing the
local dependency build cache. The production artifact is preserved separately.

| Candidate | Windows EXE, bytes | AppImage, bytes | Reduction: EXE / AppImage |
| --- | --- | --- | --- |
| Normal build | 19,849,216 (18.93 MiB) | 9,734,648 (9.28 MiB) | 0.0% / 0.0% |
| Application code optimized for size | 17,411,584 (16.60 MiB) | 8,964,600 (8.55 MiB) | 12.3% / 7.9% |
| Software renderer only | 19,060,224 (18.18 MiB) | 9,394,680 (8.96 MiB) | 4.0% / 3.5% |
| Both changes combined | 16,638,464 (15.87 MiB) | 8,628,728 (8.23 MiB) | 16.2% / 11.4% |

The size candidate changes only these application-package overrides in the
UI manifest; third-party dependencies remain at level 3:

```toml
[profile.release.package.poe2-auto-flask-ui]
opt-level = "s"

[profile.release.package.poe2-auto-flask]
opt-level = "s"
```

This is the best measured candidate that retains both renderers, the original
font, all artwork and all backend features. It needs runtime validation before
adoption because compiler optimization can change execution speed. No CPU or
latency benchmark was run; the user will assess performance externally.

The software-only experiment removes `renderer-femtovg` from Slint's features.
The default renderer and artwork stay the same, but the optional
`--renderer=femtovg` mode is no longer supported. Its smaller saving makes it
a lower-priority candidate. It was cross-built for size comparison, not approved
as a replacement distribution or fully runtime-tested.

The combined build was measured separately: its savings are 16.2% for the EXE
and 11.4% for the AppImage. The independent percentages cannot simply be added,
because optimization and linking interact. Both combined changes remain
experimental; runtime performance has not been measured.

## Other potential work

| Work | Expected effect | Assessment |
| --- | --- | --- |
| Compare full LTO or `opt-level = "z"` | Unknown until built; may improve or worsen either size | Follow-up experiment only. Preserve checks and compare runtime behavior before adoption. |
| Narrow unused third-party features | Potentially useful where they pull in entire subsystems | Inspect the resolved feature graph first. Slint already disables defaults, and the instruction decoder already enables only the required decoder/instruction-info features. |
| Font subsetting | Some fraction of the 879,708-byte Inter input file; actual linked saving unmeasured | Lower priority. Preserve weights, shaping and character-name coverage. Replacing the variable font with multiple static weights can increase size. |
| Asset compression or deduplication | Small for the current artwork | The brand SVG is 279 bytes, the AppImage PNG is 4,738 bytes and the multi-resolution Windows icon is 57,038 bytes. Keep the existing quality and DPI variants. |
| Additional packaging compression | Download-size benefit only; no reduction in mapped executable code | AppImage already compresses the payload. Measure changes against startup/extraction cost and launcher compatibility. |
| Remove tests, reorganize files or shorten source | No useful release-size saving | Unit tests are excluded from release; unused code is already subject to linking/LTO. Organization work is for maintainability. |
| Strip more runtime validation or remove notices | Unacceptable tradeoff | Preserve read-only safety, stale-state rejection, recovery and required dependency licenses. |

The normal executable's raw PE sections are approximately 12.96 MiB of code,
5.65 MiB of read-only data and 0.31 MiB of remaining sections. That breakdown
does not attribute bytes to individual dependencies; a linker-map analysis
would be needed before targeting a particular library.

`LICENSES.txt` is about 3.42 MiB uncompressed and is already compressed inside
the AppImage. Its coverage is required, so it is not a removal candidate.

## Delivery at the time of comparison

The local test EXE and AppImage use the normal production feature set and
optimization settings. Formatting, Clippy, backend/UI/launcher tests, launch
routing, release cross-builds and AppImage assembly were checked separately
from these experiments. The size candidates remain temporary comparison
artifacts. No release version, tag, branch or CI workflow was changed.

Use [Build and release](BUILD_AND_RELEASE.md) for current packaging and
validation. Recheck the effective manifests before considering an experiment;
these measurements do not authorize changing production optimization or features.
