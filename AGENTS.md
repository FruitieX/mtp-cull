# mtp-cull

Photo culling and import tool for cameras over MTP and local folders (egui + wgpu).
[README.md](README.md) covers usage, build and shortcuts;
[docs/direct-mtp-culling.md](docs/direct-mtp-culling.md) the worker and import
behaviour; [docs/performance.md](docs/performance.md) measurements and repeatable
checks; [docs/windows-packaging.md](docs/windows-packaging.md) and
[docs/linux.md](docs/linux.md) the platform specifics.

Checks: `cargo fmt --all -- --check`, `cargo test --locked --all-targets`,
`cargo clippy --locked --all-targets -- -D warnings`. Set `MTP_CULL_DATA_DIR` to
isolate settings, presets and staging during development, and run the UI smoke
harness (`ui_smoke.rs`) only against fixtures with their own output and database
directory.

## Modules

| File | Responsibility |
| --- | --- |
| `cli.rs`, `commands/` | Command-line arguments and the list/copy subcommands; no subcommand starts the UI |
| `app.rs`, `app/actions.rs`, `app/sources.rs` | UI orchestration, review commands and source events |
| `app/toolbar.rs`, `app/workspace.rs`, `app/dialogs.rs`, `app/tasks.rs` | Controls, burst layout, filters, history, settings and diagnostics |
| `app/import_dialog.rs`, `app/preflight.rs` | Import choices and read-only destination checks |
| `app/playback.rs`, `media.rs`, `mtp_worker/video.rs` | Local and camera thumbnails, FFmpeg and on-demand playback |
| `ai.rs`, `ai/comparison.rs`, `app/ai_dialog.rs` | Vision requests, pass scope, confidence filtering and suggestion review |
| `theme.rs` | Dark palette, shared spacing, grouped controls and panel styling |
| `review.rs` | Metadata index, pairing, linking, decisions and undo/redo |
| `review_commands.rs` | Configurable command registry, exact shortcut matching and conflicts |
| `review_store.rs` | SQLite settings, decisions and comparison resume state |
| `recent_sources.rs` | Bounded source history and fresh device/path resolution |
| `import_presets.rs`, `preset_ui.rs` | Preset config file (user-owned JSON in the config dir) and its editor |
| `quick_import.rs`, `transfer_progress.rs` | Preset copy state machine, progress, speed and ETA |
| `taskbar.rs` | Windows taskbar progress (ITaskbarList3); no-op elsewhere |
| `image_cache.rs` | Bounded decode pool, prioritized demand and CPU tier eviction |
| `viewer.rs` | Shared transforms, side-by-side/wipe/blink, GPU cache and ROI |
| `reel.rs`, `filmstrip.rs` | Transient batch selection, virtualized row/grid, navigation follow and context actions |
| `mipmaps.rs`, `mipmaps.wgsl` | WGPU mip pyramid generation, trilinear sampling and deferred texture retirement |
| `focus.rs`, `bursts.rs` | Gradient focus maps and optional capture/similarity groups |
| `photo_info.rs` | Capture details shown next to the open photo |
| `imports.rs`, `safe_copy.rs` | Local import worker and verified no-clobber copies |
| `mtp_file.rs` | MTP object types |
| `mtp_worker/runtime.rs` | Single-device scheduling, generations, progress and cancel |
| `mtp_worker/indexing.rs`, `planning.rs` | Multi-folder shot grouping, pairing keys, cache keys and import destinations |
| `mtp_worker/staging.rs` | Persistent originals, manifests, hash checks and quota |
| `mtp_worker/windows.rs`, `linux.rs`, `unsupported.rs` | Native backends |
| `performance.rs`, `ui_smoke.rs` | Opt-in benchmark fixtures and native UI exercise |
| `windows_app.rs`, `build.rs`, `assets/` | Windows console lifetime, installer mutex, taskbar identity and branding |

## Keep these boundaries

- Camera handles live on the MTP worker; camera sources stay read-only.
- Imports use explicit selected asset IDs and check destination collisions
  (including case collisions) before writing.
- Keep atomic no-clobber writes and cached-JPEG hash verification.
- JPEG/RAW linking changes effective choices without overwriting independent RAW
  decisions. Media and decision filters only affect visibility.
- Metadata and source locators are not content identities. Missing camera
  timestamps must not inherit earlier decisions through opaque object IDs; stale
  camera folder IDs are never reused.
- Cleanup stays inside recognized application cache directories, protects the
  active session and never recursively deletes user paths.
- Current images stay pinned; UI code never decodes images or does camera IO.
  Running decodes finish at safe boundaries and obsolete results are discarded.
- Presets live only in their JSON file, never in the SQLite settings, and saves
  leave a malformed external file in place instead of overwriting it.
- Reel selection is separate from review decisions and import choices; batch
  decisions are one undo transaction.

## Non-obvious facts

- In multi-folder sessions files pair when both their path relative to their own
  selected folder and their pairing key (`pairing_pattern`, a regex over the stem,
  default `^[^.]+`) match. Single-folder sessions keep their folder ID as session
  key so earlier decisions and staging survive.
- egui-wgpu managed textures have one mip level even when mipmaps are requested,
  so smooth sampling registers native textures and builds the pyramid itself.
  Native texture retirement waits a frame so current meshes keep valid IDs.
- `scripts/build-windows.ps1` builds the SIMD variant (CMake/NASM, libjpeg-turbo
  matched to Rust's MSVC runtime); the default build is pure Rust. Keep the Inno
  Setup AppId stable.

## Not yet validated

- A full physical X-T5 session (200-500 pairs): enumeration, staging priority,
  disconnect/reconnect, cancellation.
- NAS import, interrupted-copy retry and byte-for-byte checks of imported originals.
- Real 1440p/high-DPI input-to-presentation and cold GPU-upload timings with
  camera JPEGs.
- Native Linux USB/udev and the Nix package.
