#!/usr/bin/env python3
"""Install the locally built native app and register its speech extension."""
import argparse
from pathlib import Path
import plistlib
import shutil
import subprocess
from build import APP, run
from install_addon import install_available

IDENTIFIER = "ee.sahnet.spokenplayers.macos"


def bundle_identifier(app):
    with (app / "Contents/Info.plist").open("rb") as handle:
        return plistlib.load(handle).get("CFBundleIdentifier")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=APP)
    parser.add_argument("--destination", type=Path, default=Path("/Applications/Spoken Players.app"))
    args = parser.parse_args()
    app, destination = args.app.resolve(), args.destination.resolve()
    if app == destination: parser.error("Build and installation paths must differ.")
    if bundle_identifier(app) != IDENTIFIER: parser.error("Source is not a Spoken Players Mac app.")
    run("codesign", "--verify", "--deep", "--strict", app)
    if destination.exists() and bundle_identifier(destination) != IDENTIFIER:
        parser.error("Refusing to replace another application.")
    stage = destination.with_suffix(".installing")
    backup = destination.with_suffix(".previous")
    if stage.exists() or backup.exists(): parser.error("A previous install is unfinished; restore/remove .installing or .previous first.")
    destination.parent.mkdir(parents=True, exist_ok=True)
    try:
        run("ditto", app, stage)
        run("codesign", "--verify", "--deep", "--strict", stage)
        if destination.exists(): destination.rename(backup)
        stage.rename(destination)
    except Exception:
        if backup.exists() and not destination.exists(): backup.rename(destination)
        if stage.exists(): shutil.rmtree(stage)
        raise
    if backup.exists(): shutil.rmtree(backup)
    extension = destination / "Contents/PlugIns/SpokenPlayersSpeech.appex"
    run("/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister", "-f", destination)
    run("pluginkit", "-a", extension)
    run("pluginkit", "-e", "use", "-i", IDENTIFIER + ".speech")
    # macOS can keep the old provider executable alive after a bundle update.
    subprocess.run(["pkill", "-x", "SpokenPlayersSpeech"], check=False)
    run(destination / "Contents/MacOS/voice-tool", "refresh")
    companion = destination / "Contents/Resources/SpokenPlayersMac"
    if companion.exists(): install_available(companion)
    print(f"Installed {destination}. Allow up to 30 seconds for voice discovery, then restart WoW.")


if __name__ == "__main__": main()
