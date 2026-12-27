return function(test, loadProject)
	local function loadFunctions(stubs)
		stubs = stubs or {}
		stubs.settings = { options = {} }
		return loadProject(stubs, "functions.lua")
	end

	test("getKeyStrings searches cached values literally and returns stable keys", function()
		local loads = 0
		local env = loadFunctions({
			fileExists = function() return true end,
			cli = {}, cprintf = function() end, pcall = pcall,
			cprintf_ex = function() error("Unexpected text lookup warning") end,
			dofile = function()
				loads = loads + 1
				return {
					GAME_VERSION = "version", AC_INSTRUCTION_01 = "Instructions",
					Sys212440_name = "Tomb Battle Dagger",
					DIALOG_B = "50% [off]", DIALOG_A = "50% [off]",
				}
			end,
		})
		env.getGameVersion = function() return "version" end

		assert(env.getKeyStrings("Tomb Battle Dagger", true) == "Sys212440_name")
		assert(env.getTEXT("Sys212440_name") == "Tomb Battle Dagger")
		assert(env.getKeyStrings("50% [off]", true) == "DIALOG_A")
		assert(table.concat(env.getKeyStrings("50% [off]"), ",") == "DIALOG_A,DIALOG_B")
		assert(env.getKeyStrings("Dagger", true) == nil)
		assert(env.getKeyStrings("version") == nil)
		assert(loads == 1)
	end)

	test("a freshly collected text cache supports both lookup directions without reloading", function()
		local data = "AC_INSTRUCTION_01\0Instructions\0Sys212440_name\0Tomb Battle Dagger\0"
		local builds = 0
		local function noop() end
		local env = loadFunctions({
			fileExists = function() return false end,
			addresses = { text = { start_addr = 1, end_addr = #data + 1 } },
			memoryReadIntPtr = function(_, _, offset) return offset end,
			memoryReadString = function(_, address) return data:match("^[^%z]*", address) end,
			io = { open = function()
				builds = builds + 1
				return { write = noop, close = noop }
			end },
			print = noop, printf = noop, sprintf = string.format,
		})
		env.getProc, env.getBaseAddress = noop, noop
		env.getGameVersion = function() return "version" end

		assert(env.getKeyStrings("Tomb Battle Dagger", true) == "Sys212440_name")
		assert(env.getTEXT("Sys212440_name") == "Tomb Battle Dagger")
		assert(builds == 1)
	end)

	test("angleDifference uses the shorter arc across zero", function()
		local difference = loadFunctions().angleDifference
		assert(difference(0, 0) == 0)
		assert(difference(0, math.pi) == math.pi)
		assert(math.abs(difference(0.1, 2 * math.pi - 0.1) - 0.2) < 1e-10)
	end)

	test("trim strips outer whitespace and returns one value", function()
		local trim = loadFunctions().trim
		assert(trim("\t two words \r\n") == "two words")
		assert(trim(" \t ") == "")
		assert(select("#", trim("word")) == 1)
	end)

	test("nearest segment point projects and clamps to the endpoints", function()
		local nearest = loadFunctions({
			CWaypoint = function(x, z) return { X = x, Z = z } end,
		}).getNearestSegmentPoint
		local point = nearest(4, 3, 0, 0, 10, 0)
		assert(point.X == 4 and point.Z == 0)
		point = nearest(-1, 3, 0, 0, 10, 0)
		assert(point.X == 0 and point.Z == 0)
		point = nearest(11, 3, 0, 0, 10, 0)
		assert(point.X == 10 and point.Z == 0)
		point = nearest(4, 3, 2, 1, 2, 1)
		assert(point.X == 2 and point.Z == 1)
	end)

	test("distance supports scalar and table points", function()
		local distance = loadFunctions().distance
		assert(distance(10, 20, 13, 24) == 5)
		assert(distance(10, 20, 0, 13, 24, 12) == 13)
		assert(distance({ X = 10, Z = 20, Y = 100 }, { 13, 24 }) == 5)
		assert(distance({ 10, 20, 0 }, { X = 13, Z = 24, Y = 12 }) == 13)
	end)

	test("distance rejects missing horizontal coordinates", function()
		local ok, message = pcall(loadFunctions().distance, { X = 10 }, { 13, 24 })
		assert(not ok and message:find("Error: nil value passed to distance()", 1, true))
	end)

	test("parseItemLink preserves return counts and fallback values", function()
		local parse = loadFunctions().parseItemLink
		assert(select("#", parse(nil)) == 0)
		assert(select("#", parse("")) == 0)
		assert(select("#", parse("unmatched")) == 3)
		local id, color, name = parse("unmatched")
		assert(id == 0 and color == 0 and name == "<invalid>")
		id, color, name = parse("|Hitem:1a|h|c00ff00[Example Item]|r|h")
		assert(id == 26 and color == 65280 and name == "Example Item")
	end)

	test("window title reports XP gained without movement", function()
		local now, xp, title, titleUpdates = 111, 0, nil, 0
		local player = {
			Address = 500, Name = "Wanderer", X = 12, Z = 34,
			LastExpUpdateTime = 100, ExpUpdateInterval = 10, ExpInsertPos = 0,
			ExpTable = {}, ExpTableMaxSize = 10, ExpPerMin = 0, TimeTillLevel = 0,
		}
		local env = loadFunctions({
			player = player, BOT_VERSION = "test", sprintf = string.format,
			language = { [600] = "%s [%s] (%d,%d) - %d exp/min, %d minutes till level up" },
			os = { time = function() return now end, difftime = os.difftime },
			addresses = {
				class_info = { base = 100, offset = 40, size = 64, level = 8 },
				game_root = { pawn = { class1 = 4 } }, exp_table = 200,
			},
			memoryReadUInt = function(_, address)
				assert(address == 100)
				return 1000
			end,
			getHwnd = function() return 1 end,
			setWindowName = function(_, value)
				title, titleUpdates = value, titleUpdates + 1
			end,
		})
		env.isInGame = function() return true end
		env.getProc = function() return 1 end
		env.getBaseAddress = function(address) return address end
		env.memoryReadRepeat = function(kind, _, address, offset)
			if kind == "int" and address == 504 then return 2 end
			if kind == "int" and address == 1112 then return 10 end
			if kind == "int" and address == 1104 then return xp end
			assert(kind == "intptr" and address == 200 and offset == 72, "Unexpected XP read address")
			return 2200
		end

		env.timedSetWindowName()
		assert(titleUpdates == 1 and player.LastExp == 0)
		now, xp = 123, 120
		env.timedSetWindowName()
		assert(title == "test [Wanderer] (12,34) - 600 exp/min, 3 minutes till level up")
		env.timedSetWindowName()
		assert(titleUpdates == 2)
		now, xp = 133, nil
		player.X = 13
		env.timedSetWindowName()
		assert(title == "test [Wanderer] (13,34) - 600 exp/min, 3 minutes till level up")
		now, xp = 141, 150
		env.timedSetWindowName()
		assert(title == "test [Wanderer] (13,34) - 300 exp/min, 6 minutes till level up")
	end)
end
