#!/usr/bin/env python3
"""Build a complete offline Apple Silicon Installer package from a verified app.

The target Mac needs neither Python nor build tools. It receives the app, all 46
curated neural models, the original addon and the native companion in one package.
"""
import argparse
import json
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile
import xml.etree.ElementTree as ET

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
IDENTIFIER = "ee.sahnet.spokenplayers.macos"
SUPPORT = Path("Library/Application Support/Spoken Players")
LAUNCH_LABEL = IDENTIFIER + ".register"


def run(*command):
    subprocess.run([str(value) for value in command], check=True)


def validate(app, addon):
    with (app / "Contents/Info.plist").open("rb") as handle:
        info = plistlib.load(handle)
    if info.get("CFBundleIdentifier") != IDENTIFIER or info.get("SPVoiceBackend") != "neural":
        raise ValueError("Build the curated neural Mac app before packaging.")
    resources = app / "Contents/PlugIns/SpokenPlayersSpeech.appex/Contents/Resources"
    voices = json.loads((resources / "voices.json").read_text())
    if len(voices) != 46 or len({voice["model"] for voice in voices}) != 46:
        raise ValueError("The complete set of 46 curated race/body-type voices is required.")
    for voice in voices:
        if voice.get("backend") != "onnx" or "sourceSpeaker" not in voice or "character" not in voice:
            raise ValueError("Only the curated neural character library can be packaged.")
        for name in ("model.onnx", "tokens.txt", "voice.json"):
            if not (resources / "voices" / voice["model"] / name).is_file():
                raise ValueError(f"Missing bundled voice file: {voice['model']}/{name}")
    companion = app / "Contents/Resources/SpokenPlayersMac"
    for name in ("SpokenPlayersMac.toc", "Library.lua", "Native.lua"):
        if not (companion / name).is_file():
            raise ValueError(f"Missing generated companion: {name}")
    for name in ("SpokenPlayers.toc", "Core.lua", "Speech.lua", "Voices.lua"):
        if not (addon / name).is_file():
            raise ValueError(f"Missing original SpokenPlayers addon file: {name}")
    # The bundle seal covers the embedded models and companion as well as native code.
    run("codesign", "--verify", "--deep", "--strict", app)
    return companion


