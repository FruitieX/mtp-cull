# mtp-cull

Review camera JPEGs on the PC, choose the keepers, then copy their JPEG and RAW
originals to your NAS. Source files remain intact. A `copy` subcommand copies
from an MTP device without the UI.

## Run

For Windows, use the installer or extract the complete portable ZIP from a release.
The installer adds a Start-menu shortcut and an optional desktop shortcut, without
requiring administrator privileges. Both packages include the runtime DLLs and
application icon. See [Windows packaging](docs/windows-packaging.md) for building
packages, verification and release automation.

The SIMD release build is recommended for camera JPEGs. On Windows, install
Rust (the repository pins its toolchain), Visual Studio C++ build tools, CMake,
and NASM, then run:

```powershell
./scripts/build-windows.ps1
./target/release/mtp-cull.exe
```

Use a release build for photo review. Plain `cargo run` builds unoptimized code;
decoding and resizing camera JPEGs can then take long enough to look stuck.
Staged camera originals and review decisions persist, but decoded CPU/GPU
previews and thumbnails are rebuilt in memory after each launch.
Small previews appear first and sharpen as larger versions load. Resizing the
reel reuses its cached thumbnails until the requested size is ready. Comparisons
retain their available pixels while native images upload; focus overlays and
scores wait for full-resolution analysis.

Running the binary without arguments opens the UI, including when double-clicked
in Windows. UI launch closes its Explorer-created console; launches from an
existing terminal keep that terminal attached. Subcommands and `--help` run
without the UI.

A portable build using the current pure Rust `image`/`zune-jpeg` decoder needs
no CMake/NASM:

```console
cargo run --release -- ui
cargo run --release -- ui --source "C:/Photos/session" --raw-source "C:/Photos/RAW"
cargo run --release -- copy -d "Pixel 10 Pro" \
  -s "Internal shared storage/DCIM/Camera" -s "Internal shared storage/Pictures/Raw" \
  -p "P:/Photos" -v "V:/Videos" -r "Z:/Photography/Undeveloped"
```

Repeat `-s` to copy from several folders in one run.

Linux direct MTP setup is covered in [docs/linux.md](docs/linux.md). With CMake
and NASM available, use `cargo run --release --features turbo -- ui`.
Direct MTP supports Windows and Linux; local-folder review also targets macOS.
The MTP CLI commands support Windows and Linux through the same device worker.

## Review workflow

1. Open **Camera**, choose a device and folder, then start review. Ctrl-click
   further folders to review them together, e.g. a phone camera app that keeps
   RAW files in `Pictures/Raw` apart from `DCIM/Camera`. JPEG originals
   stage in the background, prioritizing the current image and its neighbors.
   Alternatively, open a local JPEG folder and optionally a separate RAW folder.
2. Mark images **Keep**, **Reject**, or **Unreviewed**. JPEG/RAW linking defaults
   to on: choosing a JPEG also chooses its matching RAW. Files pair when their
   folder relative to their own source folder matches and their pairing keys
   match. The key comes from the **Pairing pattern** setting, a regular expression
   applied to the file name without its extension (first capture group, otherwise
   the whole match). The default `^[^.]+` keeps the name up to its first dot, so
   `PXL_1.RAW-01.COVER.jpg` pairs with `PXL_1.RAW-02.ORIGINAL.dng`; an empty pattern
   pairs exact names only. Ambiguous pairs are flagged and excluded
   from import; missing companions are reported in the import summary.
   On Windows, photos protected (locked) on the camera start as **Keep** the first
   time a camera folder is reviewed; saved choices always take precedence.
3. Pin A and browse B. Use side-by-side, vertical wipe, or hold-to-blink comparison.
   Green/red/gray borders show Keep/Reject/Unreviewed in the viewer and filmstrip.
   **Settings > Review > Colourblind-friendly colours** switches decisions to
   blue/orange/gray and editing selection to white. Decision labels and button
   icons also distinguish states; the preference is remembered between launches.
   Both images share zoom and pan. 100% maps a source pixel to a physical screen
   pixel, including Windows scaling. Zooming out stops at Fit, and panning stops
   at the image edges, so zooming out recenters the photo. Alt-drag B for manual
   alignment. Each pane's label shows the capture date, shutter speed, aperture,
   ISO, focal length, exposure compensation and lens when the JPEG has EXIF data.
