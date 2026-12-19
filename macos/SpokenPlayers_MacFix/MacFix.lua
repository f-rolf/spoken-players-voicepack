-- Fixes Spoken Players' line timing on the macOS client, from outside the addon, so an update of
-- the addon leaves it in place.
--
-- WoW on macOS gives every speech event the utterance ID 0 and sends no update event. Spoken
-- Players tells its lines apart by that ID, so on macOS every event went to the first line, and
-- each line after it waited out its time limit (7 to 10 s) before the next could start. The
-- client plays the lines in the order they were asked for, so here each ID-0 event gets an ID of
-- its own before the addon sees it: a started event a new one (the addon gives a new ID to the
-- oldest line waiting), a finished or failed one that of the oldest line started and not over.
-- Events with a real ID pass unchanged, so this does nothing once the client sends them.

if not (IsMacClient and IsMacClient()) then return end
local ns = SpokenPlayers
local Speech = ns and ns.Speech
if not (Speech and type(Speech.OnEvent) == "function" and Speech.byUtterance) then return end

local original = Speech.OnEvent
local nextID = -1     -- below every real ID
local started = {}    -- IDs given to started events, oldest first, whose finish has not come

local function NewID()
    nextID = nextID - 1
    return nextID
end

-- The ID of the oldest line started and not over; lines over another way (timed out, skipped)
-- are passed over.
local function OldestStarted()
    while started[1] do
        local id = table.remove(started, 1)
        local line = Speech.byUtterance[id]
        if line and not line.done then return id end
    end
    return nil
end

-- Where each event carries its ID: STARTED and FINISHED as their only argument (Midnight) or the
-- second of three or more (before it); FAILED (ID, status); the update (status, ID).
local function IDIndex(event, count)
    if event == "VOICE_CHAT_TTS_PLAYBACK_STARTED" or event == "VOICE_CHAT_TTS_PLAYBACK_FINISHED" then
        return count >= 3 and 2 or 1
    elseif event == "VOICE_CHAT_TTS_PLAYBACK_FAILED" then
        return 1
    elseif event == "VOICE_CHAT_TTS_SPEAK_TEXT_UPDATE" then
        return 2
    end
end

function Speech.OnEvent(event, ...)
    local count = select("#", ...)
    local index = IDIndex(event, count)
    if not index or select(index, ...) ~= 0 then return original(event, ...) end
    -- An update with no ID says nothing of which line it is about.
    if event == "VOICE_CHAT_TTS_SPEAK_TEXT_UPDATE" then return end
    local id
    if event == "VOICE_CHAT_TTS_PLAYBACK_STARTED" then
        id = NewID()
        table.insert(started, id)
    else
        -- One that failed before it started takes a new ID: the oldest line waiting.
        id = OldestStarted() or NewID()
    end
    local args = { ... }
    args[index] = id
    return original(event, unpack(args, 1, count))
end
