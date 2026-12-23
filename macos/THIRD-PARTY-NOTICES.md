# Third-party notices: macOS

The Spoken Players Voicepack for macOS (the app, `Spoken Players Voicepack.app`, and the voices'
extension in it, `SpokenVoices.appex`, which has the engine built in) is free software under the GNU
General Public License, version 3 or (at your option) any later version: [LICENSE](../LICENSE). It has
to be: the engine has espeak-ng, which is GPL-3.0, built into it. Its complete source code:
https://github.com/f-rolf/spoken-players-voicepack

The voices' extension has the following built into it, each under its own license. The full texts
are in [licenses/](../licenses) (and in the app, in `Contents/Resources/licenses`).

## Built into the engine

| Component | License | Source |
|---|---|---|
| **espeak-ng** (text to phonemes, with **ucd-tools**), by Jonathan Duddington, Reece H. Dunn and the espeak-ng contributors | GPL-3.0-or-later ([LICENSE](../LICENSE)) | https://github.com/espeak-ng/espeak-ng |
| **espeak-ng's data** (`engine/dist/espeak-ng-data`, installed with the voices), as packaged by the sherpa-onnx project | GPL-3.0-or-later ([LICENSE](../LICENSE)) | https://github.com/espeak-ng/espeak-ng, https://github.com/k2-fsa/sherpa-onnx/releases/tag/tts-models |
| **sherpa-onnx** 1.13.8 (speech synthesis around the models), by Xiaomi Corporation and the k2-fsa contributors, with its Rust bindings (`sherpa-onnx`, `sherpa-onnx-sys`) | Apache-2.0 ([licenses/Apache-2.0.txt](../licenses/Apache-2.0.txt)) | https://github.com/k2-fsa/sherpa-onnx |
| **ONNX Runtime** (runs the models), by Microsoft Corporation | MIT ([licenses/MIT-onnxruntime.txt](../licenses/MIT-onnxruntime.txt)) | https://github.com/microsoft/onnxruntime |
| **piper-phonemize** (Piper's phonemes from espeak-ng), by Michael Hansen | MIT ([licenses/MIT-piper-phonemize.txt](../licenses/MIT-piper-phonemize.txt)) | https://github.com/rhasspy/piper-phonemize |
| **kaldi-native-fbank**, **kaldi-decoder**, **kaldifst** (parts of sherpa-onnx's build), by Xiaomi Corporation and contributors | Apache-2.0 ([licenses/Apache-2.0.txt](../licenses/Apache-2.0.txt)) | https://github.com/csukuangfj/kaldi-native-fbank, https://github.com/k2-fsa/kaldi-decoder, https://github.com/k2-fsa/kaldifst |
| **OpenFst** (in sherpa-onnx's build), by Google and contributors | Apache-2.0 ([licenses/Apache-2.0.txt](../licenses/Apache-2.0.txt)) | https://www.openfst.org |
| **simple-sentencepiece** (in sherpa-onnx's build), by the k2-fsa contributors | Apache-2.0 ([licenses/Apache-2.0.txt](../licenses/Apache-2.0.txt)) | https://github.com/pkufool/simple-sentencepiece |
| **KISS FFT** (in sherpa-onnx's build), by Mark Borgerding | BSD-3-Clause ([licenses/BSD-3-Clause-kissfft.txt](../licenses/BSD-3-Clause-kissfft.txt)) | https://github.com/mborgerding/kissfft |
| `serde`, `serde_core`, `serde_json`, `itoa`, `memchr`, `zmij` (Rust crates used by the bindings) | MIT or Apache-2.0 (memchr: Unlicense or MIT), used under MIT ([licenses/MIT-rust-crates.txt](../licenses/MIT-rust-crates.txt)) | https://crates.io |
| The Rust standard library | MIT or Apache-2.0 | https://github.com/rust-lang/rust |

The C++ runtime is macOS' own (libc++, part of the system). The sherpa-onnx libraries are the
project's own prebuilt static releases (`sherpa-onnx-v1.13.8-osx-arm64-static-lib` and
`sherpa-onnx-v1.13.8-osx-x64-static-lib`), which the `sherpa-onnx-sys` crate downloads at the first
build; the components above are what those releases are made of.

## Not built into the engine

- **The voice models** are separate files the engine loads (`model.onnx`, `tokens.txt`, `voice.json`
  per race), published on their own, under their own terms. They are Piper (VITS) models.
- **The app** is built with Apple's Swift compiler and uses only macOS' own frameworks.
- **The Spoken Players addon** is a separate program (on CurseForge): it talks to WoW, not to the engine.