4. Open **Focus** and enable **Sharpness overlay** for native-resolution green peaking. Draw or create a shared
   comparison region to see both region scores. Adjust threshold and opacity.
   These are inspection aids; noise, texture and JPEG processing affect scores.
5. Open **Import**, choose JPEG/RAW/video destinations, date and album,
   and copy. It copies every shot marked Keep in the session; the filmstrip
   selection, the current image and the active filters do not narrow it.
   Videos default to selected and included. Import warns about unreviewed
   files and lets you jump to each media type before copying. Linked RAWs
   follow the JPEG decision.
   Each media type uses its own destination root: `root/year/date album/name`.
   **Destination preset** fills the roots and album from a saved import preset,
   preserving the session date and all review decisions. **Save as preset** opens
   the editor with these settings and the current camera filled in; give it a
   camera/photographer name and save. Saving returns to the import dialog.

The toolbar groups decisions, pin/swap, comparison mode, zoom and focus tools.
Media and decision filters sit above the filmstrip. **More** opens Settings,
keyboard help and the command palette. Settings has separate Review, Performance
and Shortcuts tabs; **Performance > Live diagnostics** shows cache and frame
statistics. The footer shows review counts and staging progress. **Retry previews**
appears only after a preview decode or camera staging failure. Decisions save
automatically.

The reel follows the active photo when navigating with the arrow keys. Ctrl-click
toggles photos in a batch; Shift-click selects a range (Ctrl+Shift adds a range).
Ctrl+A selects all visible photos without changing their decisions. **Keep**,
**Reject** and **Unreviewed** (Clear) apply to the batch as one undoable action.
A normal click or previous/next navigation returns to one photo. Blue outlines and
check marks show the editing selection; green/red/gray borders show decisions.
Filtering drops hidden photos from the editing selection. When comparison pane A
is active, decision commands apply to A instead of the reel batch. Import still
copies all Keep decisions, independently of the current editing selection.

Enable **Bursts** above the filmstrip (Ctrl+B) to mark similar shots with a
shared number and colored band in strip or grid view. Right-click a grouped
thumbnail and choose **Select burst** to select its visible members. This
works locally without an AI scan. Settings → Review controls the time and
similarity limits. Shots without timestamps use a stricter visual match.

**Collapse** shows one representative per burst. Keeps come first, then
undecided frames ahead of rejects, with AI picks and quality breaking ties.
Double-click a burst to expand it or right-click **Compare burst at 100%**
to pin a reference, enable focus peaking and step through the other frames
with shared zoom and pan. **Select burst** expands the group before selection.
Ctrl+A acts on visible thumbnails, so expand first to include hidden members.

Click a segment of the decision bar to toggle its filter. **More → Review
history** lists changes in this session. Click an entry to undo through that
change. F11 hides the controls until you move the pointer to a window edge.
**More → Performance and cache** shows resource use and task diagnostics.

In **Import**, the unreviewed counts link back to the corresponding media.
Enable **Confirm before skipping unreviewed files** in Settings for an extra
check. **Preview import** checks destination paths, conflicts and space without
writing. **Find duplicates** also hashes matching-size files under the chosen
destination roots, including earlier imports under different names. It can
take time on network drives. Only readable originals can be compared before
import. Matches stay selected for you to review. Copy-time checks still run.

