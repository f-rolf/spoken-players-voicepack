#!/usr/bin/env python3
"""Generate a local audio gallery for every installed race/body-type preset."""
import argparse
import html
import json
from pathlib import Path
import subprocess
from build import APP


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--app", type=Path, default=APP)
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    app = args.app.resolve()
    tool = app / "Contents/MacOS/voice-tool"
    resources = app / "Contents/PlugIns/SpokenPlayersSpeech.appex/Contents/Resources"
    profiles = json.loads(subprocess.check_output([str(tool), "profiles", str(resources)], text=True))
    neural = bool(profiles) and all(profile.get("backend") != "apple" for profile in profiles)
    title = "Neural race voices" if neural else "Apple race voices"
    cards = []
    sample = "Stay close. We have a long road ahead, and your allies are counting on you."
    for profile in profiles:
        filename = profile["model"] + ".wav"
        subprocess.run([str(tool), "synthesize", str(resources), profile["model"], sample, str(output / filename)], check=True)
        race = profile.get("race") or profile["name"].removeprefix("Spoken Players ").rsplit(" ", 1)[0]
        details = (f"{profile['baseVoice']} · original neural character voice" if neural else
            f"{profile['baseVoice']} · pitch {profile['pitch']:+g} semitones · pace {profile['pace']:.0%}")
        cards.append(f'''<article><h2>{html.escape(race)} <span>Body type {profile['bodyType']}</span></h2>
<p>{html.escape(details)}</p>
<audio controls preload="none" src="{html.escape(filename, quote=True)}"></audio></article>''')
    document = '''<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Spoken Players · __TITLE__</title><style>
body{margin:0;background:#15191e;color:#eef0f1;font:16px/1.5 system-ui,sans-serif}main{max-width:1100px;margin:auto;padding:36px 24px}
h1{font-size:clamp(28px,5vw,46px);margin:0}header p{max-width:760px;color:#b9c1ca}header{margin-bottom:28px}.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(300px,1fr));gap:16px}
article{background:#20262e;border:1px solid #343d48;border-radius:12px;padding:20px}h2{font-size:20px;margin:0;color:#e5c27d}h2 span{display:block;color:#b9c1ca;font-size:14px;font-weight:400}article p{font-size:13px;color:#b9c1ca}audio{width:100%;margin-top:8px}a{color:#e5c27d}
</style><main><header><h1>__TITLE__</h1><p>__DESCRIPTION__</p>
<p>“Stay close. We have a long road ahead, and your allies are counting on you.”</p>
<p>__NOTE__</p></header><section class="grid">'''
    description = (f"{len(profiles)} race/body-type presets from the original neural character models, with neutral pitch and pace. Each sample uses the same line so you can compare the delivery." if neural else
        f"{len(profiles)} race/body-type presets using the Apple voices installed on this Mac. These are tuned system voices, not newly trained models. Each sample uses the same line so you can compare the delivery.")
    note = ("Orc body type 1 uses the original Thrall speaker. Other races use their own character speakers; a few models offer only generic player voices." if neural else
        "Install Enhanced or Premium English voices in macOS Accessibility → Read & Speak for more natural base voices. New samples can be generated after installing them.")
    document = document.replace("__TITLE__", html.escape(title)).replace("__DESCRIPTION__", html.escape(description)).replace("__NOTE__", html.escape(note))
    (output / "index.html").write_text(document + "\n".join(cards) + "</section></main></html>")
    (output / "profiles.json").write_text(json.dumps(profiles, indent=2))
    print(f"Created {len(profiles)} previews: {output / 'index.html'}")


if __name__ == "__main__": main()