def write_plist(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("wb") as handle:
        plistlib.dump(value, handle)


def build(app, addon, output, version, signing_identity=None):
    companion = validate(app, addon)
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="spoken-offline-package-", dir="/private/tmp") as temporary:
        work = Path(temporary)
        stage = work / "root"
        staged_app = stage / "Applications/Spoken Players.app"
        staged_app.parent.mkdir(parents=True)
        run("ditto", app, staged_app)
        addon_payload = stage / SUPPORT / "AddOns"
        addon_payload.mkdir(parents=True)
        run("ditto", addon, addon_payload / "SpokenPlayers")
        run("ditto", companion, addon_payload / "SpokenPlayersMac")
        shutil.copyfile(HERE / "package-scripts/register-user.sh", stage / SUPPORT / "register-user.sh")
        (stage / SUPPORT / "register-user.sh").chmod(0o755)
        write_plist(stage / f"Library/LaunchAgents/{LAUNCH_LABEL}.plist", {
            "Label": LAUNCH_LABEL,
            "ProgramArguments": ["/bin/bash", "/" + str(SUPPORT / "register-user.sh")],
            "RunAtLoad": True,
            "LimitLoadToSessionType": "Aqua",
        })
        (stage / SUPPORT / "README.txt").write_text(
            "Spoken Players offline installation\n\n"
            "The app includes the complete curated neural library. No network download is needed.\n"
            "The bundled addon is installed into detected World of Warcraft game folders.\n"
            "Existing main addon installations and saved settings are preserved.\n"
            "For a custom game location that was not detected, copy both folders from AddOns\n"
            "beside this file into that game's Interface/AddOns folder.\n"
            "Quit and reopen WoW after installing; use /sp in game.\n\n"
            "To remove: unregister the speech extension with pluginkit -r, remove the app,\n"
            "the SpokenPlayersMac companion from each game, this support folder, and\n"
            f"/Library/LaunchAgents/{LAUNCH_LABEL}.plist. Keep SpokenPlayers and WTF settings\n"
            "if you want to continue using the original addon.\n"
        )
        # Avoid making the app relocatable to an old build or a different user's folder.
        component_plist = work / "components.plist"
        write_plist(component_plist, [{
            "RootRelativeBundlePath": "Applications/Spoken Players.app",
            "BundleIsRelocatable": False,
            "BundleIsVersionChecked": False,
            "BundleHasStrictIdentifier": True,
            "BundleOverwriteAction": "upgrade",
        }])
        scripts = work / "scripts"
        scripts.mkdir()
        for name in ("preinstall", "postinstall"):
            shutil.copyfile(HERE / "package-scripts" / name, scripts / name)
            (scripts / name).chmod(0o755)
            run("/bin/bash", "-n", scripts / name)
        run("/bin/bash", "-n", stage / SUPPORT / "register-user.sh")
        run("xattr", "-cr", stage)
        run("codesign", "--verify", "--deep", "--strict", staged_app)
        component = work / "SpokenPlayers.pkg"
        print("Packing all voice models; this can take several minutes.", flush=True)
        run("pkgbuild", "--root", stage, "--install-location", "/", "--compression", "latest",
            "--min-os-version", "14.0", "--identifier", IDENTIFIER + ".offline",
            "--version", version, "--component-plist", component_plist, "--scripts", scripts, component)
        distribution = ET.Element("installer-gui-script", {"minSpecVersion": "2"})
        ET.SubElement(distribution, "title").text = "Spoken Players"
        ET.SubElement(distribution, "options", {"customize": "never", "hostArchitectures": "arm64", "rootVolumeOnly": "true"})
        ET.SubElement(distribution, "domains", {"enable_anywhere": "false", "enable_currentUserHome": "false", "enable_localSystem": "true"})
        ET.SubElement(distribution, "welcome", {"file": "welcome.txt", "mime-type": "text/plain"})
        ET.SubElement(distribution, "conclusion", {"file": "conclusion.txt", "mime-type": "text/plain"})
        requirements = ET.SubElement(distribution, "allowed-os-versions")
        ET.SubElement(requirements, "os-version", {"min": "14.0"})
        choices = ET.SubElement(distribution, "choices-outline")
        ET.SubElement(choices, "line", {"choice": "default"})
        choice = ET.SubElement(distribution, "choice", {"id": "default", "visible": "false"})
        ET.SubElement(choice, "pkg-ref", {"id": IDENTIFIER + ".offline"})
        ET.SubElement(distribution, "pkg-ref", {"id": IDENTIFIER + ".offline", "version": version}).text = component.name
        distribution_path = work / "Distribution.xml"
        ET.ElementTree(distribution).write(distribution_path, encoding="utf-8", xml_declaration=True)
        resources = work / "resources"
        resources.mkdir()
        (resources / "welcome.txt").write_text(
            "Install Spoken Players\n\n"
            "Includes the native Mac app, all 46 latest neural character voices, the Spoken Players\n"
            "addon and its native integration. No separate voice pack or model download is needed.\n\n"
            "Requires an Apple Silicon Mac with macOS 14 or newer. Allow about 4 GB of free space.\n"
            "Close World of Warcraft before continuing. Existing addon settings are preserved.\n"
        )
        (resources / "conclusion.txt").write_text(
            "Installation complete\n\n"
            "Fully quit and reopen World of Warcraft, then type /sp. The native voice library is\n"
            "registered for the logged-in user and refreshed at subsequent graphical logins.\n\n"
            "If your game was not detected, copy the two AddOns folders from\n"
            "/Library/Application Support/Spoken Players/AddOns into its Interface/AddOns folder.\n"
        )
        command = ["productbuild", "--distribution", distribution_path, "--resources", resources,
                   "--package-path", work]
        if signing_identity:
            command.extend(["--sign", signing_identity])
        run(*command, output)
    print(f"Built complete offline installer: {output}")
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=HERE / "build/Spoken Players.app")
    parser.add_argument("--addon", type=Path, required=True, help="Original SpokenPlayers addon folder for this local bundle")
    parser.add_argument("--output", type=Path, default=REPO / "out/SpokenPlayers-Mac-arm64.pkg")
    parser.add_argument("--version", default="0.2.0")
    parser.add_argument("--sign", help="Optional Developer ID Installer identity")
    args = parser.parse_args()
    try:
        build(args.app.resolve(), args.addon.resolve(), args.output.resolve(), args.version, args.sign)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Package build failed: {error}\n")


if __name__ == "__main__":
    main()
