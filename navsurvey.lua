-- Survey for comparing live positions with decoded map data.
include("addresses.lua")
include("functions.lua")

-- This recorder does not own movement or the game process lifecycle.
atPause(function() print("Survey paused. Samples are saved.") end)
atResume(nil)
atExit(nil)
atError(nil)

local function csvText(value)
	return '"' .. (value:gsub('"', '""')) .. '"'
end

local function sample(proc, base)
	if memoryReadInt(proc, base + addresses.in_game) ~= 1 then
		return nil
	end

	local root = addresses.game_root
	local player = memoryReadUIntPtr(proc, base + root.base, root.player.base)
	if not player or player == 0 then
		return nil
	end

	local zone = memoryReadInt(proc, base + addresses.zone_id)
	local x = memoryReadFloat(proc, player + root.pawn.x)
	local y = memoryReadFloat(proc, player + root.pawn.y)
	local z = memoryReadFloat(proc, player + root.pawn.z)
	if not zone or not x or not y or not z or (x == 0 and y == 0 and z == 0) then
		return nil
	end
	local swim = root.pawn.swimming
	local swimState = memoryReadBytePtr(proc, player + swim.base, swim.swimming)
	return string.format("%d,%d,%.6f,%.6f,%.6f,%s", os.time(), zone, x, y, z,
		swimState ~= nil and tostring(swimState) or "")
end

local function main()
	local window = getWin()
	assert(window and window ~= 0, "Select a running Runes of Magic client.")
	local proc = assert(getProc(), "Could not open the selected Runes of Magic client.")
	local base = getClientExeAddress()
	assert(base and base ~= 0, "Could not locate Client.exe in the selected process.")
	if navsurveyMapNames then
		include("macros.lua")
		attach(window)
		commandMacro = assert(findMacroByName(COMMAND_MACRO_NAME), "Missing RB Command macro")
		resultMacro = assert(findMacroByName(RESULT_MACRO_NAME), "Missing RB result macro")
		settings.profile.hotkeys.MACRO = {}
		setupMacroHotkey()
	end

	local directory = getExecutionPath() .. "/navmesh/surveys"
	local prefix = navsurveyMapNames and "/rombot-map-survey-" or "/rombot-nav-survey-"
	local path = directory .. prefix .. os.date("%Y%m%d-%H%M%S") .. ".csv"
	local file = assert(io.open(path, "w"))
	assert(file:write("unix_time,zone_id,x,y,z,swim_state",
		navsurveyMapNames and ",map_name" or "", "\n"))
	assert(file:close())
	print("Recording to " .. path)
	print("Move the character normally. Press End to stop.")

	local waiting = false
	while windowValid(window) do
		local row = sample(proc, base)
		if row then
			if navsurveyMapNames then
				local name = RoMScript("GetZoneLocalName(GetCurrentWorldMapID())", true)
				-- Sample position after the game replies to keep both observations close together.
				row = sample(proc, base)
				if row then row = row .. "," .. csvText(type(name) == "string" and name or "") end
			end
		end
		if row then
			local output = assert(io.open(path, "a"))
			assert(output:write(row, "\n"))
			assert(output:close())
			waiting = false
		elseif not waiting then
			print("Waiting for an in-game character with readable coordinates.")
			waiting = true
		end
		yrest(250)
	end
end

setStopKey(key.VK_END)
startMacro(function()
	if not navsurveyMapNames then return main() end
	local ok, reason = pcall(main)
	if not ok then
		local log = assert(io.open(assert(os.getenv("TEMP")) .. "/navsurvey_map_error.txt", "w"))
		log:write(tostring(reason), "\n")
		log:close()
		os.exit(1)
	end
end, true)
