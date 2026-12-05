"""One original neural character speaker for each race and body type."""
import json
from prepare import RACES, REPO, voice_name

CHARACTERS = {
    "human": ("anduin", "jaina"), "dwarf": ("brann", "moira"),
    "nightelf": ("malfurion", "tyrande"), "gnome": ("mekkatorque", "kelsey"),
    "skyborne": ("player", "vereesa"), "orc": ("thrall", "draka"),
    "undead": ("nathanos", "lilian"), "tauren": ("baine", "mayla"),
    "troll": ("voljin", "talanji"), "bloodelf": ("lorthemar", "liadrin"),
    "voidelf": ("magister_umbric", "alleria"), "nightborne": ("oculeth", "thalyssra"),
    "darkiron": ("brother_bruen", "moira"), "earthen": ("merrix", "adelgonn"),
    "mechagnome": ("prince_erazmin", "mechagnome_player"),
    "zandalari": ("rastakhan", "talanji"), "kultiran": ("pike", "katherine"),
    "draenei": ("velen", "yrel"), "worgen": ("genn", "tess"),
    "goblin": ("gazlowe", "grimla_fizzlecrank"), "pandaren": ("chen", "aysa"),
    "vulpera": ("kiro", "meerah"), "dracthyr": ("scalecommander_sarkareth", "dervishian"),
}


def profiles():
    result = []
    for race in RACES:
        for index, sex in enumerate(("male", "female")):
            model = f"{race}_{sex}"
            info = json.loads((REPO / "engine/dist/voices-info" / model / "voice.json").read_text())
            speaker = info["speakers"].index(CHARACTERS[race][index])
            character = info["labels"][speaker]
            result.append(dict(model=model, name=f"{voice_name(model)} {character}", race=RACES[race],
                sex=sex, bodyType=index+1, backend="onnx", sourceSpeaker=speaker, character=character,
                identifier=f"ee.sahnet.spokenplayers.voice.{model}", pitch=0, pace=1))
    return result
