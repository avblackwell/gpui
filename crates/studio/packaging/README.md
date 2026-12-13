# Packaging Design Studio

Design Studio ships as desktop installers for macOS, Windows and Linux, and as a browser
version. The **Package** workflow (`.github/workflows/package.yml`) builds all of them.

## Getting the builds

- **Any commit:** Actions > Package > Run workflow. Each platform's installers are an
  artifact of the run.
- **A release:** push a version tag (`git tag v0.2.0 && git push origin v0.2.0`). The
  workflow sets that version in the installers and creates a *draft* GitHub release with
  every installer and the web build attached; publish it from the Releases page.

| Platform | Files | Notes |
|---|---|---|
| macOS (Apple silicon, Intel) | `.dmg` with `Design Studio.app` | macOS 11 or later |
| Windows | `.exe` (NSIS, per-user, no admin) and `.msi` | Windows 10 or later |
| Linux | `.deb` and `.AppImage` | needs a Vulkan driver (`mesa-vulkan-drivers`) |
| Web | `design-studio-web.zip` | serve the folder from any static web server |

### Unsigned builds

The installers are not code-signed yet, so the first launch shows a warning:

- **macOS:** right-click the app and choose Open, or run
  `xattr -dr com.apple.quarantine "/Applications/Design Studio.app"`.
- **Windows:** SmartScreen says "Windows protected your PC": More info > Run anyway.

Signing needs an Apple Developer ID certificate (plus notarization) and a Windows
code-signing certificate. cargo-packager supports both (`[macos] signing-identity`,
`notarization-credentials`, `[windows] certificate-thumbprint` or `sign-command`); add the
certificates as repository secrets and wire them into the Package step.

## Building locally

```sh
cargo install cargo-packager --version 0.11.8 --locked
cargo build --profile dist -p studio
cargo packager -c crates/studio/Packager.toml --formats <formats>
```

`<formats>` is `app,dmg` on macOS, `nsis,wix` on Windows, `deb,appimage` on Linux.
The installers land in `target/packages`. The `dist` profile is the release profile with
thin LTO and stripped symbols.

## What the installed app needs

- **Live Preview, Run and Debug** start Qt's `qml` runtime, which is not bundled (Qt's
  licence and size make that the user's install). Design Studio uses `$QML_RUNTIME` if set,
  then `qml6`/`qml`/`qmlscene` on the `PATH`, then the usual install folders, newest Qt 6
  first: `~/Qt/6.x/<kit>/bin` (the online installer), `C:\Qt\6.x\<kit>\bin`, `/opt/Qt`,
  Homebrew (`/opt/homebrew/opt/qt/bin`) and the Linux distributions' `qt6/bin`. That last
  step matters for the installed app: started from the Finder, the Start menu or a desktop
  launcher it gets a short `PATH` that rarely contains Qt.
- **AI Assistant** needs an Anthropic API key. An app started from the Finder or Start
  menu does not see `ANTHROPIC_API_KEY` from a shell profile, so paste the key into the
  assistant panel; it is saved in `assistant.json` in the settings folder, readable only by
  you on macOS and Linux.
- **Settings folder:** `$XDG_CONFIG_HOME/design-studio`, else `%APPDATA%\design-studio` on
  Windows, else `~/.config/design-studio`.

## The browser version

```sh
cargo install wasm-bindgen-cli --version <the version in Cargo.lock> --locked
crates/studio/web/build.sh            # writes target/web
python3 -m http.server -d target/web 8000
```

It uses GPUI's web backend (WebGPU, falling back to WebGL2) on one thread, so no special
server headers are needed. The UI fonts (IBM Plex Sans, plus a DejaVu Sans subset for the
UI's arrows and symbols) are built in, since the browser has no system fonts GPUI can read.
The download is about 24 MB, 7.6 MB compressed; serve it with gzip or Brotli.

**Files in the browser:** Open shows the browser's file picker for one `.qml` file, and
Save (or Save As) downloads the file. The file being edited is also kept in the browser's
local storage, written a moment after each change, and reopens on the next visit, so a
reload or a closed tab loses nothing. Projects with several files, assets and imports
need the desktop app.

What the browser version cannot do, and says so when asked: start Qt (Live Preview, Run,
Debug), call the Anthropic API (AI Assistant) or fetch the Qt news feed.
