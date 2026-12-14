#!/usr/bin/env python3
"""Install the generated Mac companion alongside existing Spoken Players addons."""
import argparse
import json
from pathlib import Path
import shutil
import tempfile
from addon import package

GAME = Path("/Applications/World of Warcraft")
MANIFEST = Path("/Applications/Spoken Players.app/Contents/PlugIns/SpokenPlayersSpeech.appex/Contents/Resources/voices.json")


def install_available(source, game=GAME):
    installed = []
    for flavor in ("_retail_", "_forever_", "_classic_", "_classic_era_"):
        addons = game / flavor / "Interface/AddOns"
        if not (addons / "SpokenPlayers/SpokenPlayers.toc").is_file():
            continue
        destination = addons / "SpokenPlayersMac"
        marker = destination / "SpokenPlayersMac.toc"
        if destination.is_symlink() or (destination.exists() and (not marker.is_file() or "## Title: Spoken Players Mac\n" not in marker.read_text())):
            raise RuntimeError(f"Refusing to overwrite an unrecognized addon: {destination}")
        # Replace our own three files only. Preserve the upstream addon and settings.
        destination.mkdir(exist_ok=True)
        for path in source.iterdir():
            if path.is_file(): shutil.copyfile(path, destination / path.name)
        installed.append(destination)
        print(f"Installed {destination}")
    if not installed: print("No existing SpokenPlayers addon found; copy SpokenPlayersMac into Interface/AddOns manually.")
    return installed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, default=MANIFEST)
    parser.add_argument("--game", type=Path, default=GAME)
    args = parser.parse_args()
    manifest = json.loads(args.manifest.read_text())
    if not manifest or any(entry.get("backend") != "onnx" or "character" not in entry for entry in manifest):
        parser.error("The current curated neural library is required.")
    with tempfile.TemporaryDirectory(prefix="spoken-addon-") as temporary:
        source = package(Path(temporary) / "SpokenPlayersMac", manifest)
        install_available(source, args.game)


if __name__ == "__main__": main()