Choose **Position > Bottom / Left / Right** above the thumbnails to move the reel;
**Ctrl+Shift+G** cycles the three positions. Settings > Review also controls placement.
A single strip runs left/right at the bottom and top/bottom on either side.
Drag its edge facing the viewer to resize it; strip thumbnails grow with the panel.
**Grid** (Ctrl+G) switches to a grid with vertical scrolling; **Strip** returns to
a single strip. Sidebars use a compact strip/grid icon alongside the media and
decision filters, with position and thumbnail size on the second row.
A normal wheel scrolls along the strip,
or vertically in a grid; Shift is optional. Up/Down moves between grid rows in
the same column (the last photo is used in an incomplete row); Left/Right moves
one photo. Up/Down moves one photo in a single strip. Navigation stops at the
first/last row, and the reel follows the active photo.
Grids at all reel positions spread their columns across the full reel width,
choosing the column count that keeps thumbnails closest to your preferred size.
Use the **Size** slider above the grid to adjust that preference;
**Ctrl+Alt+Minus/Equals** makes
them smaller/larger. Resizing the sidebar reflows the grid and keeps the active
photo at the same relative viewport position while dragging. Both strip and grid
layouts preserve this position during resizing, without moving the photo to
opposite scroll edges. If you have scrolled away from the active photo, resizing
retains the photos you are viewing. The size preference ranges from 100 to 390 px
and is remembered. It is also available in Settings > Review, alongside scroll
speed.
Placement, bottom height, sidebar width and layout preferences persist.
Right-click a thumbnail for decision/selection/pin actions, or the canvas for
decisions and viewing tools.

Settings > Performance offers **Smooth (mipmaps)**, **Linear** and **Nearest
neighbor** image sampling. Smooth is the default and reduces zoomed-out moiré with
a GPU-generated low-pass pyramid and interpolation between levels. It uses about
one-third more image texture memory, counted in the canvas cache budget. Linear
blends neighboring pixels using less memory, but can show moiré when zoomed out;
nearest neighbor shows pixels without interpolation.
Full-resolution focus analysis remains independent of display sampling.

The welcome screen suggests the five most recently opened sources; **Recent** in
the toolbar lists up to twelve. Folder entries also remember a separate RAW folder.
Camera entries remember the device and folder path: clicking one reopens it after
checking a fresh MTP listing. **Camera** preselects the last used location so you
can change it before starting. If the camera or folder is missing or ambiguous,
choose a current location in the picker; reconnect and **Refresh** to try again.
Hover a suggestion to see its full path. **Clear recent sources** clears the list
without removing cached photos or review decisions. History starts recording with
this version and persists across restarts.

JPEG/RAW/Video and decision filters change visibility independently of selection.
Disabling linking restores independent RAW decisions. RAW and video entries use
JPEG companions where available. For MTP videos without a companion, the
filmstrip, grid and viewer use the device's JPEG thumbnail if available.
Otherwise, with FFmpeg on PATH (included in the Nix package), the worker
reads up to the first 16 MiB to extract a still. Some videos need metadata
or frames beyond this limit and will show “No thumbnail”. Thumbnails for camera
videos with stable metadata can be reused across sessions. Local folders
also get background video thumbnails. Use **Play video** for silent playback
and scrubbing with FFmpeg and ffprobe. On a camera, **Download temporary copy
and play** retrieves the whole clip on demand. Allow enough temporary space.
Native RAF decoding remains unavailable.

Review decisions, destinations, shortcuts, cache settings and comparison position
persist locally. Reopen the same source to resume. Changed files require review
again. Camera assets without trustworthy timestamps deliberately require fresh
decisions on reconnect. Old fingerprint-based decisions from the retired UI stay
in the database but are not automatically migrated to metadata-based sessions.

## Optional AI culling

In **More → Settings → AI culling**, enter an OpenAI-compatible API base URL
(such as `https://example.com/v1`) or the full Chat Completions URL and a vision
model ID. The model must accept multiple JPEG data URLs and return JSON.
Optional **Photographer preferences** are sent with the previews. Describe
what matters for this shoot, such as sharp eyes or distinct expressions.
The optional bearer key stays in memory by default. **Remember API key on this
device** saves it in plain text in the SQLite settings database. Anyone with
access to that database or its backups can read it. Changing the endpoint clears
the key. Use a trusted endpoint and HTTPS for remote connections.

Launchers can supply `MTP_CULL_AI_ENDPOINT` and `MTP_CULL_AI_MODEL` as defaults
when no endpoint is saved. Inject `MTP_CULL_AI_KEY` from a secret manager.
The app uses the launcher key only when the endpoint matches and no saved key exists.

