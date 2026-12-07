#!/bin/bash
# Fixes the Spoken Players addon's line timing on the macOS client, in every WoW game folder that
# has the addon. WoW on macOS gives every speech event the utterance ID 0, so the addon (0.22.5)
# waits out each line's time limit, 7 to 10 s, before the next. The fix matches ID-0 events to
# lines in the order they were asked for. The original file is kept as Speech.lua.orig. Running it
# again does nothing; an update of the addon undoes it (run it again then).
#
#   bash patch-addon.sh ["/Applications/World of Warcraft"]
set -euo pipefail
WOW=${1:-"/Applications/World of Warcraft"}
found=0
for file in "$WOW"/_*_/Interface/AddOns/SpokenPlayers/Speech.lua; do
    [ -f "$file" ] || continue
    found=1
    if grep -q "ClaimUnnamed" "$file"; then
        echo "Already fixed: $file"
        continue
    fi
    cp "$file" "$file.orig"
    if ! perl -0777 -i -pe '
        my $n = /\r\n/ ? "\r\n" : "\n";
        my $ok = 1;
        $ok &&= s/^(Speech\.byUtterance = \{\}\r?\n)/$1Speech.unnamed = {}    -- macOS: lines started, in order, that no finished event has ended yet$n/m;
        $ok &&= s/^(    Remove\(Speech\.pending, line\)\r?\n)(    local queue = line\.queue)/$1    Remove(Speech.unnamed, line)$n$2/m;
        my $block = join($n,
            "-- The macOS client names no utterance: every event carries ID 0, and no update event comes. Its",
            "-- speech plays the lines in the order asked for, so a started event belongs to the oldest line",
            "-- asked for and not started, a finished (or failed) one to the oldest started and not finished.",
            "local MAC = IsMacClient and IsMacClient()",
            "",
            "local function ClaimUnnamed(event)",
            "    if event == \"VOICE_CHAT_TTS_PLAYBACK_STARTED\" then",
            "        PruneUnheard(GetTime())",
            "        local line = table.remove(Speech.pending, 1)",
            "        if not line then return nil, \"unclaimed\" end",
            "        table.insert(Speech.unnamed, line)",
            "        return line, \"unnamed\"",
            "    elseif event == \"VOICE_CHAT_TTS_PLAYBACK_FINISHED\" or event == \"VOICE_CHAT_TTS_PLAYBACK_FAILED\" then",
            "        -- One that failed before it started was never moved from the waiting.",
            "        local line = table.remove(Speech.unnamed, 1) or table.remove(Speech.pending, 1)",
            "        return line, line and \"unnamed\" or \"unclaimed\"",
            "    end",
            "    return nil, \"unnamed\"",
            "end",
            "",
            "local function Claim(id, event)",
            "    if MAC and id == 0 then return ClaimUnnamed(event) end");
        $ok &&= s/^local function Claim\(id\)(?=\r?\n)/$block/m;
        $ok &&= (s/local line, how = Claim\(id\)(?=\r?\n)/local line, how = Claim(id, event)/g) == 4;
        die "this version of the addon is not the one the fix was made for\n" unless $ok;
    ' "$file"; then
        mv "$file.orig" "$file"
        echo "Not changed: $file" >&2
        exit 1
    fi
    echo "Fixed: $file (the original is Speech.lua.orig)"
done
[ "$found" = 1 ] || { echo "No Spoken Players addon found in $WOW" >&2; exit 1; }
echo "Restart WoW (or /reload) for it to take effect."
