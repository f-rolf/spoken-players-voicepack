#!/usr/bin/env python3
"""Fetch the pinned native runtime and hash-checked models. Requires Python 3.12+."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
from pathlib import Path
import shutil
import subprocess
import tarfile

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
CACHE = HERE / ".cache"
VERSION = "1.13.8"
REVISION = "67819c2128a01391ba731dad70d244da3048989f"
RUNTIME_SHA = "ae77050cdae565496059d96f5ab33d77b397a0864282a4e4a26e3b3b3effb948"
HEADER_SHA = "2a1b95084be8fd1deb3228fcad2fd3f7f0258b64582f7402281ec174c7b7f4ce"
RACES = dict(human="Human", dwarf="Dwarf", nightelf="Night Elf", gnome="Gnome", skyborne="Skyborne",
    orc="Orc", undead="Undead", tauren="Tauren", troll="Troll", bloodelf="Blood Elf", voidelf="Void Elf",
    nightborne="Nightborne", darkiron="Dark Iron", earthen="Earthen", mechagnome="Mechagnome",
    zandalari="Zandalari", kultiran="Kul Tiran", draenei="Draenei", worgen="Worgen", goblin="Goblin",
    pandaren="Pandaren", vulpera="Vulpera", dracthyr="Dracthyr")


def sha256(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def fetch(url, path, digest):
    if path.exists() and sha256(path) == digest:
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(path.suffix + ".download")
    print(f"Downloading {url}", flush=True)
    subprocess.run(["curl", "--fail", "--silent", "--show-error", "--location", "--retry", "2", "--connect-timeout", "30",
        "--max-time", "600", "--output", str(temporary), url], check=True)
    if sha256(temporary) != digest:
        temporary.unlink()
        raise ValueError(f"SHA-256 mismatch: {path.name}")
    temporary.replace(path)


def voice_name(model):
    if model == "leaders": return "Spoken Players Leader Voices"
    if model == "murloc": return "Spoken Players Murlocs"
    race, sex, *variant = model.split("_", 2)
    name = f"Spoken Players {RACES[race]} {sex.title()}"
    return name + (" " + variant[0].replace("_", " ").title() if variant else "")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("models", nargs="*", help="Model directory names, e.g. orc_male human_female")
    parser.add_argument("--all", action="store_true", help="Download every model (about 3.5 GB)")
    parser.add_argument("--list", action="store_true", help="Show available models and exit")
    args = parser.parse_args()
    available = sorted(p.name for p in (REPO / "engine/dist/voices-info").iterdir() if p.is_dir())
    if args.list:
        print("\n".join(available)); return
    chosen = available if args.all else (args.models or ["orc_male"])
    for model in chosen:
        if model not in available: parser.error(f"Unknown model: {model}")
    if subprocess.check_output(["uname", "-m"], text=True).strip() != "arm64":
        parser.error("This initial native build requires an Apple Silicon Mac.")
    archive = CACHE / "runtime.tar.bz2"
    fetch(f"https://github.com/k2-fsa/sherpa-onnx/releases/download/v{VERSION}/sherpa-onnx-v{VERSION}-osx-arm64-shared-lib.tar.bz2", archive, RUNTIME_SHA)
    with tarfile.open(archive) as tar:
        tar.extractall(CACHE / "extracted", filter="data")
    libraries = CACHE / "runtime"
    libraries.mkdir(parents=True, exist_ok=True)
    for name in ("libsherpa-onnx-c-api.dylib", "libonnxruntime.dylib"):
        shutil.copy2(CACHE / f"extracted/sherpa-onnx-v{VERSION}-osx-arm64-shared-lib/lib" / name, libraries / name)
    fetch(f"https://raw.githubusercontent.com/k2-fsa/sherpa-onnx/v{VERSION}/sherpa-onnx/c-api/c-api.h", CACHE / "include/c-api.h", HEADER_SHA)
    def prepare_model(model):
        source = REPO / "engine/dist/voices-info" / model
        destination = CACHE / "voices" / model
        digest, size = (source / "model.onnx.sha256").read_text().split()
        fetch(f"https://huggingface.co/sahnetee/spoken-players/resolve/{REVISION}/{model}/model.onnx", destination / "model.onnx", digest)
        if (destination / "model.onnx").stat().st_size != int(size): raise ValueError(f"Size mismatch: {model}")
        for name in ("tokens.txt", "voice.json", "model.onnx.sha256"):
            shutil.copy2(source / name, destination / name)
    with ThreadPoolExecutor(max_workers=4) as executor:
        list(executor.map(prepare_model, chosen))
    print(f"Ready. Run python3 macos/build.py to build all downloaded voices ({len(chosen)} selected this run).")


if __name__ == "__main__": main()