1. Ctrl-click shots, Shift-click a range or press Ctrl+A for all visible shots.
   Right-click a selected thumbnail, choose **AI cull…** and check the eligible
   count in the main window. Right-clicking outside the selection targets
   that shot alone.
2. **Adaptive** starts with one pick per burst and allows up to two more for
   distinct moments. **Best only** caps picks at one. **Best 2–3** asks for up
   to three. **Reject only** leaves contenders for manual selection. An unusable
   burst can have zero picks. Conservative, Balanced and Strict control how
   readily the model rejects photos.
3. Choose **Start scan**. You can keep reviewing while the scan runs. Changing
   the selection or media filter leaves the running scan alone. **Cancel scan**
   under **Background tasks** stops further work. Completed groups and batches
   are saved as they finish, even if a later request fails. To resume, select
   the photos again and start another scan. Already scored photos are skipped
   unless you opt to rescan scored unreviewed photos.

   The worker groups similar captures using the burst
   interval and similarity distance in Settings → Review, even when reel grouping
   is off. Without capture times it checks neighboring shots for very similar
   colors and structure. Use **One burst** to compare a
   hand-picked series together regardless of timing. Ungrouped shots are
   assessed individually.

   Each request sends up to six 1024 px JPEG previews without filenames or
   EXIF, with a 900-second timeout. For large bursts, the strongest candidates
   from each batch compete in further rounds until they fit in one final
   comparison. Only the final round can award Keep. Eliminated shots without
   an explicit Reject stay unreviewed. Repeated comparisons can incur additional
   provider charges. Cancelling cannot recall an in-flight request.
4. As scores arrive, the reel shows each photo’s confidence and the viewer
   shows its suggested decision. When the model supplies a short explanation,
   it appears below the viewer status and in the thumbnail tooltip. It stays
   with the original suggestion across threshold changes and sessions.
   Hover for available quality, sharpness, exposure, composition and expression
   estimates. Quality ranks frames within a comparison. Confidence describes
   how sure the model was about its decision. **Needs review** shows unresolved
   AI suggestions, **Close calls** shows scores within five points of their
   threshold, and **Disagreements** shows differing manual choices.
5. Select scored shots and adjust the **AI Keep** and **AI Reject** sliders at any time,
   including after reopening the session. Raising the threshold returns weaker
   suggestions to Unreviewed. Lowering it restores their proposed Keep or Reject.
   Model abstentions stay unreviewed. Ctrl+Z reverses one drag. Decision filters
   refresh on release. No slider adjustment sends another request.

Manual choices, including edits during a scan, take priority. Right-click
a selection and choose **Use AI scores** to return overridden shots to slider
control. Scores, overrides and thresholds are saved with matching review
records. Older sessions without scores need a scan to enable the slider.
The next scan remembers the policy, strictness, grouping and both thresholds.

Only unreviewed targets with a JPEG and no pairing conflict qualify.
Camera scans can start during staging. The trailing burst waits for further
frames, and **One burst** waits for the entire selection. Normal
JPEG/RAW linking applies. In an unlinked RAW view the model judges the paired
JPEG and the decision applies to the RAW.
AI culling never deletes or imports files.

## Import presets (without culling)

