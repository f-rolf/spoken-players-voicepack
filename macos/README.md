# Spoken Players Voicepack on macOS

World of Warcraft on macOS speaks with macOS' own voices (`AVSpeechSynthesizer`), not Windows'. The
voicepack for macOS gives it the Spoken Players race voices as macOS voices: the same models and the
same engine's speaking as on Windows, in a speech synthesizer extension that macOS loads into WoW's
text to speech. The addon needs nothing new: it finds the voices by their names, "Spoken Players Orc
Male" and so on, as on Windows.

## Set it up

1. Install the [Spoken Players addon](https://www.curseforge.com/wow/addons/spoken-players-chat-tts).
2. Close World of Warcraft.
3. Unzip `SpokenPlayersVoicepack-Mac.zip` and move **Spoken Players Voicepack** to your Applications
   folder. The app is not notarized by Apple, so macOS will not open it as it comes from the internet:
   open Terminal and run

   ```
   xattr -dr com.apple.quarantine "/Applications/Spoken Players Voicepack.app"
   ```

   (or open it once, then System Settings, Privacy & Security, "Open Anyway").
4. Open it, choose the game you play (retail, WoW Forever or both) and click Install. It downloads
   that game's voices from Hugging Face, https://huggingface.co/sahnetee/spoken-players (about
   1.5 GB for WoW Forever, 3.5 GB for both), showing each file's address as it downloads, checks each
   against its SHA-256, then checks silently that the voices speak.
5. Start WoW and type `/sp`.

When the voicepack has new voices (the addon says so), download the zip again, put the app in it in
place of the old one (and run the `xattr` line again), open it and click Update: only the voices
that changed are downloaded. Uninstall takes the voices out; then drag the app to the Trash.

Needs macOS 13 (Ventura) or newer, on Apple silicon or Intel.

From the Terminal, the same without the window:

```
"/Applications/Spoken Players Voicepack.app/Contents/MacOS/Spoken Players Voicepack" --game forever
```

| | |
|---|---|
| `--game retail`, `forever`, `all` | installs (or updates) that game's voices, then checks them |
| `--test` | checks that macOS lists the voices and that they speak (silently) |
| `--status` | what is installed |
| `--uninstall` | takes the voices out |

## When it says nothing

- Restart WoW after installing: it looks for voices when it starts.
- In WoW, Options, Accessibility, Text to Speech should list the "Spoken Players" voices.
- `--test` (above): says whether macOS lists the voices and they speak, or what went wrong.
- macOS lists the voices of an app it has registered: open the app again (it registers them again),
  and if they are still missing, restart the Mac.
- The engine's log, written only while a file named `verbose` is in its folder, as on Windows (make an
  empty one to look into something, and delete it after: the log holds the text of every line):
  `~/Library/Containers/ee.sahnet.spokenplayers.voicepack.voices/Data/Library/Logs/SpokenVoice/engine.log`

## How it works

- **The app**, `Spoken Players Voicepack.app`, installs the voices in
  `~/Library/Application Support/Spoken Players Voicepack/`: each model in `voices/<model>/`
  (`model.onnx`, downloaded from Hugging Face at the commit the app was built with and checked against
  its SHA-256, kept beside it in `model.onnx.sha256`; `tokens.txt` and `voice.json` from the app), and
  espeak-ng's data in `espeak-ng-data/`. A model's `model.onnx` is put in place only once it is whole
  and checked, so a voice never shows half downloaded. It remembers the game in `game.txt`.
- **The voices' extension**, `Contents/PlugIns/SpokenVoices.appex` in the app, is an Audio Unit of the
  kind macOS calls a speech synthesizer (`AVSpeechSynthesisProviderAudioUnit`, macOS 13). macOS lists
  its voices among its own for every app, WoW among them, and loads it (in a process of its own, one
  per app speaking) when an app speaks with one. It lists one voice per installed model, named as the
  Windows setup names it, and hands each line to the engine. It must be sandboxed (macOS loads no
  other); its entitlements let it read the voices' folder, nothing else.
- **The engine**, `macos/engine` (Rust, with sherpa-onnx, ONNX Runtime and espeak-ng linked in
  statically), speaks as the Windows engine does (DOCS.md): the speaker code (`{sp:3}`), the group map
  and hidden senders (`spmap:`/`spwho:` bookmarks), rate, pitch and volume, a sentence at a time, the
  models kept loaded in the same cache (as many as fit in a tenth of the RAM; a file `MaxModels` in
  the voices' folder holding a number sets it instead), and loading ahead as on Windows: the
  extension keeps a record of which models spoke (`usage.txt` beside its log), and 20 s after a
  process's first line loads the most used ones, one at a time, while no line is spoken (a model
  takes 1 to 3 s to load). A file `Preload` holding 0 in the voices' folder turns that off.
