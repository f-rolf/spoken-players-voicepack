import importlib.util
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location('linux_bundle', Path(__file__).parents[1] / 'linux.py')
linux = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(linux)


class LinuxBundle(unittest.TestCase):
    def test_self_extracting_installer_and_checksum(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            setup, helper = root/'setup.exe', root/'helper.exe'
            setup.write_bytes(b'MZsample bundled setup'); helper.write_bytes(b'MZsample Wine helper')
            out = root/'installer.run'
            linux.build(setup, helper, out)
            self.assertEqual(subprocess.run(['bash', str(out), '--check'], capture_output=True).returncode, 0)
            dest = root/'extracted'
            result = subprocess.run(['bash', str(out), '--extract', str(dest)], capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((dest/'SpokenPlayersVoicepack-Setup.exe').read_bytes(), setup.read_bytes())
            self.assertEqual((dest/'SpokenPlayersVoicepack-Wine.exe').read_bytes(), helper.read_bytes())
            self.assertIn(b'All 46 current character voices are included', (dest/'install.sh').read_bytes())
            self.assertEqual(subprocess.run(['bash','-n',str(dest/'install.sh')]).returncode, 0)
            self.assertNotEqual(subprocess.run(['bash',str(out),'--extract',str(dest)],capture_output=True).returncode, 0)
            with out.open('ab') as handle: handle.write(b'damaged')
            self.assertNotEqual(subprocess.run(['bash',str(out),'--check'],capture_output=True).returncode, 0)

    def test_bottles_handoff_survives_launcher_exit(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            launcher = root/'install.sh'
            launcher.write_bytes(linux.offline_launcher())
            (root/'SpokenPlayersVoicepack-Setup.exe').write_bytes(b'MZbundled setup')
            (root/'SpokenPlayersVoicepack-Wine.exe').write_bytes(b'MZbundled helper')
            prefix = root/'bottles/game'; (prefix/'drive_c').mkdir(parents=True)
            environment = dict(os.environ, XDG_CACHE_HOME=str(root/'cache'))
            result = subprocess.run(['bash', str(launcher), '--prefix', str(prefix)],
                env=environment, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            staged = prefix/'drive_c/windows/temp/SpokenPlayersVoicepack'
            self.assertIn(str(staged/'SpokenPlayersVoicepack-Wine.exe'), result.stdout)
            self.assertEqual((staged/'SpokenPlayersVoicepack-Setup.exe').read_bytes(), b'MZbundled setup')
            self.assertEqual((staged/'SpokenPlayersVoicepack-Wine.exe').read_bytes(), b'MZbundled helper')


if __name__ == '__main__': unittest.main()