On the home page, **Add import preset** saves a device/source and destinations for
one-click copying. You can also use **More > Import presets** or Ctrl+Shift+I.
Set a name, device name, recursive MTP source folders (one per line, e.g. a
camera app's separate RAW folder below `DCIM/Camera`), photo/video/RAW destination
roots, optional date/album, and whether to continue after individual file errors.
A blank device uses the first connected device, a blank source uses the device
root, and a blank date means today at the time the preset runs. Duplicate a preset
to reuse device settings for another photographer or destination.

Saved presets appear under **Import without reviewing**. Click one to copy all
supported photos, RAWs and videos through the CLI copy worker. A dedicated import
screen shows progress, speed, time remaining and a summary, with cancellation,
collision checks and identical-file skipping. On Windows the taskbar button shows
the progress too. This does not stage
JPEGs or apply review picks. Close an active review session to return home and run
a preset. Completed destination files survive cancellation; source files remain
intact. The output layout is exactly `destination/year/date album/filename`.

Presets start empty and are stored separately from the review database in
`import-presets.json` under the platform user configuration directory. On Windows:
`%APPDATA%/fruit/mtp-cull/config/import-presets.json`. The editor shows the exact
path and has **Copy path** and **Reload file** controls for external editing. Linux
uses `$XDG_CONFIG_HOME/mtp-cull` (normally `~/.config/mtp-cull`); macOS uses the
application's directory under `~/Library/Application Support`. Saving atomically
replaces valid JSON; malformed/unsupported configuration is reported and preserved.
`MTP_CULL_DATA_DIR` redirects this file too for development and smoke isolation.

## Main shortcuts

All bindings are configurable in Settings. F1 shows the full list; Ctrl+P opens
the command palette. Tab/Enter/Space also operate focused UI controls.

| Action | Default |
| --- | --- |
| Previous / next / next unreviewed | Left / Right / N |
| Keep / reject / clear / toggle keep | 1 / 2 / 0 / Space |
| Undo / redo | Ctrl+Z / Ctrl+Shift+Z |
| Pin A / compare mode / swap / choose pane | P / C / S / Tab |
| Hold A/B blink / fit-100% | B / Z |
| Move / center wipe divider | [ / ] / Backslash |
| Shared pan | Ctrl+arrows |
| Align B / reset alignment | Ctrl+Alt+arrows / Alt+R |
| Focus / threshold / opacity | H / Minus-Equals / Shift+Minus-Equals |
| Draw region / centered region / clear | R / Shift+R / Ctrl+Shift+R |
| Move region / resize | Shift+arrows / Ctrl+Minus-Equals |
| JPEG / RAW / video / all media | J / F / V / A |
| Unreviewed / kept / rejected / all decisions | U / K / X / Shift+A |
| Select all visible / clear reel selection | Ctrl+A / Ctrl+Shift+A |
| Toggle active photo in reel selection | Insert |
| Strip / grid reel | Ctrl+G |
| Move reel: Bottom / Left / Right | Ctrl+Shift+G |
| Smaller / larger grid thumbnails | Ctrl+Alt+Minus / Ctrl+Alt+Equals |
| Keep / reject visible images | Ctrl+Shift+K / Ctrl+Backspace |
| Burst grouping / previous-next burst | Ctrl+B / Ctrl+PageUp-PageDown |
| Open folder / camera / import | Ctrl+O / Ctrl+M / Ctrl+I |
| Fullscreen / leave fullscreen | F11 / Escape |
| Pause staging / retry / cancel | Ctrl+Space / F5 / Escape |

Global shortcuts yield to text input and dialogs. Escape closes an idle dialog;
outside a dialog it exits fullscreen first, then cancels an operation or pauses staging.
Existing old default Keep/Reject and bulk-Keep bindings migrate to the new defaults;
custom bindings are preserved.

## Performance and development

The default CPU cache is 8 GiB (thumbnail, fit and native tiers); canvas GPU cache
is 512 MiB and staged originals have a 32 GiB disk quota. Active images stay pinned.
Decode queues are bounded and replaced on navigation. Background work does not
read every RAW file or hash the whole camera before review can begin.

See [measured performance and repeatable checks](docs/performance.md)
and [worker/import behavior](docs/direct-mtp-culling.md). Camera and NAS
performance have not been validated on hardware yet; cold decoding is slower
than cached navigation.

```console
cargo fmt --all -- --check
cargo test --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
```

To check a vision endpoint, set `MTP_CULL_TEST_ENDPOINT` and
`MTP_CULL_TEST_MODEL`. For authenticated endpoints inject `MTP_CULL_TEST_KEY`
through a secret manager. Run
`cargo test --locked live_vision_pass -- --ignored --nocapture` to send seven
synthetic JPEGs through multiple rounds in Reject only and Adaptive modes. This checks response compatibility.
The test prints suggestions for inspection and makes no quality assertions.

`scripts/build-windows.ps1 -Test` checks and builds the SIMD version.
