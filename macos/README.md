# Native neural character voices for WoW

The default Mac build provides 46 race/body-type voices from the original neural
models. Orc body type 1 uses the original **Thrall** speaker, with neutral pitch and
pace. The other races use selected character speakers from their own models, such as
Jaina, Anduin, Brann, Tyrande and Baine. Models without a named character use a player
voice. These are existing neural models running natively on Mac, not newly trained
voices or Apple system-voice imitations.

## Build and install

Requires macOS 14+, Apple Silicon, Python 3.12+, and Apple's Command Line Tools
(`xcode-select --install`). Full Xcode, Rust and Wine are not required. Run from the
repository root:

```sh
python3 macos/prepare.py --all
python3 macos/build.py
python3 macos/install.py
open '/Applications/Spoken Players.app'
```

The original model set is about 3.5 GB. Downloads use a pinned Hugging Face revision
and verify SHA-256 and size. The native runtime and header also have pinned hashes.
Cached downloads are reused. The default build includes the 46 selected race models.

Install **Spoken Players - Chat TTS** through CurseForge. Refresh voices in the native
app, allow up to 30 seconds for registration, fully restart WoW, then type `/sp`.
The selected character is included in each voice name, for example
**Spoken Players Orc Male Thrall**. The addon's existing support for newer model names
maps each curated voice to the correct race/body type without Lua modifications.
It sees one character speaker per model, rather than a list of unrelated aliases.
Its existing allied-race fallback mappings still apply.

The app is signed ad hoc for local development. Public distribution requires an
appropriate Developer ID signature and notarization; this is not a notarized release.
For cloud-backed workspaces that inject Finder metadata during signing:

```sh
SPOKEN_MAC_BUILD_DIR=/private/tmp/spoken-players-build python3 macos/build.py
python3 macos/install.py --app '/private/tmp/spoken-players-build/Spoken Players.app'
```

## Preview and choose speakers

`macos/neural_profiles.py` selects an actual speaker name from each model's metadata.
The build resolves it to its original speaker index and includes the character name
in the registered voice. Thrall resolves to `orc_male`, speaker 4. Inference settings
come from the original model's `voice.json`. Additional pitch and rate are neutral
unless WoW or the addon explicitly requests changes.

```sh
python3 macos/make_previews.py /tmp/spoken-players-previews \
  --app '/Applications/Spoken Players.app'
open /tmp/spoken-players-previews/index.html
```

Every preview speaks the same line. The gallery names the character used by each race
and body type. Change a selection in `neural_profiles.py` to audition another speaker,
then rebuild, regenerate previews and reinstall. Speaker names are validated against
`engine/dist/voices-info/<model>/voice.json`; missing names fail the build.

## Native WoW queue compatibility

The neural build includes `SpokenPlayersMac`, a companion addon installed beside
SpokenPlayers wherever it is already present under `/Applications/World of Warcraft`.
It keeps the library to the current curated neural characters, including race/body
type coverage, and hides Apple novelty voices and older presets in Spoken Players.
It leaves macOS's system voice library and the upstream addon files untouched. WoW's
trailing language labels (such as `[en-US]`) are removed for matching and display;
previously saved selections with those labels still resolve to the current voices.

The native client can reuse utterance ID `0` for every line. The upstream addon
remembers an utterance ID for a minute; later lines can attach to an old preview
and wait for their estimated duration plus the timeout margin. The companion maps
each zero-ID playback lifecycle to a separate private ID. Nonzero IDs retain their
original handling. It requests the next queued message as soon as playback finishes.

After installation, **fully quit and reopen WoW** so it discovers the new addon.
To install only the companion with an already installed neural app:

```sh
python3 macos/install_addon.py
```

Remove `Interface/AddOns/SpokenPlayersMac` to restore the upstream library and event
handling. CurseForge can update the original addon independently.

The regression test runs against a separately obtained upstream addon (not bundled
in this repository). With Lua 5.1 installed, generate the companion through a build,
then run:

