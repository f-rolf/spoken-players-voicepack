# Windows offline installer

`windows.py` generates the build inputs for a single Inno Setup executable containing
the signed speech engine, all 46 current neural models, espeak data, the main addon,
the generated native library companion, and licenses. Installation makes no network
requests and requires no separate voice-pack installation.

Use Inno Setup 7 to compile this native x64 installer. The compiler machine needs the models, but the user's
machine does not need Python, Rust, PowerShell or a compiler.

```sh
python3 packaging/windows.py \
  --engine-dir /path/to/verified-windows-engine \
  --models /path/to/models \
  --addon /path/to/SpokenPlayers \
  --companion /path/to/generated/SpokenPlayersMac \
  --output /path/to/windows-build
```

The engine directory must contain the complete `spoken_voice.dll` and its public
`spoken_voice_engine.cer`. **Verify the DLL's Authenticode signature against that
certificate before compiling.** The generator checks model hashes, sizes and small
metadata against the repository's pinned records, records engine and certificate
hashes, and rejects incomplete inputs. It does not replace Authenticode validation.
The companion must be generated from the same current profiles and send each
profile's selected source-speaker index; the unmodified Windows engine consumes
that speaker code.

Compile `windows-build/SpokenPlayersVoicepack.iss` with ISCC. On Windows, use
`--path-style native`. On another host with Wine, the default emits absolute `Z:`
paths; the compiler's Wine environment must expose those exact paths. An isolated
container should generate the script after its mounts are established, or mount
inputs at their original absolute host paths.

The output is `SpokenPlayersVoicepack-Setup.exe`. It supports normal Inno switches
including `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG=...`, plus
`/WOWDIR="C:\path\to\World of Warcraft"` and `/game=retail|forever|all`.
Without `/game`, the previous choice is retained or `all` is used. All 46 models are
included regardless of game choice; the option selects which installed game folders
receive the addons. A custom WoW folder must be given in the wizard or with
`/WOWDIR` if Blizzard's registry and standard Program Files paths do not identify it.
The Linux Wine helper can retain the same installer name and standard switches.

Setup registers one voice per model with its curated character name and source
speaker. It replaces older voicepack registrations, trusts the included engine's
code-signing certificate in Root and TrustedPublisher, and installs the addons into
detected game folders. An existing main addon (identified by `SpokenPlayers.toc`)
is retained, so the bundled copy cannot downgrade a CurseForge-managed install.
A fresh main addon is copied into a uniquely reserved sibling directory and renamed
into place only after the copy completes; failure cleans only that staging directory.
Only an absent main-addon folder is installed; an existing folder without the
main-addon marker stops installation instead of being overwritten. The companion may be updated when its title
marker identifies this project's addon; an unrecognized existing companion folder
stops installation before files are changed. Setup does not modify WTF or saved settings. Closing WoW before
installation is required; an already loaded engine prevents replacement.

The installer records ownership separately for the Root and TrustedPublisher
stores. Certificate trust that existed before this bundle is retained. A same-certificate
upgrade preserves those ownership flags; a new certificate retires only the previous
certificate entries this bundle owned, after the new install succeeds. If trust setup
fails, cleanup targets only store entries newly attempted during that installation.

The uninstaller removes engine registration, installed engine/models and only the
certificate trust entries this bundle owns. The complete payload replaces the old
uninstall log, so legacy unconditional certificate-removal commands are not carried
forward. Trust inherited from an earlier installer without explicit ownership records
is treated as pre-existing and preserved. It removes unchanged companion files it installed;
modified files and the main addon are kept, along with all game settings.
The same application ID as the upstream installer preserves upgrade detection.

The main addon and voice-model redistribution rights are separate from this
repository's GPL license. A private test bundle does not establish permission to
publish the bundled third-party addon or models.

Focused generator checks:

```sh
python3 -m unittest discover -s packaging/tests -p test_windows.py
```
