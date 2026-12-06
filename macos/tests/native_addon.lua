-- Run with Lua 5.1: native_addon.lua ORIGINAL_ADDON GENERATED_MAC_ADDON [baseline]
local original, companion, baseline = assert(arg[1]), assert(arg[2]), arg[3] == "baseline"
local function check(value, message) assert(value, message) end
local function boot()
    local now, timers, requested = 0, {}, {}
    GetTime = function() return now end
    GetBuildInfo = function() return "", "", "", 16001 end
    GetCVar = function() return "1" end
    CreateFrame = function() return { SetScript = function() end } end
    wipe = function(t) for k in pairs(t) do t[k] = nil end end
    local ns = {
        db = { volume = 100, rate = 0, voices = {} },
        Debug = function() end, ReportError = function(e) error(e) end,
        issecret = function() return false end, Display = { Changed = function() end },
        Text = { Clean = function(t) return t, t end, Missing = function() return false end },
        Options = { Refresh = function() end },
    }
    local raw = {
        { voiceID = 10, name = "Spoken Players Orc Male Thrall" },
        { voiceID = 11, name = "Spoken Players Human Female Jaina" },
        { voiceID = 12, name = "Spoken Players Orc Male" },
        { voiceID = 13, name = "Zarvox" },
        { voiceID = 14, name = "Spoken Players Orc Male Thrall" },
    }
    ns.SPEAKERS = { ["Spoken Players Orc Male"] = { "Spoken Orc Male Thrall", "Spoken Orc Male Guard" } }
    C_VoiceChat = { GetTtsVoices = function() return raw end }
    assert(loadfile(original .. "/Voices.lua"))("SpokenPlayers", ns)
    assert(loadfile(original .. "/Speech.lua"))("SpokenPlayers", ns)
    SpokenPlayers = ns
    if not baseline then
        local private = {}
        assert(loadfile(companion .. "/Library.lua"))("SpokenPlayersMac", private)
        assert(loadfile(companion .. "/Native.lua"))("SpokenPlayersMac", private)
    end
    ns.Voices.ForSpeaker = function() return 1001000, 0, 0 end
    ns.Voices.VolumeShare = function() return 1 end
    C_VoiceChat.SpeakText = function(id, text)
        requested[#requested + 1] = { at = now, text = text }
    end
    return ns, requested, function(t) now = t end, raw
end

-- Replay the client's observed STARTED(0)/FINISHED(0), including a prior preview.
-- Each audible line lasts exactly one second; idle gaps are entirely queue logic.
local function replay(preview)
    local ns, requests, clock = boot()
    local S = ns.Speech
    if preview then
        S.Preview(1001000, "Preview")
        S.OnEvent("VOICE_CHAT_TTS_PLAYBACK_STARTED", 0)
        clock(1); S.OnEvent("VOICE_CHAT_TTS_PLAYBACK_FINISHED", 0)
    end
    local offset = #requests
    clock(1.2)
    for i = 1, 3 do S.Enqueue({ key = "player", short = "Player" }, "say", "Hello " .. i) end
    local nextEvent, finished, starts, lastFinish, gaps = offset + 1, 0, {}, nil, {}
    for tick = 0, 800 do
        local t = 1.2 + tick * 0.05
        clock(t)
        local req = requests[nextEvent]
        if req then
            if not req.started and t >= req.at + 0.05 - 1e-8 then
                req.started = true; starts[#starts + 1] = req.at
                if lastFinish then gaps[#gaps + 1] = req.at - lastFinish end
                S.OnEvent("VOICE_CHAT_TTS_PLAYBACK_STARTED", 0)
            end
            if req.started and t >= req.at + 1.05 - 1e-8 then
                finished = finished + 1; lastFinish = t
                S.OnEvent("VOICE_CHAT_TTS_PLAYBACK_FINISHED", 0)
                nextEvent = nextEvent + 1
            end
        end
        S.Watch()
        if finished == 3 and #S.active == 0 then break end
    end
    check(finished == 3, "all three lines must play")
    local maximum = math.max(unpack(gaps))
    if baseline then
        check(maximum > 5, "baseline must reproduce multi-second queue stalls")
    else
        check(maximum < 0.001, "next request must be made immediately on playback completion")
        check(#S.pending == 0 and #S.active == 0, "completed lines must leave the queue")
    end
    return maximum
end
for i = 1, 3 do
    print(string.format('queue_gap_seconds=%.3f preview=true repeat=%d', replay(true), i))
end
print(string.format('queue_gap_seconds=%.3f preview=false', replay(false)))

if not baseline then
    -- WoW decorates native voice names with a language tag; use its actual format.
    for _, suffix in ipairs({ " [en-US]", " [en_GB]", " [en]" }) do
        local n, _, _, voices = boot()
        for _, voice in ipairs(voices) do voice.name = voice.name .. suffix end
        n.Voices.Invalidate()
        local localized = n.Voices.List()
        check(#localized == 2, "language suffix must not hide current voices: " .. suffix)
        check(localized[1].name == "Spoken Orc Male Thrall", "canonical name must omit language suffix")
        check(localized[1].model == 10, "old race presets must stay hidden with language suffixes")
        local id, text = n.Voices.Target(localized[1].voiceID, "For the Horde")
        check(id == 10 and text == "{sp:4}For the Horde", "normalized voice must route to the native model")
        check(n.Voices.ByName("Spoken Orc Male Thrall" .. suffix) == localized[1],
            "previously saved localized selections must still resolve")
        check(voices[1].name:sub(-#suffix) == suffix, "raw client names must remain intact")
        local modelVoices = n.Voices.AllRaceModels()
        check(#modelVoices == 2, "normalized characters must remain usable race voices")
    end
    do
        local n, _, _, voices = boot()
        local private = {}
        assert(loadfile(companion .. "/Library.lua"))("SpokenPlayersMac", private)
        wipe(voices)
        for name in pairs(private.names) do
            voices[#voices + 1] = { voiceID = 100 + #voices, name = name .. " [en-US]" }
        end
        n.Voices.Invalidate()
        local all = n.Voices.List()
        check(#all == #voices and #all == 46, "all 46 localized native voices must be discoverable")
        local expected = {}
        local directory = arg[0]:match("^(.*)/") or "."
        for line in io.lines(directory .. "/approved_speakers.tsv") do
            local name, speaker = line:match("^(.-)\t(%d+)$")
            expected[name] = tonumber(speaker)
        end
        for _, voice in ipairs(all) do
            check(n.Voices.RaceModel(voice), "normalized names must parse as race models")
            check(expected[voice.name] ~= nil, "voice must match the approved library")
            local id, text = n.Voices.Target(voice.voiceID, "Ready")
            check(id == voice.model and text == ("{sp:%d}Ready"):format(expected[voice.name]),
                "every character must route to its approved speaker: " .. voice.name)
        end
    end
    print("Localized discovery passed for all 46 voices, saved selections and native routing.")
    local ns, requests, clock, raw = boot()
    local library = ns.Voices.List()
    check(#library == 2, "only the latest distinct installed characters may remain")
    check(library[1].name == "Spoken Orc Male Thrall", "Thrall must stay")
    check(library[1].model == 10, "old race preset's Thrall alias must be removed")
    check(library[2].name == "Spoken Human Female Jaina", "Jaina must stay")
    wipe(raw); ns.Voices.Invalidate()
    check(#ns.Voices.List() == 0, "no cached voice may survive removal")
    raw[1] = { voiceID = 15, name = "Spoken Players Orc Male Thrall" }; ns.Voices.Invalidate()
    check(ns.Voices.List()[1].model == 15, "late voice discovery must recover")

    local function queued()
        local n, r, c = boot()
        n.Speech.Enqueue({ key = "a", short = "A" }, "say", "Hello")
        n.Speech.Enqueue({ key = "a", short = "A" }, "say", "Again")
        return n.Speech, r, c
    end
    -- Failure before STARTED must free the active line, including status updates.
    for _, event in ipairs({ "VOICE_CHAT_TTS_PLAYBACK_FAILED", "VOICE_CHAT_TTS_SPEAK_TEXT_UPDATE" }) do
        local s, r = queued()
        if event == "VOICE_CHAT_TTS_PLAYBACK_FAILED" then
            s.NoteSoundOff = function() end; s.OnEvent(event, 0, 13)
        else s.OnEvent(event, 13, 0) end
        check(#r == 2, "a failure before start must immediately release the next line")
    end
    -- Positive IDs and old-style event payloads retain the base addon's behavior.
    local s, r = queued()
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_STARTED", 1, 42, 1000, 0)
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_FINISHED", 1, 42, 1000, 0)
    check(#r == 2 and s.active[1].utterance == nil, "positive IDs must remain unchanged")
    s.OnEvent("VOICE_CHAT_TTS_SPEAK_TEXT_UPDATE", 6, 0)
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_STARTED", 1, 0, 1000, 0)
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_FINISHED", 1, 0, 1000, 0)
    check(#s.active == 0 and #s.pending == 0, "old payload and status events must share one lifecycle")
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_FINISHED", 0)
    check(#s.active == 0, "orphan completions must be harmless")
    -- Duplicate STARTED must not detach the playing chat line from completion.
    s, r = queued()
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_STARTED", 0)
    local first = s.active[1]
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_STARTED", 0)
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_FINISHED", 0)
    check(first.done and #r == 2, "duplicate starts must retain the current line")
    -- A skipped line may never get FINISHED. The next STARTED still needs a new ID.
    s, r, clock = queued()
    C_VoiceChat.StopSpeakingText = function() end
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_STARTED", 0)
    s.Skip(s.active[1])
    clock(0.6); s.Watch()
    check(#r == 2, "skip hold must release the next line")
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_STARTED", 0)
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_FINISHED", 0)
    check(#s.active == 0 and #s.pending == 0, "skip without a terminal event must recover")
    -- Unrelated playback must not steal a future message's lifecycle.
    ns, requests, clock = boot(); s = ns.Speech
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_STARTED", 0)
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_FINISHED", 0)
    s.Enqueue({ key = "a", short = "A" }, "say", "Hello")
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_STARTED", 0)
    s.OnEvent("VOICE_CHAT_TTS_PLAYBACK_FINISHED", 0)
    check(#s.active == 0 and #s.pending == 0, "external playback must leave the next message usable")
    print("Library filtering, failures, status events, duplicate starts, skipping and both payload formats passed.")
end
