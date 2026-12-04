#!/usr/bin/env python3
"""Build a native Apple Silicon app and speech-provider extension using Command Line Tools."""
import argparse
import json
import os
import plistlib
from pathlib import Path
import shutil
import subprocess
from prepare import CACHE, HERE, REPO, sha256, voice_name
from apple_profiles import profiles
from neural_profiles import profiles as neural_profiles
from addon import package as package_addon

BUILD = Path(os.environ.get("SPOKEN_MAC_BUILD_DIR", HERE / "build")).resolve()
APP = BUILD / "Spoken Players.app"
EXT = APP / "Contents/PlugIns/SpokenPlayersSpeech.appex"
RESOURCES = EXT / "Contents/Resources"


def run(*args):
    subprocess.run([str(x) for x in args], check=True)


def plist(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("wb") as handle: plistlib.dump(value, handle)


def bundle_info(identifier, executable, package):
    return dict(CFBundleIdentifier=identifier, CFBundleExecutable=executable, CFBundleName=executable,
        CFBundleDisplayName="Spoken Players", CFBundlePackageType=package,
        CFBundleVersion="1", CFBundleShortVersionString="0.1.0", LSMinimumSystemVersion="14.0")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--backend", choices=("neural", "apple", "onnx"), default="neural")
    parser.add_argument("--models", nargs="*", help="Build only selected voice profiles")
    args = parser.parse_args()
    needs_models = args.backend != "apple"
    manifest = profiles() if args.backend == "apple" else (neural_profiles() if args.backend == "neural" else [])
    models = sorted(p for p in (CACHE / "voices").glob("*") if (p / "model.onnx").exists()) if needs_models else []
    if args.backend == "onnx":
        manifest = [dict(model=p.name, name=voice_name(p.name), identifier=f"ee.sahnet.spokenplayers.voice.{p.name}") for p in models]
    if args.models:
        unknown = set(args.models)-{entry["model"] for entry in manifest}
        if unknown: parser.error(f"Unknown voice profiles: {', '.join(sorted(unknown))}")
        manifest = [entry for entry in manifest if entry["model"] in args.models]
    models = [p for p in models if p.name in {entry["model"] for entry in manifest}]
    if needs_models and (not manifest or {p.name for p in models} != {entry["model"] for entry in manifest}):
        raise SystemExit("Missing voice models. Run python3 macos/prepare.py --all first.")
    for folder in models:
        digest, size = (REPO / "engine/dist/voices-info" / folder.name / "model.onnx.sha256").read_text().split()
        if sha256(folder / "model.onnx") != digest or (folder / "model.onnx").stat().st_size != int(size):
            raise SystemExit(f"Model verification failed: {folder.name}")
    if APP.exists(): shutil.rmtree(APP)
    for bundle in (APP, EXT):
        (bundle / "Contents/MacOS").mkdir(parents=True)
        (bundle / "Contents/Frameworks").mkdir()
        for name in (("libsherpa-onnx-c-api.dylib", "libonnxruntime.dylib") if needs_models else ()):
            destination = bundle / "Contents/Frameworks" / name
            shutil.copy2(CACHE / "runtime" / name, destination)
            run("codesign", "--force", "--sign", "-", destination)
    RESOURCES.mkdir()
    if needs_models: shutil.copytree(REPO / "engine/dist/espeak-ng-data", RESOURCES / "espeak-ng-data")
    for folder in models:
        shutil.copytree(folder, RESOURCES / "voices" / folder.name)
    (RESOURCES / "voices.json").write_text(json.dumps(manifest, indent=2))
    if args.backend == "neural":
        package_addon(APP / "Contents/Resources/SpokenPlayersMac", manifest)
    shutil.copy2(REPO / "LICENSE", RESOURCES / "LICENSE")
    shutil.copy2(REPO / "THIRD-PARTY-NOTICES.md", RESOURCES / "THIRD-PARTY-NOTICES.md")
    shutil.copytree(REPO / "licenses", RESOURCES / "licenses")
    app_info = bundle_info("ee.sahnet.spokenplayers.macos", "SpokenPlayers", "APPL")
    app_info["NSPrincipalClass"] = "NSApplication"
    app_info["SPVoiceBackend"] = args.backend
    plist(APP / "Contents/Info.plist", app_info)
    extension_info = bundle_info("ee.sahnet.spokenplayers.macos.speech", "SpokenPlayersSpeech", "XPC!")
    extension_info["NSExtension"] = dict(NSExtensionPointIdentifier="com.apple.AudioUnit",
        NSExtensionPrincipalClass="SPSynthesisFactory", NSExtensionAttributes=dict(AudioComponents=[dict(
            name="Spoken Players: Race Voices", description="Native Spoken Players neural voices",
            manufacturer="SpPl", subtype="SpVk", type="ausp", version=1, sandboxSafe=True,
            tags=["Speech Synthesizer"])]))
    plist(EXT / "Contents/Info.plist", extension_info)
    plist(BUILD / "extension.entitlements", {"com.apple.security.app-sandbox":True})
    flags = ["xcrun", "clang++", "-arch", "arm64", "-mmacosx-version-min=14.0", "-fobjc-arc", "-std=c++17", "-O2",
        "-framework", "AVFoundation", "-framework", "AudioToolbox", "-framework", "Cocoa",
        "-Wl,-rpath,@loader_path/../Frameworks"]
    if needs_models: flags += ["-DSP_ENABLE_ONNX", "-I", CACHE / "include", "-L", CACHE / "runtime", "-lsherpa-onnx-c-api"]
    engine = [HERE / "SpeechEngine.mm", HERE / "AppleSpeechEngine.mm"]
    extension_flags = ["-DSP_APPLE_EXTENSION"] if args.backend == "apple" else []
    if args.backend == "apple":
        service = EXT / "Contents/XPCServices/AppleSpeech.xpc"
        (service / "Contents/MacOS").mkdir(parents=True)
        (service / "Contents/Resources").mkdir()
        shutil.copyfile(RESOURCES / "voices.json", service / "Contents/Resources/voices.json")
        service_info = bundle_info("ee.sahnet.spokenplayers.macos.speech.apple", "AppleSpeech", "XPC!")
        service_info["XPCService"] = {"ServiceType":"Application", "RunLoopType":"NSRunLoop", "JoinExistingSession":True}
        plist(service / "Contents/Info.plist", service_info)
        run(*flags, *engine, HERE / "AppleSpeechService.mm", "-o", service / "Contents/MacOS/AppleSpeech")
        run("codesign", "--force", "--sign", "-", service)
    run(*flags, "-fapplication-extension", *extension_flags, *engine, HERE / "AppleSpeechClient.mm", HERE / "SpeechProvider.mm",
        "-Wl,-e,_NSExtensionMain", "-o", EXT / "Contents/MacOS/SpokenPlayersSpeech")
    run(*flags, *engine, HERE / "VoiceTool.mm", "-o", APP / "Contents/MacOS/voice-tool")
    run(*flags, HERE / "VoiceApp.mm", "-o", APP / "Contents/MacOS/SpokenPlayers")
    run(*flags, *engine, HERE / "Tests.mm", "-o", BUILD / "speech-tests",
        f"-Wl,-rpath,{CACHE / 'runtime'}")
    # File-provider-backed Documents folders can attach FinderInfo to new bundles.
    # Clear metadata only on our generated app, never on input files.
    run("xattr", "-cr", APP)
    run("codesign", "--force", "--sign", "-", "--entitlements", BUILD / "extension.entitlements", EXT)
    run("codesign", "--force", "--sign", "-", APP)
    run("codesign", "--verify", "--deep", "--strict", APP)
    print(f"Built {APP}\nResources: {RESOURCES}\nModel voices: {len(manifest)}")


if __name__ == "__main__": main()
