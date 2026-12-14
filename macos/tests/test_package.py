"""Exercise the actual Installer postinstall against a temporary target volume."""
import plistlib
from pathlib import Path
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parents[1]
POSTINSTALL = HERE / "package-scripts/postinstall"


class PackageInstallation(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="spoken-pkg-test-")
        self.volume = Path(self.temporary.name)
        self.payload = self.volume / "Library/Application Support/Spoken Players/AddOns"
        main = self.payload / "SpokenPlayers"
        helper = self.payload / "SpokenPlayersMac"
        main.mkdir(parents=True)
        helper.mkdir()
        (main / "SpokenPlayers.toc").write_text("## Version: 0.22.4\n")
        (main / "Core.lua").write_text("bundled addon")
        (helper / "SpokenPlayersMac.toc").write_text("## Title: Spoken Players Mac\n")
        (helper / "Native.lua").write_text("current companion")
        (helper / "Library.lua").write_text("current library")
        self.game = self.volume / "Applications/World of Warcraft"
        self.flavor = self.game / "_retail_"
        (self.flavor / "World of Warcraft.app").mkdir(parents=True)

    def tearDown(self):
        self.temporary.cleanup()

    def install(self):
        return subprocess.run(["/bin/bash", str(POSTINSTALL), "package.pkg", "/", str(self.volume)],
                              capture_output=True, text=True)

    def test_fresh_install_is_complete_without_downloading(self):
        result = self.install()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        addons = self.flavor / "Interface/AddOns"
        self.assertEqual((addons / "SpokenPlayers/Core.lua").read_text(), "bundled addon")
        self.assertEqual((addons / "SpokenPlayersMac/Native.lua").read_text(), "current companion")
        self.assertFalse((self.volume / "Applications/Spoken Players.app").exists())

    def test_failed_fresh_copy_can_be_retried(self):
        import shlex
        failing = self.volume / "ditto-fail.sh"
        failing.write_text('#!/bin/bash\nmkdir -p "$2"\nprintf "partial" > "$2/SpokenPlayers.toc"\nexit 1\n')
        failing.chmod(0o755)
        script = self.volume / "failing-postinstall"
        script.write_text(POSTINSTALL.read_text().replace("/usr/bin/ditto", shlex.quote(str(failing))))
        result = subprocess.run(["/bin/bash", str(script), "package.pkg", "/", str(self.volume)],
                                capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        addons = self.flavor / "Interface/AddOns"
        self.assertFalse((addons / "SpokenPlayers").exists(), "partial copy must not be published")
        result = self.install()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((addons / "SpokenPlayers/Core.lua").read_text(), "bundled addon")

    def test_failed_fresh_companion_can_be_retried(self):
        import shlex
        addons = self.flavor / "Interface/AddOns"
        main = addons / "SpokenPlayers"
        main.mkdir(parents=True)
        (main / "SpokenPlayers.toc").write_text("## Version: 0.99.0\n")
        failing = self.volume / "ditto-fail.sh"
        failing.write_text('#!/bin/bash\nmkdir -p "$2"\nprintf "partial" > "$2/Native.lua"\nexit 1\n')
        failing.chmod(0o755)
        script = self.volume / "failing-postinstall"
        script.write_text(POSTINSTALL.read_text().replace("/usr/bin/ditto", shlex.quote(str(failing))))
        result = subprocess.run(["/bin/bash", str(script), "package.pkg", "/", str(self.volume)],
                                capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((addons / "SpokenPlayersMac").exists(), "partial companion must not be published")
        result = self.install()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((addons / "SpokenPlayersMac/Native.lua").read_text(), "current companion")

    def test_preserves_existing_main_addon_and_saved_variables(self):
        addons = self.flavor / "Interface/AddOns"
        main = addons / "SpokenPlayers"
        main.mkdir(parents=True)
        (main / "SpokenPlayers.toc").write_text("## Version: 0.99.0\n")
        (main / "Core.lua").write_text("newer user addon")
        settings = self.flavor / "WTF/Account/settings.lua"
        settings.parent.mkdir(parents=True)
        settings.write_text("user settings")
        result = self.install()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual((main / "Core.lua").read_text(), "newer user addon")
        self.assertEqual(settings.read_text(), "user settings")

    def test_refuses_unrecognized_companion(self):
        helper = self.flavor / "Interface/AddOns/SpokenPlayersMac"
        helper.mkdir(parents=True)
        (helper / "Native.lua").write_text("another addon")
        result = self.install()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Refusing", result.stderr)
        self.assertEqual((helper / "Native.lua").read_text(), "another addon")

    def test_detects_both_games_and_skips_uninstalled_flavors(self):
        forever = self.game / "_forever_"
        (forever / "World of Warcraft.app").mkdir(parents=True)
        (self.game / "_classic_").mkdir()
        result = self.install()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue((forever / "Interface/AddOns/SpokenPlayersMac/Native.lua").is_file())
        self.assertFalse((self.game / "_classic_/Interface").exists())

    def test_preinstall_refuses_another_application(self):
        app = self.volume / "Applications/Spoken Players.app/Contents"
        app.mkdir(parents=True)
        with (app / "Info.plist").open("wb") as handle:
            plistlib.dump({"CFBundleIdentifier": "example.other-app"}, handle)
        result = subprocess.run(["/bin/bash", str(HERE / "package-scripts/preinstall"), "package.pkg", "/", str(self.volume)],
                                capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("different application", result.stderr)
        with (app / "Info.plist").open("rb") as handle:
            self.assertEqual(plistlib.load(handle)["CFBundleIdentifier"], "example.other-app")

    def test_preinstall_accepts_own_application_update(self):
        app = self.volume / "Applications/Spoken Players.app/Contents"
        app.mkdir(parents=True)
        with (app / "Info.plist").open("wb") as handle:
            plistlib.dump({"CFBundleIdentifier": "ee.sahnet.spokenplayers.macos"}, handle)
        result = subprocess.run(["/bin/bash", str(HERE / "package-scripts/preinstall"), "package.pkg", "/", str(self.volume)],
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_no_game_keeps_bundled_addons_for_manual_install(self):
        import shutil
        shutil.rmtree(self.game)
        result = self.install()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue((self.payload / "SpokenPlayers/Core.lua").is_file())


if __name__ == "__main__":
    unittest.main()
