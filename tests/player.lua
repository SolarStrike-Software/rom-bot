return function(test, loadProject)
	local function fixture(stubs)
		stubs.class = function() return {} end
		-- These tests supply their own skill data and exercise player methods directly.
		stubs.include = function(name) assert(name == "pawn.lua" or name == "skill.lua") end
		local env = loadProject(stubs, "classes/player.lua")
		return setmetatable({ SkillQueue = {} }, { __index = env.CPlayer })
	end

	test("CPlayer queues skills by name or object in FIFO order", function()
		local profileSkill = { Name = "FIREBALL" }
		local player = fixture({
			settings = { profile = { skills = { profileSkill } } },
			CSkill = function(skill) return { Name = skill.Name } end,
		})
		local object = { Name = "STRIKE" }
		assert(player:getNextQueuedSkill() == nil)
		player:queueSkill("FIREBALL", true)
		player:queueSkill(object)
		local first = player:getNextQueuedSkill()
		assert(first.Name == "FIREBALL" and first.Blocking == true)
		assert(first ~= profileSkill and profileSkill.Blocking == nil)
		player:popSkillQueue()
		assert(player:getNextQueuedSkill() == object and object.Blocking == false)
		player:flushSkillQueue()
		assert(player:getNextQueuedSkill() == nil)
	end)

	test("CPlayer rejects unknown skill names and invalid queue entries", function()
		local messages = {}
		local player = fixture({
			settings = { profile = { skills = {} } },
			cli = { yellow = 1, red = 2 },
			cprintf = function(_, format, ...)
				messages[#messages + 1] = string.format(format, ...)
			end,
		})
		player:queueSkill("MISSING")
		player:queueSkill(42)
		assert(player:getNextQueuedSkill() == nil)
		assert(#messages == 2)
		assert(messages[1]:find("Unknown profile skill MISSING", 1, true))
		assert(messages[2]:find("'skill' is not a table", 1, true))
	end)

	test("CPlayer resets damage toggles and preserves Soul Bond cooldown", function()
		local damage = { Type = 1, Toggled = true, used = 4, LastCastTime = { low = 123, high = 456 } }
		local dot = { Type = 2, Toggled = true }
		local soulBond = { Name = "PRIEST_SOUL_BOND", Type = 3, Toggled = true, LastCastTime = { low = 77, high = 88 } }
		local player = fixture({
			settings = { profile = { skills = { damage, dot, soulBond } } },
			STYPE_DAMAGE = 1, STYPE_DOT = 2,
		})
		player:resetSkills()
		player:resetSkillLastCastTime()
		assert(damage.Toggled == false and dot.Toggled == false and soulBond.Toggled == true)
		assert(damage.used == 0 and dot.used == nil)
		assert(damage.LastCastTime.low == 0 and damage.LastCastTime.high == 0)
		assert(soulBond.LastCastTime.low == 77 and soulBond.LastCastTime.high == 88)
	end)

	test("CPlayer reads the global cooldown and scales the result", function()
		local player = fixture({
			addresses = { global_cooldown = { base = 100, offset = 12 } },
			getProc = function() return 4 end,
			getBaseAddress = function(offset)
				assert(offset == 112)
				return 1000 + offset
			end,
			memoryReadRepeat = function(kind, proc, address)
				assert(kind == "int" and proc == 4 and address == 1112)
				return 15
			end,
		})
		player:updateGlobalCooldown()
		assert(player.GlobalCooldown == 1.5)
	end)

	test("combat uses the configured mapped range and preserves ordinary approach arguments", function()
		local function noop() end
		local target = {Name="target", MaxHP=100, HP=100, Address=5, X=300, Z=0,
			updateXYZ=noop, updateHP=noop, updateTargetPtr=noop, updateLastHP=noop}
		local options = {MAX_FIGHT_TIME=20,AUTO_ELITE_FACTOR=2,COMBAT_DISTANCE=140}
		local env = loadProject({
			class=function() return {} end, include=noop, CLASS_WARDEN=7,
			settings={profile={options=options},options={MELEE_DISTANCE=45}},
			CPawn={new=function() return target end}, getGameTime=function() return 1 end, os=os,
			cprintf=noop, printf=noop, cli={}, language={}, Attack=noop,
			registerTimer=noop, secondsToTimer=noop, distance=function() return 300 end,
			io={open=function() return nil, "missing", 2 end},
		}, "classes/player.lua")
		local actor = {MaxHP=100,HP=100,Alive=true,X=0,Z=0,Class1=1,TargetPtr=5,aggro_start_time=0,
			updateMounted=noop, updateBattling=noop, updateHP=noop, updateAlive=noop,
			updateCasting=noop, updateTargetPtr=noop, updateXYZ=noop,
			haveTarget=function() return true end, getTarget=function() return target end}
		env.player = actor
		local stop = {}
		local function check(kind, pull, mapped)
			options.COMBAT_TYPE, options.COMBAT_RANGED_PULL = kind, pull
			local ranged = kind == "ranged" or pull
			function env.moveNavigationWaypoint(self, goal, directory, range)
				assert(mapped and self == actor and goal == target and directory == "maps")
				assert(range == (ranged and 140 or env.settings.options.MELEE_DISTANCE))
				error(stop)
			end
			function actor:moveTo(goal, ignore, keepMoving, range, ...)
				assert(not mapped and goal == target and ignore == true and keepMoving == ranged)
				assert(range == (ranged and 140 or 50) and select("#",...) == 0)
				error(stop)
			end
			-- Stop at the first movement call, before attack and loot handling.
			local ok, reason = pcall(env.CPlayer.fight,actor)
			assert(not ok and reason == stop, tostring(reason))
		end
		-- Auxiliary tools can include the player class without loading the bot.
		check("melee",false)
		local nav = loadProject({io=env.io}, "navigation_routes.lua")
		env.getProfileNavigationData = nav.getProfileNavigationData
		for _,case in ipairs({{}, {true}, {true,"missing"}, {false,"old"}}) do
			options.NAVIGATION_ENABLED,options.NAVIGATION_DATA = case[1],case[2]
			check("melee",false)
			check("ranged",false)
			check("melee",true)
		end
		env.getProfileNavigationData = function() return "maps" end
		check("melee",false,true)
		check("ranged",false,true)
		check("melee",true,true)
		env.settings.options.MELEE_DISTANCE = 50
		check("melee",false,true)
	end)

	test("collision jitter does not postpone a precise step's stuck timer", function()
		local function noop() end
		local tick = 0
		local env = loadProject({
			class=function() return {} end, include=noop, math=math,
			os={clock=function() return 0 end,time=function() return tick end,difftime=os.difftime},
			settings={profile={options={}},hotkeys={MOVE_FORWARD={},ROTATE_LEFT={},ROTATE_RIGHT={}}},
			keyboardRelease=noop, keyboardHold=noop, yrest=noop,
			distance=function(a,b) return b.X-a.X end,
			angleDifference=function() return 0 end,
			__WPL={getMode=function() return "waypoints" end},
		}, "classes/player.lua")
		local actor = {X=0,Z=0,Direction=0,HP=100,Alive=true,TargetPtr=0,Mounted=true,
			updateXYZ=noop,updateDirection=noop,updateTargetPtr=noop,faceDirection=noop,
			updateBattling=noop,updateHP=noop,updateAlive=noop,updateMounted=noop,checkAddress=noop}
		env.player = actor
		local goal = {X=30,Z=0,Type=4}
		function goal:update()
			tick = tick+1
			assert(tick < 8)
			actor.X = tick == 5 and 29 or tick/10
		end
		local moved, reason = env.CPlayer.moveTo(actor, goal, true, false, nil, 1.5)
		assert(not moved and reason == env.WF_STUCK and tick == 4)
		tick, actor.X = 0, 0
		assert(env.CPlayer.moveTo(actor, goal, true, true) and tick == 5)
	end)

	test("CPlayer restores navigation gait after interruption or error", function()
		local walking, movement, toggles = false, 0, 0
		local player = fixture({
			rawget = rawget,
			pcall = pcall,
			yrest = function() end,
			RoMScript = function()
				walking = not walking
				movement = walking and -128 or 0
				toggles = toggles + 1
				return true
			end,
		})
		local function getMovement() return movement end
		local function setMovement(_, value) movement = value end
		player.getMovement, player.setMovement = getMovement, setMovement

		local arrived, reason = player:withNavigationGait(function(selectGait)
			assert(selectGait(true) and walking and player:getMovement() == 0)
			player:setMovement(1)
			assert(movement == -127 and player:getMovement() == 1)
			return false, "interrupted"
		end)
		assert(not arrived and reason == "interrupted")
		assert(not walking and movement == 0 and toggles == 2)
		assert(player.getMovement == getMovement and player.setMovement == setMovement)

		local ran, err = pcall(player.withNavigationGait, player, function(selectGait)
			assert(selectGait(true))
			error("failed route")
		end)
		assert(not ran and err:find("failed route", 1, true))
		assert(not walking and movement == 0 and toggles == 4)
		assert(player.getMovement == getMovement and player.setMovement == setMovement)
	end)

	test("a coarse running step switches to walking only after missing a surveyed stop", function()
		local function idle() end
		local player, direction, pulses, walking, time
		player = fixture({
			settings = {hotkeys = {MOVE_FORWARD = {key = 1}}},
			getTime = function() return time end,
			deltaTime = function(a, b) return a-b end,
			rest = function(ms) time = time + ms end,
			yrest = idle,
			keyboardHold = function() pulses = pulses + 1 end,
			-- The client can apply the whole frame of movement after release.
			keyboardRelease = function() player.X = player.X + direction * (walking and 1 or 4) end,
		})
		player.Y, player.Z, player.HP, player.Alive = 0, 0, 100, true
		player.updateXYZ, player.updateHP, player.updateAlive, player.updateBattling = idle, idle, idle, idle
		player.getMovement = function() return 0 end
		player.faceDirection = function(_, angle) direction = math.cos(angle) end
		local function run(x, continuous, allowWalk, blockedAfterStep)
			player.X, pulses, walking, time = 0, 0, false, 0
			local goal = {X=x, Y=0, Z=0, waterfallWalking=false, waterfallContinuous=continuous}
			return player:moveNavigationHandoff(goal, 1, function(pos)
				return not blockedAfterStep or pulses == 0, math.abs(pos.X-x) <= .8
			end, function(wanted)
				assert(wanted and pulses == 1 and not continuous)
				walking = allowWalk
				return allowWalk
			end)
		end
		assert(run(2.5, false, true) and walking and pulses == 2)
		assert(run(3.5, false, true) and not walking and pulses == 1)
		assert(not run(2.5, false, true, true) and not walking and pulses == 1)
		assert(not run(2.5, false, false) and pulses == 1)
		assert(not run(2.5, true, true) and not walking)
	end)

	test("CPlayer can settle a running stair handoff inside its arrival distance", function()
		local player, pulses
		pulses = 0
		local function idle() end
		player = fixture({
			settings = { hotkeys = { MOVE_FORWARD = {key = 1} } },
			CWaypoint = function(x, z) return {X = x, Z = z} end,
			distance = function(a, b) return math.sqrt((a.X-b.X)^2 + (a.Y-b.Y)^2 + (a.Z-b.Z)^2) end,
			getTime = function() return 0 end,
			deltaTime = function() return 0 end,
			keyboardHold = function()
				pulses = pulses + 1
				player.X = .5
			end,
			keyboardRelease = idle,
			releaseKeys = idle,
			rest = idle,
			yrest = idle,
		})
		player.X, player.Y, player.Z, player.HP, player.Alive = 20, 10, 0, 100, true
		player.updateXYZ, player.updateHP, player.updateAlive, player.updateBattling = idle, idle, idle, idle
		player.faceDirection = idle
		player.getMovement = function() return 0 end
		player.moveTo = function(self, _, _, _, _, arrivalDistance)
			assert(arrivalDistance == 4.5)
			self.X, self.Y = 4.4, 0
			return true, 0
		end
		local goal = {X = 0, Y = 0, Z = 0, waterfallContinuous = true, waterfallWalking = false}
		local arrived, reason = player:moveNavigationHandoff(goal, 1, function(position)
			return true, position.Y == 0 and position.X <= .65
		end)
		assert(arrived and reason == 0 and pulses == 1)
	end)
end
