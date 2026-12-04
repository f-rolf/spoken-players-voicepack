local function Say(message)
    DEFAULT_CHAT_FRAME:AddMessage("|cffd9b36aSpoken Players Mac:|r " .. message)
end

local function Voices()
    local found = {}
    if not (C_VoiceChat and C_VoiceChat.GetTtsVoices) then return found end
    local ok, voices = pcall(C_VoiceChat.GetTtsVoices)
    if ok and type(voices) == "table" then
        for _, voice in ipairs(voices) do
            if voice.name and voice.name:find("^Spoken Players ") then found[#found + 1] = voice end
        end
    end
    table.sort(found, function(a, b) return a.name < b.name end)
    return found
end

SLASH_SPOKENPLAYERSMACCHECK1 = "/spmac"
SlashCmdList.SPOKENPLAYERSMACCHECK = function(command)
    local voices = Voices()
    SpokenPlayersMacCheckDB = SpokenPlayersMacCheckDB or {}
    SpokenPlayersMacCheckDB.voices = voices
    SpokenPlayersMacCheckDB.checked = date("%Y-%m-%d %H:%M:%S")
    SpokenPlayersMacCheckDB.build = { GetBuildInfo() }
    Say(("%d native model voices are visible to WoW."):format(#voices))
    if #voices == 0 then
        Say("Open Spoken Players in Applications, refresh voices, then fully quit and restart WoW.")
        return
    end
    if command == "list" then
        for _, voice in ipairs(voices) do Say(voice.name) end
        return
    end
    local chosen = voices[1]
    for _, voice in ipairs(voices) do
        if voice.name:find("^Spoken Players Orc Male") then chosen = voice; break end
    end
    local ok, error = pcall(C_VoiceChat.SpeakText, chosen.voiceID,
        "{sp:4}For the Horde. Spoken Players is speaking natively on your Mac.", 0, 100, true)
    SpokenPlayersMacCheckDB.lastRequest = { voice = chosen.name, accepted = ok, error = not ok and tostring(error) or nil }
    Say(ok and ("Test requested with " .. chosen.name .. ". Listen for the sample; use /sp for addon settings.") or tostring(error))
end

local frame = CreateFrame("Frame")
for _, event in ipairs({"VOICE_CHAT_TTS_PLAYBACK_STARTED", "VOICE_CHAT_TTS_PLAYBACK_FINISHED", "VOICE_CHAT_TTS_PLAYBACK_FAILED"}) do
    frame:RegisterEvent(event)
end
frame:SetScript("OnEvent", function(_, event, ...)
    if not (SpokenPlayersMacCheckDB and SpokenPlayersMacCheckDB.lastRequest) then return end
    SpokenPlayersMacCheckDB.lastEvent = { name = event, arguments = {...}, at = GetTime() }
end)
