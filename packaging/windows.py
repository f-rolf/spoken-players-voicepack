#!/usr/bin/env python3
"""Generate a fully embedded Inno Setup bundle; compilation is a separate build step."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import ssl
import sys

HERE = Path(__file__).resolve().parent
REPO = HERE.parent
sys.path.insert(0, str(REPO / 'macos'))
from neural_profiles import profiles as curated_profiles
from prepare import REVISION, sha256 as digest

CLSID = '{{055bf9e8-68b3-4cb2-8090-50895f4bcc68}'
TOKENS = r'SOFTWARE\Microsoft\Speech\Voices\Tokens'


def quote(text):
    """Quote a literal value for Inno Setup, retaining literal opening braces."""
    return '"' + str(text).replace('{', '{{').replace('"', '""') + '"'


def source_path(path, style):
    text = str(Path(path).resolve())
    return 'Z:' + text.replace('/', '\\') if style == 'wine' else text


def verify_model(folder, reference):
    expected, size = (reference/'model.onnx.sha256').read_text().split()
    model = folder/'model.onnx'
    if not model.is_file() or model.stat().st_size != int(size) or digest(model) != expected:
        raise ValueError(f'Unverified model.onnx: {folder}')
    for name in ('tokens.txt', 'voice.json'):
        if (folder/name).read_bytes() != (reference/name).read_bytes():
            raise ValueError(f'Unverified {name}: {folder}')
    return {'sha256': expected, 'size': int(size)}


def registry_lines(manifest):
    rows = []
    for profile in manifest:
        key = TOKENS + '\\SpokenPlayers_' + profile['model']
        def row(name, value, kind='string', attributes=False, flags=''):
            subkey = key + ('\\Attributes' if attributes else '')
            rows.append(f'Root: HKLM; Subkey: {quote(subkey)}; ValueType: {kind}; ValueName: {quote(name)}; ValueData: {value}' + flags)
        row('', quote(profile['name']), flags='; Flags: uninsdeletekey')
        row('409', quote(profile['name']))
        row('CLSID', '"{#EngineClsid}"')
        row('ModelDir', '"{app}\\voices\\' + profile['model'] + '"')
        row('DataDir', '"{app}\\espeak-ng-data"')
        row('SpeakerId', str(profile['sourceSpeaker']), kind='dword')
        row('SpokenGroupVoice', '1', kind='dword')
        for name, value in {'Name':profile['name'], 'Gender':profile['sex'].title(), 'Age':'Adult', 'Language':'409', 'Vendor':'Spoken Players'}.items():
            row(name, quote(value), attributes=True)
    return rows


def require_file(path):
    if not path.is_file(): raise ValueError(f'Missing bundle input: {path}')


def generate(engine, models, addon, companion, output, version, path_style):
    manifest = curated_profiles()
    engine, models, addon, companion, output = [Path(p).resolve() for p in (engine, models, addon, companion, output)]
    dll, certificate = engine/'spoken_voice.dll', engine/'spoken_voice_engine.cer'
    for path in (dll, certificate, addon/'SpokenPlayers.toc', companion/'SpokenPlayersMac.toc', companion/'Native.lua', companion/'Library.lua'):
        require_file(path)
    with dll.open('rb') as handle:
        pe_header = handle.read(2)
    if dll.stat().st_size < 100_000 or pe_header != b'MZ':
        raise ValueError('The engine must be the full signed Windows DLL, not a Git LFS placeholder.')
    der = certificate.read_bytes()
    if der.startswith(b'-----BEGIN CERTIFICATE-----'):
        der = ssl.PEM_cert_to_DER_cert(der.decode('ascii'))
    if len(der) < 128 or der[0] != 0x30:
        raise ValueError('A public DER/PEM X.509 engine certificate is required.')
    verified = {p['model']: verify_model(models/p['model'], REPO/'engine/dist/voices-info'/p['model']) for p in manifest}
    for name in ('LICENSE', 'THIRD-PARTY-NOTICES.md'):
        require_file(REPO/name)
    if not (REPO/'engine/dist/espeak-ng-data').is_dir():
        raise ValueError('The espeak-ng data directory is required.')
    output.mkdir(parents=True, exist_ok=True)
    (output/'spoken_voice_engine.cer').write_bytes(der)
    thumbprint = hashlib.sha1(der).hexdigest().upper()
    config = [f'#define Version {quote(version)}', '#define EngineClsid "' + CLSID + '"',
        '#define EngineThumbprint "' + thumbprint + '"', '#define Tokens "' + TOKENS + '"',
        '#define BuildOutput "' + source_path(output, path_style) + '"']
    (output/'config.iss').write_text('\n'.join(config)+'\n')
    files = ['[Files]']
    def add(source, destination, recursive=False):
        flags = 'ignoreversion' + (' recursesubdirs createallsubdirs' if recursive else '')
        src = source_path(source, path_style) + ('\\*' if recursive else '')
        line = f'Source: {quote(src)}; DestDir: "{destination}"; Flags: {flags}'
        files.append(line)
    add(dll, '{app}')
    add(output/'spoken_voice_engine.cer', '{app}')
    add(REPO/'engine/dist/espeak-ng-data', '{app}\\espeak-ng-data', True)
    add(addon, '{app}\\addons\\SpokenPlayers', True)
    add(companion, '{app}\\addons\\SpokenPlayersMac', True)
    for name in ('LICENSE','THIRD-PARTY-NOTICES.md'): add(REPO/name, '{app}\\licenses')
    add(REPO/'licenses', '{app}\\licenses', True)
    for profile in manifest:
        for name in ('model.onnx','tokens.txt','voice.json'):
            add(models/profile['model']/name, '{app}\\voices\\'+profile['model'])
    files += ['', '[Registry]', *registry_lines(manifest)]
    (output/'payload.iss').write_text('\n'.join(files)+'\n')
    shutil.copyfile(HERE/'windows.iss', output/'SpokenPlayersVoicepack.iss')
    report = {'version': version, 'offline':True, 'model_revision':REVISION,
        'engine_sha256':digest(dll), 'certificate_sha256':hashlib.sha256(der).hexdigest(),
        'certificate_thumbprint':thumbprint, 'models':verified, 'profiles':manifest,
        'source_signature_verification':'Producer must verify engine Authenticode signature against this certificate before compiling.',
        'addon_files':{p.relative_to(addon).as_posix():digest(p) for p in addon.rglob('*') if p.is_file()},
        'companion_files':{p.name:digest(p) for p in companion.iterdir() if p.is_file()}}
    (output/'bundle-manifest.json').write_text(json.dumps(report,indent=2)+'\n')
    print(f'Generated {output / "SpokenPlayersVoicepack.iss"}: {len(manifest)} embedded models, no downloads.')
    return output/'SpokenPlayersVoicepack.iss'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ('engine-dir','models','addon','companion','output'):
        parser.add_argument('--'+name, type=Path, required=True)
    parser.add_argument('--version', default='2026.12.4.1')
    parser.add_argument('--path-style', choices=('native','wine'), default='native' if os.name == 'nt' else 'wine')
    args = parser.parse_args()
    try: generate(args.engine_dir,args.models,args.addon,args.companion,args.output,args.version,args.path_style)
    except (ValueError,OSError) as error: parser.error(str(error))


if __name__ == '__main__': main()
