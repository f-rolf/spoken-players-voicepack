# Spoken Players Voicepack: engine and installer

The Windows speech engine that lets World of Warcraft speak with the Spoken Players race voices, and
the installer that sets it up. This is everything needed to build both yourself, sign the engine with
your own certificate and install that instead of the published setup. How it works: [DOCS.md](DOCS.md).

## What you need

- Windows 10 or 11, 64-bit, and an administrator account (to sign and install)
- [Rust](https://rustup.rs) with the MSVC toolchain, and the Visual Studio Build Tools (C++)
- [Inno Setup 6](https://jrsoftware.org/isdl.php), for the installer

## 1. Build the engine

```
cd engine
cargo build --release
copy target\release\spoken_voice.dll dist\
```

The first build downloads sherpa-onnx's prebuilt static libraries (its release 1.13.8).

## 2. Sign it

WoW only loads signed voice engines. In an administrator PowerShell, from the repository's folder:

```
powershell -ExecutionPolicy Bypass -File engine\tools\Sign-Engine.ps1
```

It makes a certificate good for code signing only, trusts it on this PC, signs
`engine\dist\spoken_voice.dll`, then deletes the certificate's private key, so nothing else can ever be
signed with it. Its public part goes to `engine\dist\spoken_voice_engine.cer`, which the setup has
the PCs it installs on trust. `-Remove` takes the certificates out again. Sign again after every build.

## 3. Build the installer

Double-click `Build Installer.cmd`, or run `tools\Build-Installer.ps1`. The setup lands in `out\`.
It downloads the voice models from Hugging Face, https://huggingface.co/sahnetee/spoken-players, as
the published setup does (`engine\dist\voices-info` names them, with their SHA-256; the build checks
that Hugging Face has each, and the setup downloads them from the commit it saw). To install models of
your own, or changed ones, put each in its own folder in `engine\dist\voices-multi\` (`model.onnx`,
`tokens.txt`, `voice.json`) and build with `-Local`: the setup in `out\local\` installs those from the
`voices` folder beside it, and the rest from Hugging Face. Before installing, the setup lists the
full address of every file it will download, and shows each one's as it downloads.

## 4. Install

Close WoW and run `out\SpokenPlayersVoicepack-Setup.exe`. It asks which game you play (retail, WoW
Forever or both) and installs that game's voices, replacing any installed voicepack.

To try one voice without installing anything: `engine\tools\Test-Voice.ps1 -Voice orc_male`
(registers it for your user only and writes WAV files; `-Cleanup` removes it).

## Linux (Wine, Proton)

WoW run through Wine or Proton speaks with the same voicepack, engine and voices unchanged, installed
in WoW's Wine prefix, plus SapiFix for what Wine's speech API lacks (contributed by Dielerorn). Needs
Proton 10 or newer, or Wine 10 or newer.

### Install it

1. Install the [Spoken Players addon](https://www.curseforge.com/wow/addons/spoken-players-chat-tts).
2. Close WoW and Battle.net.
3. Download [SpokenPlayersVoicepack-Linux.zip](https://spokenplayers.sahnet.ee/download/SpokenPlayersVoicepack-Linux.zip),
   unzip it, open a terminal in its folder and run:

   ```
   bash install.sh
   ```

   It finds WoW's Wine prefix (Steam, also as a Flatpak or Snap, Lutris, Heroic, Faugus,
   umu-launcher, plain Wine) and runs the Windows setup there with that prefix's own Proton or Wine,
   then installs SapiFix and turns on WoW's `winePlatformTTS`. Nothing else needs installing.
4. It asks which WoW you play (retail, WoW Forever or both) and downloads that game's voices from
   Hugging Face (about 1.5 GB for WoW Forever, 3.5 GB for both), then checks silently that they speak.
5. Start WoW and type `/sp`.

Run `bash install.sh` again to update; `--uninstall` takes it all out again, `--prefix DIR` names
WoW's prefix when it is not found. Every option, installing without a terminal, and what to do
when it says nothing: [wine/README.md](wine/README.md).

### Build it

On Windows, with Visual Studio's C++ build tools (no administrator):

```
powershell -ExecutionPolicy Bypass -File wine\Build-Wine.ps1
```

It builds `out\SpokenPlayersVoicepack-Linux.zip`, with SapiFix signed by a certificate made for that
build. `SpokenPlayersVoicepack-Wine.exe` in it installs the published setup, from the website, unless
a `SpokenPlayersVoicepack-Setup.exe` lies beside it.

## macOS

WoW on macOS speaks with macOS' voices, and the voicepack for macOS gives it the race voices as
macOS voices: the same models, and the engine's speaking ported (`macos/engine`), in a speech
synthesizer extension inside an app that installs the voices. Needs macOS 13 or newer, Apple
silicon or Intel.

Unzip `SpokenPlayersVoicepack-Mac.zip`, move Spoken Players Voicepack to Applications, run
`xattr -dr com.apple.quarantine "/Applications/Spoken Players Voicepack.app"` in the Terminal (it is
not notarized), open it, choose your game and click Install. Start WoW and type `/sp`.

Build it on a Mac with Xcode's command line tools and Rust: `bash macos/build.sh`. Everything else,
and what the addon must mind on macOS: [macos/README.md](macos/README.md).

## License

GPL-3.0-or-later ([LICENSE](LICENSE)), as espeak-ng, which is built into the engine. The other
components and their licenses: [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). The voice models are
published separately, under their own terms: https://huggingface.co/sahnetee/spoken-players
