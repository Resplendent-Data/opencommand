# OpenCommand

A super fast, ultra-clean macOS Spotlight alternative built natively in Rust with [Rune](https://github.com/anomalyco/rune).

## Install (macOS 14+)

### One-line install (recommended)

```sh
curl -fsSL https://raw.githubusercontent.com/Resplendent-Data/opencommand/main/scripts/install.sh | sh
```

This downloads the latest GitHub Release for your Mac (`arm64` or `x86_64`), verifies its `SHA256SUMS.txt` checksum, installs `/Applications/OpenCommand.app`, and launches it.

### Manual DMG install

Download the latest `.dmg` from [GitHub Releases](https://github.com/Resplendent-Data/opencommand/releases/latest) and drag **OpenCommand** into **Applications**.

> If you downloaded a `.dmg` from a browser while the release is ad-hoc signed (no paid Apple Developer certificate configured yet), macOS may warn on first launch — either open **System Settings → Privacy & Security → Open Anyway**, or run:
> ```sh
> xattr -dr com.apple.quarantine /Applications/OpenCommand.app
> ```

### Launch at Login & Automatic Updates

Once running from `/Applications/OpenCommand.app`:
- Click the magnifying-lens icon in your macOS menu bar and check **Launch at Login** (uses native macOS `SMAppService`).
- OpenCommand automatically checks GitHub Releases in the background, downloads & SHA-256 verifies updates for your architecture, and shows **Restart to Update** in both the menu bar and the command palette footer.

## Features

- **Native GPU Liquid Glass UI**: Floating macOS `NSPanel` (`WindowOptions::launcher_panel`) with continuous squircle corners, `NSGlassEffectView` Liquid Glass (macOS 26+) / popover vibrancy, automatic Dark & Light mode, spring-animated content height (`fit_content_height`), centered default placement, and memorized drag position (`prefs.json`).
- **Adaptive App Prediction & Instant Search**: Background-indexed `/Applications`, `/System/Applications`, Utilities, CoreServices (Finder), and `~/Applications` with real macOS Finder icons (`NSWorkspace`). Shows your **top 10 predicted apps** (`⌘1`–`⌘9`, `⌘0` for #10) with calibrated softmax likelihood percentages, inline probability bars, and signal explanations (`After <App>`, `Just used`, `Morning habit`, `Frequent`, `Open now`) powered by a local multi-signal predictor learning from passive macOS app switches (`NSWorkspaceDidActivateApplicationNotification`), Markov app-to-app transitions (`P(next | current)`), circadian time-of-day/weekday habits, exponential recency decay, and one-time Spotlight cold-start seeding (`kMDItemLastUsedDate` / `kMDItemUseCount`).
- **On-the-Fly Calculator**: Zero-dependency recursive descent math engine evaluating on every keystroke — arithmetic, implicit multiplication (`2(3+4)`, `3pi`), percentages (`20% of 1450`, `150 + 20%`), currency (`$49.99 * 3 + 8.5%`), magnitude suffixes (`1.5k * 12`), radix literals (`0xff`, `0b1010`), factorials (`5!`), and trig/log/utility functions (`sqrt`, `sin`, `sind`, `log10`, `min`, `max`, `avg`, etc.).
- **Clipboard History**: Lightweight local `NSPasteboard` history for **text and images** (up to 100 deduplicated entries, storing copied PNG/TIFF images locally and automatically skipping concealed/transient password-manager copies) with a split-pane inspector, live image thumbnails & full fitted image previews, hex color swatches, source-app metadata, instant filtering, and one-key recopy (`⌘⇧V`, the search-bar clipboard icon, or typing `cb` / `clip`).
- **Menu Bar & Global Hotkey**: Runs as a zero-Dock-clutter macOS accessory app (`NSStatusItem`) with **`⌘ Space`** (`cmd+space`) as the default global hotkey (falls back to `⌃ Space` if Spotlight or another launcher currently holds `⌘ Space`; override anytime with `--hotkey` or `OPENCOMMAND_HOTKEY`).
- **Automatic Updates**: Background GitHub Releases checker with SHA-256 verification and atomic `.app` bundle replacement + relaunch.

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `⌘ Space` (configurable) | Toggle OpenCommand from anywhere |
| `⌘ ⇧ V` (in-app) | Toggle Clipboard History view (or type `cb` / `clip`) |
| `↑` / `↓`, `⌃P` / `⌃N`, `Tab` | Navigate results or clips |
| `↩` | Launch app, copy math result, or instantaneously recopy clip & close |
| `⌘ ↩` | Reveal app in Finder (or recopy clip without closing) |
| `⌘ C` | Copy math answer, app path, or selected clip without closing |
| `⌘ 1`–`⌘ 9`, `⌘ 0` | Quick-launch result 1–10 or recopy clip 1–10 |
| `⌘ ⌫` / `⌘ ⇧ ⌫` | Delete selected clip / clear clipboard history (in Clipboard view) |
| `⌃ ⌘ C` | Reset memorized drag position back to screen center |
| `⌘ K` | Clear search query |
| `Esc` | Return to apps (in Clipboard view) or dismiss panel |
| `⌘ Q` | Quit OpenCommand |

## Building from Source

```sh
cargo run --release
```

To use a custom hotkey (for example after disabling Apple Spotlight's `⌘ Space` in **System Settings → Keyboard → Keyboard Shortcuts → Spotlight**):

```sh
cargo run --release -- --hotkey cmd+space
# or
OPENCOMMAND_HOTKEY=cmd+space cargo run --release
```

### Bundling locally as `OpenCommand.app` + `.dmg`

```sh
./scripts/bundle-macos.sh --package
open dist/OpenCommand.app
```

## Releasing & CI/CD

- **CI** (`.github/workflows/ci.yml`): Runs `cargo clippy --all-targets -- -D warnings`, `cargo test`, and packages `OpenCommand.app` on every push to `main` and pull request.
- **Releases** (`.github/workflows/release.yml`): Bump `version` in `Cargo.toml`, tag `vX.Y.Z`, and push the tag (`git tag v0.2.0 && git push origin v0.2.0`). GitHub Actions builds both `macos-arm64` and `macos-x86_64` `.dmg` + `.zip` archives, publishes `SHA256SUMS.txt`, and creates the GitHub Release — which existing installs pick up automatically.
- **Optional Apple Developer Signing & Notarization**: To eliminate macOS Gatekeeper prompts for browser-downloaded `.dmg` files, add these repository secrets under **Settings → Secrets and variables → Actions**:
  - `APPLE_CERTIFICATE_P12` (base64-encoded Developer ID Application `.p12`)
  - `APPLE_CERTIFICATE_PASSWORD`
  - `APPLE_ID`
  - `APPLE_APP_PASSWORD` (app-specific password)
  - `APPLE_TEAM_ID`

## Headless Snapshots & Tests

```sh
cargo test
cargo build
./target/debug/opencommand --scene apps --crop oc-root --scale 2 --snap apps.png
./target/debug/opencommand --scene clipboard --crop oc-root --scale 2 --snap clipboard.png
./target/debug/opencommand --scene math --crop oc-root --scale 2 --snap math.png
```
