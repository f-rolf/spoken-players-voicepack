"""Package the local WoW compatibility addon for the curated neural library."""
import json
from pathlib import Path
import shutil

HERE = Path(__file__).resolve().parent


def package(destination, manifest):
    destination = Path(destination)
    if destination.exists():
        shutil.rmtree(destination)
    shutil.copytree(HERE / "SpokenPlayersMac", destination)
    lines = ["-- Generated from the current native voice manifest.", "local _, private = ...", "private.names = {"]
    for entry in manifest:
        name = entry["name"]
        if not name.startswith("Spoken Players "):
            raise ValueError(f"Unexpected native voice name: {name}")
        canonical = "Spoken " + name[len("Spoken Players "):]
        lines.append(f"    [{json.dumps(name)}] = {json.dumps(canonical)},")
    lines.append("}")
    lines.append("private.speakers = {")
    for entry in manifest:
        canonical = "Spoken " + entry["name"][len("Spoken Players "):]
        lines.append(f"    [{json.dumps(canonical)}] = {int(entry['sourceSpeaker'])},")
    lines.append("}\n")
    (destination / "Library.lua").write_text("\n".join(lines))
    return destination
