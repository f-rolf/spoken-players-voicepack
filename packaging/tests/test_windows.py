import hashlib
import importlib.util
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location('offline_windows', Path(__file__).parents[1] / 'windows.py')
windows = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(windows)


class OfflineWindowsTests(unittest.TestCase):
    def test_curated_registry_keeps_thrall_and_one_voice_per_model(self):
        manifest = windows.curated_profiles()
        rows = windows.registry_lines(manifest)
        self.assertEqual(len(manifest), 46)
        self.assertEqual(sum('ValueName: "SpeakerId"' in r for r in rows), 46)
        self.assertIn('ValueData: "Spoken Players Orc Male Thrall"', '\n'.join(rows))
        self.assertTrue(any('SpokenPlayers_orc_male";' in r and 'SpeakerId"; ValueData: 4' in r for r in rows))
        self.assertEqual(len({p['model'] for p in manifest}), 46)

    def test_every_registered_speaker_matches_approved_library(self):
        fixture = Path(__file__).parents[2] / 'macos/tests/approved_speakers.tsv'
        expected = dict(line.rsplit('\t', 1) for line in fixture.read_text().splitlines())
        manifest = windows.curated_profiles()
        for profile in manifest:
            name = profile['name'].replace('Spoken Players ', 'Spoken ', 1)
            rows = windows.registry_lines([profile])
            speaker_row = next(row for row in rows if 'ValueName: "SpeakerId"' in row)
            self.assertTrue(speaker_row.endswith('ValueData: ' + expected[name]), name)
        self.assertEqual(len(expected), len(manifest))

    def test_model_hash_and_small_metadata_are_verified(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp) / 'model'
            reference = Path(tmp) / 'reference'
            folder.mkdir(); reference.mkdir()
            (folder/'model.onnx').write_bytes(b'checked weights')
            digest = hashlib.sha256(b'checked weights').hexdigest()
            (reference/'model.onnx.sha256').write_text(f'{digest} 15')
            for name in ('tokens.txt', 'voice.json'):
                (folder/name).write_text('metadata')
                (reference/name).write_text('metadata')
            self.assertEqual(windows.verify_model(folder, reference)['sha256'], digest)
            (folder/'model.onnx').write_bytes(b'corrupt weights')
            with self.assertRaisesRegex(ValueError, 'model.onnx'):
                windows.verify_model(folder, reference)
            (folder/'model.onnx').write_bytes(b'checked weights')
            (folder/'tokens.txt').write_text('wrong tokens')
            with self.assertRaisesRegex(ValueError, 'tokens.txt'):
                windows.verify_model(folder, reference)

    def test_template_has_no_download_dependency(self):
        template = (Path(__file__).parents[1]/'windows.iss').read_text()
        self.assertNotIn(' download ', template)
        self.assertNotIn('https://', template)
        self.assertIn('SpokenPlayersMac', template)
        self.assertIn('GetSHA256OfFile', template)
        self.assertIn('SOFTWARE\\Spoken Players', template)
        self.assertIn('WOWDIR', template)

    def test_paths_and_quotes_survive_wine_mapping(self):
        self.assertEqual(windows.source_path(Path('/bundle/my voices'), 'wine'), 'Z:\\bundle\\my voices')
        self.assertEqual(windows.quote('A "voice" {test}'), '"A ""voice"" {{test}"')


if __name__ == '__main__': unittest.main()
