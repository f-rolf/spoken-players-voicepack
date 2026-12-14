#!/usr/bin/env python3
"""Build one self-extracting offline Linux installer from the complete Windows setup."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import shutil
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
HEADER = r'''#!/usr/bin/env bash
set -euo pipefail
expected='@SHA256@'
line=$(awk '/^__SPOKEN_PLAYERS_PAYLOAD__$/ { print NR + 1; exit }' "$0")
payload() { tail -n +"$line" "$0"; }
verify() {
  actual=$(payload | sha256sum)
  [[ ${actual%% *} == "$expected" ]] || { echo 'Installer is damaged; download it again.' >&2; exit 1; }
}
case ${1:-} in
  --help|-h)
    echo 'Spoken Players: engine, addons and all 46 voices included.'
    echo 'Close WoW/Battle.net, then: bash SpokenPlayers-Linux.run --game all'
    echo 'Optional: --prefix /path/to/Wine/prefix; --test; --uninstall --yes'
    echo 'Archive tools: --check; --list; --extract EMPTY_DIRECTORY'
    exit 0 ;;
  --check) verify; echo 'Installer payload verified.'; exit 0 ;;
  --list) verify; payload | tar -tz; exit 0 ;;
  --extract)
    [[ $# == 2 ]] || { echo '--extract needs an empty destination directory.' >&2; exit 2; }
    verify
    mkdir -p "$2"
    [[ -z $(find "$2" -mindepth 1 -maxdepth 1 -print -quit) ]] || { echo 'Destination must be empty.' >&2; exit 2; }
    payload | tar -xz -C "$2"
    (cd "$2" && sha256sum --quiet -c SHA256SUMS)
    exit 0 ;;
esac
verify
scratch=$(mktemp -d "${TMPDIR:-/tmp}/spoken-players.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
payload | tar -xz -C "$scratch"
(cd "$scratch" && sha256sum --quiet -c SHA256SUMS)
bash "$scratch/install.sh" "$@"
exit $?
__SPOKEN_PLAYERS_PAYLOAD__
'''


def digest(path):
    with Path(path).open('rb') as handle:
        return hashlib.file_digest(handle, 'sha256').hexdigest()


def offline_launcher():
    script = (ROOT / 'wine/install.sh').read_text()
    script = script.replace('only the voices that changed are downloaded.', 'all voice models are included in this installer.')
    script = script.replace('The first time downloads them (about 70 MB each); after that, only those that changed.',
                            'All 46 current character voices are included; no voice downloads are needed.')
    anchor = '  [[ -f $setup_beside ]] && cp "$setup_beside" "$inside/"'
    replacement = '''  [[ -f $setup_beside ]] || { echo 'The bundled offline setup is missing.' >&2; exit 1; }
  cp "$setup_beside" "$inside/"
  # This is our temporary installer copy, not installed voices or user settings.
  trap 'rm -f -- "$inside/SpokenPlayersVoicepack-Setup.exe"' EXIT'''
    if anchor not in script:
        raise ValueError('Wine launcher changed; review its offline setup staging before packaging.')
    script = script.replace(anchor, replacement)
    script = script.replace('log="$HOME/.cache/spoken-players-voicepack/install.log"',
        'log="${XDG_CACHE_HOME:-$HOME/.cache}/spoken-players-voicepack/install.log"')
    bottles = 'if [[ $prefix == */bottles/* ]]; then'
    if bottles not in script:
        raise ValueError('Wine launcher changed; review its Bottles handoff before packaging.')
    script = script.replace(bottles, bottles + '\n  exe="$inside/SpokenPlayersVoicepack-Wine.exe"\n  trap - EXIT')
    return script.encode()


def build(setup, helper, output, manifest=None):
    setup, helper, output = Path(setup), Path(helper), Path(output)
    for binary in (setup, helper):
        with binary.open('rb') as handle:
            if handle.read(2) != b'MZ': raise ValueError(f'Not a Windows executable: {binary}')
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='spoken-linux-payload-') as temporary:
        archive = Path(temporary) / 'payload.tar.gz'
        small = {
            'install.sh': offline_launcher(),
            'README.txt': b'Spoken Players offline installer. All voices are bundled.\nRequires the Wine 10+/Proton 10+ runner already used by WoW.\nClose WoW/Battle.net. Run: bash install.sh --game all\n',
            'LICENSE': (ROOT / 'LICENSE').read_bytes(),
            'THIRD-PARTY-NOTICES.md': (ROOT / 'THIRD-PARTY-NOTICES.md').read_bytes(),
        }
        files = {'SpokenPlayersVoicepack-Setup.exe': setup, 'SpokenPlayersVoicepack-Wine.exe': helper}
        if manifest: small['bundle-manifest.json'] = Path(manifest).read_bytes()
        hashes = {name: digest(path) for name, path in files.items()}
        hashes.update({name: hashlib.sha256(data).hexdigest() for name, data in small.items()})
        small['SHA256SUMS'] = ''.join(f'{value}  {name}\n' for name, value in sorted(hashes.items())).encode()
        # The EXE already compresses model weights; low gzip effort avoids recompressing them heavily.
        with tarfile.open(archive, 'w:gz', compresslevel=1) as tar:
            for name, path in files.items(): tar.add(path, arcname=name, recursive=False)
            for name, data in small.items():
                info = tarfile.TarInfo(name); info.size = len(data); info.mode = 0o755 if name.endswith('.sh') else 0o644
                tar.addfile(info, io.BytesIO(data))
        sha = digest(archive)
        with output.open('wb') as handle, archive.open('rb') as data:
            handle.write(HEADER.replace('@SHA256@', sha).encode())
            shutil.copyfileobj(data, handle, length=8 * 1024 * 1024)
        output.chmod(0o755)
        return {'file': str(output), 'sha256': digest(output), 'payload_sha256': sha, 'embedded': hashes}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--setup', type=Path, required=True)
    parser.add_argument('--wine-helper', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--manifest', type=Path)
    args = parser.parse_args()
    print(json.dumps(build(args.setup, args.wine_helper, args.output, args.manifest), indent=2))


if __name__ == '__main__': main()
