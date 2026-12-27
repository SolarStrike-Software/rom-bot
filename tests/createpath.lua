return function(test, loadProject)
	local function noop() end

	-- Exercise the recorder's local save routine without starting its keyboard loop.
	local function recorder(lookup, onOpen)
		local output, closed = {}, false
		local file = {
			write = function(_, text) output[#output + 1] = text end,
			close = function() closed = true end,
		}
		local env = loadProject({
			include = noop, startMacro = noop, setStartKey = noop, setStopKey = noop,
			settings = { load = noop, loadProfile = noop, hotkeys = { START_BOT = {}, STOP_BOT = {} } },
			database = { load = noop }, addresses = { game_root = { player = {} } },
			key = {}, args = {}, bot = {}, cli = {}, sw = {}, language = {},
			getProc = noop, getBaseAddress = noop, memoryReadUIntPtr = noop,
			CPlayer = function() return { update = noop } end,
			convertProfileName = noop, attach = noop, getWin = noop, getHwnd = noop,
			getConsoleAttributes = noop, showWindow = noop, yrest = noop,
			keyboardBufferClear = noop, cprintf = noop, sprintf = string.format,
			getKeyStrings = lookup,
			io = {
				stdin = { flush = noop, read = function() return "test" end },
				open = function(_, mode)
					if mode == "w" then
						if onOpen then onOpen() end
						return file
					end
				end,
			},
		}, "createpath.lua")
		for i = 1, math.huge do
			local name, save = debug.getupvalue(env.main, i)
			assert(name, "Missing saveWaypoints")
			if name == "saveWaypoints" then
				return function(list)
					save(list)
					assert(closed)
					return table.concat(output)
				end
			end
		end
	end

	test("saving a quest preserves the selected slot when reward IDs are missing or ambiguous", function()
		local keys = {
			["Tomb Battle Dagger"] = { "DIALOG_DAGGER", "Sys212440_name" },
			["Token"] = { "QUEST_123456" },
			["Ring"] = { "Sys210000_name", "Sys210001_name" },
		}
		local save = recorder(function(name, first)
			local matches = keys[name]
			if first and matches then return matches[1] end
			return matches
		end)
		local xml = save({
			{ wp_type = "WP", X = 1, Y = 2, Z = 3 },
			{ wp_type = "COMPLETE", id = 123456, name = "Quest", rewnum = "2",
				rewards = { "Unknown", "Tomb Battle Dagger", "Token", "Ring" } },
		})
		assert(xml:find("CompleteQuestByName(123456, 2) -- Quest", 1, true))
		assert(xml:find("-- Rewards: [1] Unknown, [2] Tomb Battle Dagger (212440), [3] Token, [4] Ring", 1, true))
		assert(not xml:find("Ring (", 1, true))
		assert(xml:find("</waypoint>\n</waypoints>", 1, true))
	end)

	test("NPC dialog choices use getTEXT only for a unique match", function()
		local keys = {
			Yes = { "BG_DLG_SURE_ENTER_ROOM", "SC_421660_1" },
			["Leave conversation"] = { "HOUSE_MAID_LEAVE_TALK" },
		}
		local save = recorder(function(text) return keys[text] end)
		local xml = save({
			{ wp_type = "WP", X = 1, Y = 2, Z = 3 },
			{ wp_type = "COBYNAME", text = "Yes" },
			{ wp_type = "COBYNAME", text = "Leave conversation" },
			{ wp_type = "COBYNAME", text = 'Ask about "Treasure"' },
		})
		assert(xml:find('ChoiceOptionByName("Yes")', 1, true))
		assert(xml:find('ChoiceOptionByName(getTEXT("HOUSE_MAID_LEAVE_TALK"))', 1, true))
		assert(xml:find([[ChoiceOptionByName("Ask about \"Treasure\"")]], 1, true))
	end)

	test("a formatting failure leaves the destination untouched", function()
		local opened = false
		local save = recorder(function() error("lookup failed") end, function() opened = true end)
		local ok, err = pcall(save, {
			{ wp_type = "COMPLETE", name = "Quest", rewards = { "Item" } },
		})
		assert(not ok and err:find("lookup failed", 1, true))
		assert(not opened)
	end)

	test("saving a quest without rewards needs no text lookup", function()
		local save = recorder(function() error("Unexpected lookup") end)
		local xml = save({ { wp_type = "COMPLETE", X = 1, Y = 2, Z = 3, name = "Quest" } })
		assert(xml:find('CompleteQuestByName("Quest")', 1, true))
		assert(not xml:find("-- Rewards:", 1, true))
	end)
end
