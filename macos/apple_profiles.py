"""Race/body-type presets for Apple's installed English system voices."""
from prepare import RACES, voice_name

# Each pair is body type 1, body type 2: semitone offset and pace multiplier.
TUNING = {
    "human": ((0, 1.00), (0, 1.00)),
    "dwarf": ((-2.7, 0.91), (-1.6, 0.93)),
    "nightelf": ((-0.8, 0.92), (0.7, 0.94)),
    "gnome": ((3.0, 1.12), (3.4, 1.10)),
    "skyborne": ((1.2, 0.98), (1.7, 0.99)),
    "orc": ((-3.1, 0.93), (-2.0, 0.95)),
    "undead": ((-1.6, 0.96), (-1.1, 0.97)),
    "tauren": ((-4.0, 0.83), (-2.8, 0.86)),
    "troll": ((-1.1, 0.97), (0.2, 0.98)),
    "bloodelf": ((0.5, 0.96), (1.0, 0.97)),
    "voidelf": ((-0.4, 0.90), (0.2, 0.91)),
    "nightborne": ((-0.2, 0.93), (0.8, 0.92)),
    "darkiron": ((-3.2, 0.95), (-2.2, 0.96)),
    "earthen": ((-3.5, 0.87), (-2.6, 0.89)),
    "mechagnome": ((2.5, 1.08), (2.9, 1.07)),
    "zandalari": ((-1.8, 0.90), (-0.5, 0.92)),
    "kultiran": ((-2.1, 0.94), (-1.3, 0.95)),
    "draenei": ((-1.4, 0.90), (-0.2, 0.93)),
    "worgen": ((-3.0, 0.98), (-2.1, 1.00)),
    "goblin": ((2.0, 1.15), (2.6, 1.13)),
    "pandaren": ((-2.0, 0.86), (-0.9, 0.89)),
    "vulpera": ((2.2, 1.06), (2.8, 1.05)),
    "dracthyr": ((-2.4, 0.91), (-1.4, 0.93)),
}

PREFERENCES = {
    "default": (["Alex", "Tom", "Nathan", "Daniel", "Rishi"], ["Ava", "Allison", "Samantha", "Karen", "Moira", "Tessa"]),
    "dwarf": (["Daniel", "Oliver", "Alex"], ["Fiona", "Moira", "Karen", "Samantha"]),
    "nightelf": (["Daniel", "Alex", "Nathan"], ["Moira", "Ava", "Samantha"]),
    "orc": (["Alex", "Nathan", "Daniel"], ["Karen", "Tessa", "Samantha"]),
    "tauren": (["Daniel", "Alex", "Rishi"], ["Tessa", "Karen", "Samantha"]),
    "troll": (["Daniel", "Alex", "Rishi"], ["Tessa", "Karen", "Samantha"]),
    "undead": (["Daniel", "Alex", "Nathan"], ["Moira", "Tessa", "Samantha"]),
    "draenei": (["Rishi", "Daniel", "Alex"], ["Moira", "Ava", "Samantha"]),
    "worgen": (["Daniel", "Oliver", "Alex"], ["Serena", "Kate", "Moira", "Samantha"]),
    "pandaren": (["Rishi", "Daniel", "Alex"], ["Karen", "Moira", "Samantha"]),
    "kultiran": (["Daniel", "Oliver", "Alex"], ["Karen", "Moira", "Samantha"]),
}


def profiles():
    result = []
    for race in RACES:
        for index, sex in enumerate(("male", "female")):
            model = f"{race}_{sex}"
            pitch, pace = TUNING[race][index]
            result.append(dict(model=model, name=voice_name(model), sex=sex, bodyType=index+1,
                backend="apple", identifier=f"ee.sahnet.spokenplayers.voice.{model}",
                voices=PREFERENCES.get(race, PREFERENCES["default"])[index], pitch=pitch, pace=pace))
    return result
