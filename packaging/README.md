# Complete offline installers

Each installer contains the speech engine, the same 46 curated neural character
voices, the main Spoken Players addon and its library/queue integration. Users do
not install a separate voice pack or download models during installation. Playback
is local and offline. Existing main addons and saved settings are preserved.

Targets:

- Mac: Apple Silicon, macOS 14 or newer; a native `.pkg` and speech-provider app.
- Windows: x64 Windows 10 or newer; one Inno Setup 7 x64 `.exe`.
- Linux: x64, with the Wine 10+/Proton 10+ runner already used by WoW; one `.run`
  containing that Windows installer and the project's SapiFix helper.

## Build

First prepare the pinned voice models with `python3 macos/prepare.py --all` and
build the native Mac app as described in `macos/README.md`. Generate the companion
from the same current profiles; a neural Mac build embeds it under
`Spoken Players.app/Contents/Resources/SpokenPlayersMac`.

Mac:

```sh
python3 macos/package.py --app '/path/to/Spoken Players.app' \
  --addon /path/to/SpokenPlayers --output /path/to/SpokenPlayers-Mac-arm64.pkg
```

Windows generation, verification and compilation: [README-windows.md](README-windows.md).
The generator requires a signed engine and its matching public certificate. Verify
Authenticode before compiling. It checks every model's hash, size and metadata.
Use Inno Setup 7 for the native x64 installer. No compiler is needed on users' PCs.

Linux, after compiling the full Windows installer:

```sh
python3 packaging/linux.py --setup /path/to/SpokenPlayersVoicepack-Setup.exe \
  --wine-helper /path/to/SpokenPlayersVoicepack-Wine.exe \
  --manifest /path/to/windows-build/bundle-manifest.json \
  --output /path/to/SpokenPlayers-Linux-x64.run
```

The helper is built by `wine/Build-Wine.ps1` or obtained unchanged from the
project's published Linux package. Keep its signature and licenses intact.

## Use

Close WoW and Battle.net before installing. Open the Mac `.pkg` or Windows `.exe`,
then reopen WoW and type `/sp`. The installers handle voice registration and addon
placement. A custom WoW folder can be selected in the Windows wizard.

On Linux:

```sh
bash SpokenPlayers-Linux-x64.run --wizard
```

The wizard supports custom game locations. For standard auto-detected locations,
`--game all` installs without that wizard. `--prefix /path/to/prefix` selects a
particular Wine prefix. For Bottles, the launcher prints a persistent helper path
inside the bottle: use its Run Executable action on that file. Both setup binaries
remain there until the manual installation is complete.

`--check` verifies the single Linux installer's payload; `--extract EMPTY_DIRECTORY`
extracts a verified copy for inspection. `--test` and `--uninstall --yes` use the
existing Wine helper. Windows uninstall keeps the main addon and saved settings;
it removes only certificate trust owned by this bundle. Mac removal instructions
are included under `/Library/Application Support/Spoken Players/README.txt`.

## Validation and release status

Run `python3 -B -m unittest discover -s packaging/tests` and
`python3 -B -m unittest discover -s macos/tests -p test_package.py`.
The Lua queue/library regression is documented in `macos/README.md`.
Inspect and test the actual final installer as well as running source tests.

Mac package signing accepts `--sign 'Developer ID Installer: ...'`. The app also
needs Developer ID signing/notarization for normal public distribution; the local
app is ad-hoc signed. The generated Windows installer needs publisher signing for
public distribution; its embedded engine already has a verified signature.
The included upstream addon and models retain their original licenses; bundling
does not grant additional redistribution rights. Do not publish these private build
artifacts until those permissions and platform signing are settled.
