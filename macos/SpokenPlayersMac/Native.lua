local _, private = ...
local ns = SpokenPlayers
if not (ns and ns.Voices and ns.Speech and private.names) then return end

-- WoW appends locale labels to native names (for example " [en-US]").
local function NameWithoutLocale(name)
    if type(name) ~= "string" then return nil end
    return (name:gsub("%s+%[[%a][%a%d_%-]*%]%s*$", ""))
end

-- Match the actual installed voice as well as the addon's virtual name. An old
-- race preset can expand into character aliases with the same virtual name.
local originalList, originalInvalidate = ns.Voices.List, ns.Voices.Invalidate
local filtered
ns.Voices.Invalidate = function(...)
    filtered = nil
    return originalInvalidate(...)
end
ns.Voices.List = function()
    if filtered then return filtered end
    local installed = {}
    if C_VoiceChat and C_VoiceChat.GetTtsVoices then
        local ok, voices = pcall(C_VoiceChat.GetTtsVoices)
        if ok and type(voices) == "table" then
            for _, voice in ipairs(voices) do
                local name = NameWithoutLocale(voice.name)
                if voice.voiceID and name and private.names[name] then
                    installed[voice.voiceID] = private.names[name]
                end
            end
        end
    end
    local found, seen = {}, {}
    for _, voice in ipairs(originalList()) do
        local name = installed[voice.model or voice.voiceID]
        if name and NameWithoutLocale(voice.name) == name and not seen[name] then
            -- Keep the upstream cache and the client's voice list intact.
            local normalized = {}
            for key, value in pairs(voice) do normalized[key] = value end
            normalized.name = name
            -- SAPI uses the addon's speaker code; the Mac provider also pins this
            -- speaker in its manifest. Both platforms must select the same voice.
            if normalized.model and private.speakers then
                normalized.speaker = private.speakers[name] or normalized.speaker
            end
            found[#found + 1], seen[name] = normalized, true
        end
    end
    if #found > 0 then filtered = found end
    return found
end
local originalByName = ns.Voices.ByName
ns.Voices.ByName = function(name)
    return originalByName(NameWithoutLocale(name))
end
ns.Voices.Invalidate()

-- Native Mac clients reuse utterance ID 0. The base addon remembers the first
-- line with that ID for a minute, so later lines never receive their completion
-- and hold the queue until their timeouts. Give each zero-ID lifecycle its own
-- private ID. Leave all real, nonzero client IDs unchanged.
local originalEvent = ns.Speech.OnEvent
local current, serial, started
serial = 0
local fine = { [0] = true, [6] = true, [9] = true }
ns.Speech.OnEvent = function(event, ...)
    local args = { ... }
    local count = select("#", ...)
    local index
    if event == "VOICE_CHAT_TTS_SPEAK_TEXT_UPDATE" then index = 2
    elseif event == "VOICE_CHAT_TTS_PLAYBACK_STARTED" or event == "VOICE_CHAT_TTS_PLAYBACK_FINISHED" then
        index = count >= 3 and 2 or 1
    elseif event == "VOICE_CHAT_TTS_PLAYBACK_FAILED" then index = 1 end
    if not index or args[index] ~= 0 then return originalEvent(event, ...) end

    local beginning = event == "VOICE_CHAT_TTS_PLAYBACK_STARTED"
    local terminal = event == "VOICE_CHAT_TTS_PLAYBACK_FINISHED"
        or event == "VOICE_CHAT_TTS_PLAYBACK_FAILED"
        or (event == "VOICE_CHAT_TTS_SPEAK_TEXT_UPDATE" and not fine[args[1]])
    if not current then
        -- An orphan completion must not claim the next waiting line.
        if event == "VOICE_CHAT_TTS_PLAYBACK_FINISHED" then return end
        serial = serial - 1
        current, started = serial, false
    elseif beginning and started then
        local previous = ns.Speech.byUtterance[current]
        if not previous or (previous.done and not previous.preview) then
            -- A new STARTED without FINISHED can follow a cancelled utterance.
            serial = serial - 1
            current, started = serial, false
        end
    end
    if beginning then started = true end
    local id = current
    args[index] = id
    -- Finish can synchronously ask for the next line. Clear before forwarding,
    -- so its events cannot be attributed to the line that just finished.
    if terminal then current, started = nil, false end
    originalEvent(event, unpack(args, 1, count))
    if terminal then ns.Speech.byUtterance[id] = nil end
end
