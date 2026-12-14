#!/bin/bash
# Runs in the graphical user's session, never in Installer's root context.
set -euo pipefail
[[ $(/usr/bin/id -u) != 0 ]] || exit 0
app='/Applications/Spoken Players.app'
extension="$app/Contents/PlugIns/SpokenPlayersSpeech.appex"
[[ -d "$extension" ]] || exit 0
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"
/usr/bin/pluginkit -a "$extension"
/usr/bin/pluginkit -e use -i ee.sahnet.spokenplayers.macos.speech
/usr/bin/pkill -x SpokenPlayersSpeech || true
"$app/Contents/MacOS/voice-tool" refresh