- **What WoW hands over.** WoW says the addon's text as a plain string. macOS (up to 26) reads any tags in it
  itself and hands the extension SSML, the addon's SAPI tags renamed but with their attributes:
  `{sp:3}<pitch middle="2">Hi</pitch>` at WoW's rate and volume arrives as
  `<speak><lang xml:lang="en-US"><prosody rate="160%" volume="-6dB">{sp:3}<unknown middle="2">Hi</unknown></prosody></lang></speak>`.
  The engine (`macos/engine/src/markup.rs`) reads tags by their attributes: `speed`/`absspeed` as
  SAPI's rate, `middle`/`absmiddle` its pitch, `level` its volume, `msec` a silence, `mark` a
  bookmark; the prosody's rate as the SAPI rate WoW was given (`SpeakText`'s -10 to 10, which arrives as 0% to
  400%, 1 as 130%), so speech is as fast as on Windows,
  its volume as a gain.
- **macOS 27 reads no tags in a plain string.** The same line arrives with its tags escaped, as text to
  be read out: `<speak>{sp:3}&lt;pitch middle=&quot;2&quot;&gt;Hi&lt;/pitch&gt;</speak>`. The engine makes
  them tags again, but only those the line starts with, before its first word, and only the addon's
  own (`pitch`, `rate`, `volume`, `bookmark`, each with nothing but its own attributes) with their end
  tags at the line's end. What comes after the first word is chat, and stays text.
- **What the addon must mind on macOS** (unlike SAPI):
  - a line must be well formed: an unclosed or mismatched tag, or an attribute without quotes, makes
    macOS cancel the line and leaves that WoW session's text to speech silent; a lone `<` in a line
    drops the rest of it (macOS 26). Chat text must have its `<` and `&` escaped or taken out, as the
    addon does (0.24.1: `Text.Unmarked`);
  - a line with no text at all (only a bookmark, as the group map's lines) never reaches the voice:
    it needs some text (any; a group map line is not said), which the addon gives it (0.24.1: a full stop);
  - the macOS client gives every speech event the utterance ID 0 and sends no update event, so the
    addon (0.22.5 to 0.24.1) takes each line for unfinished and waits out its time limit, 7 to
    10 s, before the next. Until the addon matches such events to its lines in order, the small
    addon `SpokenPlayers_MacFix` does: it gives each ID-0 event an ID of its own before Spoken
    Players sees it (a started event a new one, a finished or failed one the oldest started line's),
    and changes no file of Spoken Players, so the addon's updates leave it in place.
    `patch-addon.sh` installs it in every game folder (`bash macos/patch-addon.sh`; again only if a
    game patch marks it out of date).

## Building

On a Mac with Xcode (or its command line tools, `xcode-select --install`) and
[Rust](https://rustup.rs):

```
bash macos/build.sh
```

It builds `out/mac/Spoken Players Voicepack.app` and `out/SpokenPlayersVoicepack-Mac.zip`, for Apple
silicon and Intel (`ARCHS=arm64` for Apple silicon only), the models to download from the latest
commit of the Hugging Face repository, which it checks to have every model as
`engine/dist/voices-info` has it (as `tools/Build-Installer.ps1` does). The first build downloads
sherpa-onnx's prebuilt static libraries (its release 1.13.8).

It is signed ad hoc: that runs on the Mac that built it, and on others once the quarantine is
removed (above). With an Apple developer account, `SIGN_IDENTITY="Developer ID Application: ..."`
signs it with that certificate instead, and `NOTARY_PROFILE=<profile>` (stored with `xcrun notarytool
store-credentials`) has Apple notarize it and staples the ticket to the app before it is zipped: such
an app opens on any Mac without the Terminal step.

`cargo test` in `macos/engine` tests the markup, the speaker code, the group map and the voices'
names. To try a voice without the extension:

```
cd macos/engine
cargo run --release --example say -- "$HOME/Library/Application Support/Spoken Players Voicepack" orc_male '{sp:4}For the Horde!' out.wav
```

| File | What it is |
|---|---|
| `engine/src/lib.rs` | the engine: the voices, the model cache, speaking, the C functions |
| `engine/src/markup.rs` | the SSML macOS hands over, read into runs, silences and bookmarks |
| `engine/src/log.rs` | its log |
| `engine/include/spoken_voice.h` | the C functions, for Swift |
| `Voices/` | the voices' extension: `SpokenVoices.swift`, `Info.plist`, `Voices.entitlements` |
| `App/` | the app: `Installer.swift` (installing, checking, removing), `main.swift` (its window and options) |
| `build.sh` | the build |
| `SpokenPlayers_MacFix/` | the fix for the addon's line timing on macOS (above) |
| `patch-addon.sh` | its installer |
| `THIRD-PARTY-NOTICES.md` | what is built into the extension, and its licenses |