```sh
lua macos/tests/native_addon.lua /path/to/SpokenPlayers \
  'macos/build/Spoken Players.app/Contents/Resources/SpokenPlayersMac' baseline
lua macos/tests/native_addon.lua /path/to/SpokenPlayers \
  'macos/build/Spoken Players.app/Contents/Resources/SpokenPlayersMac'
```

The fixed-duration replay reproduces a 5.8-second idle gap before the fix and zero
addon-imposed wait afterwards. It covers prior previews, chat-only queues, voice
filtering, late discovery, failures, duplicate starts, skipping, and both event payload
formats. This is a deterministic replay, not an in-game latency measurement. Voice
synthesis still adds its own startup time; unchanged Thrall models measured about
1–1.5 seconds through macOS on the development machine.

## Verify

```sh
macos/build/speech-tests
'/Applications/Spoken Players.app/Contents/MacOS/voice-tool' list
'/Applications/Spoken Players.app/Contents/MacOS/voice-tool' system-test \
  'Spoken Players Orc Male Thrall' 'For the Horde.' /tmp/spoken-orc.wav
'/Applications/Spoken Players.app/Contents/MacOS/voice-tool' system-cancel-test \
  'Spoken Players Orc Male Thrall'
```

`system-test` exercises macOS voice discovery, loading, synthesis and rendering. It
reports first non-silent audio latency and requires non-silent audio plus a bookmark
from the requested provider, so fallback speech cannot pass. `system-cancel-test` briefly plays an utterance, cancels it, then
verifies that the next line generates audio. `synthesize RESOURCES MODEL TEXT WAV`
tests the selected model directly. `profiles RESOURCES` prints the actual character
and source-speaker index for every voice.

Parser tests cover speaker codes, SAPI tags inside Apple's SSML, nested prosody,
entities, shaped punctuation and malformed input. For in-game diagnostics, copy
`macos/SpokenPlayersMacCheck` into `Interface/AddOns`. `/spmac` counts voices and asks
for an Orc sample; `/spmac list` lists them. A requested sample does not itself prove
audible playback. The helper records its last playback event on logout.

## Implementation and limits

- `SpeechEngine.mm`: SSML/SAPI parsing, speaker selection, sherpa-onnx inference,
  bounded process-wide cache, cancellation and PCM output.
- `SpeechProvider.mm`: sandboxed `AVSpeechSynthesisProviderAudioUnit`, one registered
  voice per race/body-type preset, plus synthesis metadata for verification.
- `VoiceApp.mm` and `VoiceTool.mm`: native voice picker and diagnostics.
- `prepare.py`, `build.py`, `install.py`: verified model downloads, native build,
  signing and atomic bundle replacement.

The provider buffers an utterance before rendering; it does not yet stream the first
sentence or emit word-level timing. Pitch uses the original engine's resampling
approach. It accepts 22,050 Hz models and currently targets Apple Silicon.
The original Windows Rust engine remains unchanged.

Two alternative builds remain available for comparison:

```sh
python3 macos/build.py --backend onnx   # all original models and their speaker IDs
python3 macos/build.py --backend apple  # tuned Apple system voices, no model downloads
```

`--models orc_male` restricts any build to selected models. The optional Apple build
uses `apple_profiles.py`, `AppleSpeechEngine.mm` and a bundled XPC helper. Apple speech
runs outside the restricted Audio Unit process; the extension keeps its sandbox,
without an Audio Unit hosting exception or network service. The helper launches on
request and uses the voice manager's user privileges.

To remove: quit the voice manager, unregister its extension with `pluginkit -r` and
the full extension path, then move `Spoken Players.app` to Trash. The original addon
can continue using the Mac's other voices. Remove the diagnostic addon separately.

## References

- [Apple: custom speech-provider sample](https://developer.apple.com/documentation/avfaudio/creating-a-custom-speech-synthesizer)
- [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), runtime version 1.13.8
- [Original addon](https://www.curseforge.com/wow/addons/spoken-players-chat-tts)

GPL-3.0-or-later; see the repository's license and third-party notices. The voice
models are published separately under their own terms.
