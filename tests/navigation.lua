local function p(x, z, y)
	return {X = x, Y = y or 0, Z = z}
end

-- Clearance-adjusted synthetic patch. The open band above the wall
-- connects both sides. The separate upper floor overlaps the lower floor.
local mesh = {
	vertices = {
		p(0, 0), p(4, 0), p(6, 0), p(10, 0),
		p(0, 6), p(4, 6), p(6, 6), p(10, 6),
		p(0, 10), p(4, 10), p(6, 10), p(10, 10),
		p(0, 0, 5), p(4, 0, 5), p(0, 6, 5),
	},
	triangles = {
		{1, 2, 6}, {1, 6, 5}, {3, 4, 8}, {3, 8, 7},
		{5, 6, 10}, {5, 10, 9}, {6, 7, 11}, {6, 11, 10},
		{7, 8, 12}, {7, 12, 11}, {13, 14, 15},
	},
}

return function(test, loadProject)
	local find = loadProject({}, "navigation.lua").findNavigationPath

	test("navigation returns only the exact target across clear triangles", function()
		local target = p(9, 9)
		local route = assert(find(mesh, p(1, 9), target))
		assert(#route == 1 and route[1] == target)
	end)

	test("navigation detours around the wall with two turns", function()
		local start, target = p(2, 2), p(8, 2)
		local direct, reason = find(mesh, start, target, true)
		assert(not direct and reason == "blocked_segment")
		local route = assert(find(mesh, start, target))
		assert(#route == 3 and route[3] == target)
		assert(route[1].X == 4 and route[1].Z == 6)
		assert(route[2].X == 6 and route[2].Z == 6)
		for _, waypoint in ipairs(route) do
			local segment = assert(find(mesh, start, waypoint, true))
			assert(#segment == 1 and segment[1] == waypoint)
			start = waypoint
		end
		local reverse = assert(find(mesh, target, p(2, 2)))
		assert(#reverse == 3 and reverse[1].X == 6 and reverse[2].X == 4)
	end)

	test("navigation rejects disconnected floors and a gap excluded for clearance", function()
		local route, reason = find(mesh, p(1, 1), p(1, 1, 5))
		assert(route == nil and reason == "disconnected")
		local narrow = {vertices = mesh.vertices, triangles = {
			mesh.triangles[1], mesh.triangles[2], mesh.triangles[3], mesh.triangles[4],
		}}
		route, reason = find(narrow, p(2, 2), p(8, 2))
		assert(route == nil and reason == "disconnected")
	end)

	test("navigation rejects a target outside the walkable surface", function()
		local route, reason = find(mesh, p(2, 2), p(5, 2))
		assert(route == nil and reason == "target_outside_mesh")
		route, reason = find(mesh, p(2, 2), p(2, 2, 1))
		assert(route == nil and reason == "target_outside_mesh")
	end)

	test("navigation keeps a tolerated hit across a spatial cell boundary", function()
		local narrow = {
			vertices = {p(16, 0), p(17, 0), p(16, .001)},
			triangles = {{1, 2, 3}},
		}
		local near = p(16 - .00005, .0002)
		assert(find(narrow, near, near, true))
	end)

	test("navigation indexes a triangle larger than the cell coverage limit", function()
		local wide = {
			vertices = {p(-1024, -1024), p(1024, -1024), p(-1024, 1024)},
			triangles = {{1, 2, 3}},
		}
		local target = p(-500, 0)
		assert(assert(find(wide, p(0, -500), target, true))[1] == target)
	end)

	test("navigation opt-in uses the installed catalog without a profile path", function()
		local root = "bot/navmesh/"
		local allMaps = root .. "steam-all-maps"
		local standard = root .. "howling-silverspring-varanas"
		local allCatalog = allMaps .. "/catalog.lua"
		local regionalCatalog = standard .. "/catalog.lua"
		local legacyManifest = standard .. "/manifest.lua"
		for _, case in ipairs({
			{files = {[allCatalog] = true, [regionalCatalog] = true}, expected = allMaps},
			{files = {[regionalCatalog] = true}, expected = standard},
			{files = {[legacyManifest] = true}, expected = standard},
			{files = {}},
		}) do
			local checks = 0
			local env = loadProject({
				getExecutionPath = function() return "bot" end,
				io = {open = function(path)
					checks = checks + 1
					if case.files[path] or path == "survey/manifest.lua" then
						return {close = function() end}
					end
				end},
			}, "navigation_routes.lua")
			local effective = env.getProfileNavigationData
			assert(effective({NAVIGATION_DATA="survey"}) == nil)
			assert(effective({NAVIGATION_ENABLED=false}) == nil)
			assert(checks == 0)
			assert(effective({NAVIGATION_ENABLED=true, NAVIGATION_DATA="survey"}) == "survey")
			assert(effective({NAVIGATION_ENABLED=true}) == case.expected)
			local initialChecks = checks
			assert(effective({NAVIGATION_ENABLED=true, NAVIGATION_DATA=""}) == case.expected)
			assert(checks == initialChecks)
		end
	end)

	test("startup colors and separates navigation notices without loading tiles or probing disabled profiles", function()
		local probes, loads = 0, 0
		local color, message
		local env = loadProject({
			pcall = pcall, pairs = pairs, tostring = tostring,
			cli = {white=15, yellow=14, green=2, red=4},
			cprintf = function(value, ...)
				assert(message == nil, "Duplicate navigation notice")
				color, message = value, string.format(...)
			end,
			io = {open=function(path)
				probes = probes + 1
				if path ~= "missing/catalog.lua" and path ~= "missing/manifest.lua" and path ~= "legacy/catalog.lua" then
					return {close=function() end}
				end
			end},
			dofile = function(path)
				loads = loads + 1
				if path == "invalid/catalog.lua" then error("Corrupt catalog", 0) end
				if path == "legacy/manifest.lua" then return {seams={}} end
				assert(path == "maps/catalog.lua")
				return {version=1, maps={[2]={}, [400]={}}, runtimeZones={[304]={}}}
			end,
		}, "navigation_routes.lua")
		local options = {NAVIGATION_DATA="missing"}
		local function check(expectedColor, text)
			message = nil
			env.printNavigationStatus(options)
			assert(color == expectedColor and message == "\nNavigation: " .. text .. "\n\n", message)
		end
		check(env.cli.white, "DISABLED - Using ordinary movement.")
		options.NAVIGATION_ENABLED = false
		check(env.cli.white, "DISABLED - Using ordinary movement.")
		assert(probes == 0 and loads == 0)
		options.NAVIGATION_ENABLED = true
		check(env.cli.yellow, "ENABLED - No map data found. Using ordinary movement.")
		assert(loads == 0)
		options.NAVIGATION_DATA = "maps"
		for i = 1, 2 do
			check(env.cli.green, "ENABLED - Loaded catalog with 2 map IDs.\nMap data: maps")
		end
		assert(loads == 1)
		options.NAVIGATION_DATA = "legacy"
		check(env.cli.green, "ENABLED - Loaded legacy atlas.\nMap data: legacy")
		options.NAVIGATION_DATA = "invalid"
		check(env.cli.red, "ERROR - Unable to load map data. Routing blocked.\nCorrupt catalog\nCheck NAVIGATION_DATA or rebuild the maps.")
	end)

	test("profiles without maps retain ordinary waypoint and wander movement", function()
		local calls, probes = 0, 0
		local env = loadProject({
			io = {open=function()
				probes = probes + 1
				return nil, "No such file or directory", 2
			end},
			dofile = function() error("Unexpected navigation data load") end,
			RoMScript = function() error("Unexpected game query") end,
		}, "navigation_routes.lua")
		local actor, goal = p(0,0), p(90,7)
		function actor:moveTo(target, ignore, continuous, ...)
			assert(target == goal and ignore == nil and continuous == true and select("#",...) == 0)
			calls = calls + 1
			return false, 42
		end
		for i, options in ipairs({
			{}, {NAVIGATION_ENABLED=false}, {NAVIGATION_DATA="old"},
			{NAVIGATION_ENABLED=false,NAVIGATION_DATA="old"},
			{NAVIGATION_ENABLED=true}, {NAVIGATION_ENABLED=true,NAVIGATION_DATA=""},
			{NAVIGATION_ENABLED=true,NAVIGATION_DATA="navmesh/never-built"},
		}) do
			local directory = env.getProfileNavigationData(options)
			assert(not directory, "Missing maps should leave normal movement enabled")
			if i <= 4 then assert(probes == 0) end
			for _,wander in ipairs({false,{Radius=200},{Radius=0}}) do
				local arrived, reason = env.moveNavigationWaypoint(actor,goal,directory,nil,wander)
				assert(not arrived and reason == 42)
			end
		end
		assert(calls == 21)
	end)

	test("missing explicit maps never substitute a different installation or bypass strict routing", function()
		local files = {["./navmesh/steam-all-maps/catalog.lua"]=true, ["partial/catalog.lua"]=true}
		local releases = 0
		local env = loadProject({
			getExecutionPath=function() return "." end,
			io={open=function(path)
				if files[path] then return {close=function() end} end
				if path == "restricted/catalog.lua" then return nil,"access denied",13 end
				return nil,"missing",2
			end},
			dofile=function() error("Corrupt catalog") end,
			pcall=pcall, WF_STUCK=3, printf=function() end,
			releaseKeys=function() releases = releases + 1 end,
		}, "navigation_routes.lua")
		local options = {NAVIGATION_ENABLED=true,NAVIGATION_DATA="missing"}
		assert(not env.getProfileNavigationData(options))
		assert(env.getProfileNavigationData({NAVIGATION_ENABLED=true})=="./navmesh/steam-all-maps")
		local actor = {moveTo=function() error("Unexpected direct movement") end}
		assert(not env.moveNavigationWaypoint(actor,p(2,2),nil,nil,nil,true))
		options.NAVIGATION_DATA = "partial"
		assert(env.getProfileNavigationData(options) == "partial")
		assert(not env.moveNavigationWaypoint(actor,p(2,2),"partial"))
		options.NAVIGATION_DATA = "restricted"
		assert(env.getProfileNavigationData(options) == "restricted")
		assert(not env.moveNavigationWaypoint(actor,p(2,2),"restricted"))
		assert(releases == 3)
	end)

	test("navigation catalog isolates overlapping maps and shares an outdoor atlas", function()
		local files = {
			["maps/catalog.lua"] = function()
				return {version=1, maps={
					[1]={atlas="world"}, [2]={atlas="world"},
					[110]={floor="barren.lua"}, [118]={floor="dragon.lua"},
				}, runtimeZones={[304]={floor="ranch.lua"}}}
			end,
			["maps/barren.lua"] = function() return mesh end,
			["maps/ranch.lua"] = function() return mesh end,
			["maps/dragon.lua"] = function()
				return {vertices={p(0,0,20),p(10,0,20),p(0,10,20)}, triangles={{1,2,3}}}
			end,
		}
		local env = loadProject({
			dofile = function(path) return assert(files[path], path)() end,
			io = {open=function(path) if files[path] then return {close=function() end} end end},
		}, "navigation.lua", "navigation_routes.lua")
		local outdoor, loads = {}, 0
		env.loadNavigationAtlas = function(path)
			assert(path == "maps/world" or path == "legacy")
			loads = loads + 1
			return outdoor
		end
		local catalog = env.loadNavigationCatalog("maps")
		assert(catalog:selectMap(1) == outdoor and catalog:selectMap(2) == outdoor and loads == 1)
		local barren = assert(catalog:selectMap(110))
		local dragon = assert(catalog:selectMap(118))
		assert(barren:route(p(1,1), p(2,2)))
		assert(not dragon:route(p(1,1), p(2,2)))
		assert(dragon:route(p(1,1,20), p(2,2,20)))
		assert(not barren:route(p(1,1,20), p(2,2,20)))
		local unknown, reason = catalog:selectMap(999)
		assert(unknown == nil and reason == "unmapped_game_map")
		local ranch, _, identity = catalog:selectMap(-1, 304)
		assert(ranch and ranch ~= barren and identity == "zone:304")
		assert(catalog:selectMap(nil, 304) == ranch)
		assert(catalog:selectMap(-1, 305) == nil)
		assert(catalog:selectMap(999, 304) == nil)
		assert(env.loadNavigationCatalog("legacy") == outdoor)
	end)

	test("Residence selects only the active style, including a mapless zone, and never walks through a gap", function()
		local files = {
			["maps/catalog.lua"] = {version=1, maps={[400]={residence="releases/test/house"}}},
			["maps/releases/test/house/layouts.lua"] = {
				[575523]={key=542670,icon="housetype_00"},
				[578537]={key=542672,icon="housetype_02"},
			},
			["maps/releases/test/house/575523.lua"] = mesh,
			["maps/releases/test/house/578537.lua"] = {
				vertices={p(0,0,20),p(10,0,20),p(0,10,20)}, triangles={{1,2,3}}
			},
		}
		local map, house, texture = 400, 575523, nil
		local env = loadProject({
			dofile = function(path) return assert(files[path], path) end,
			io = {open=function(path) if files[path] then return {close=function() end} end end},
			debug=debug, pcall=pcall, WF_NONE=0, WF_STUCK=1,
			getZoneId=function() return 400 end, isInGame=function() return true end,
			printf=function() end, yrest=function() end, releaseKeys=function() end,
			distance=function(a,b) return math.sqrt((a.X-b.X)^2+(a.Y-b.Y)^2+(a.Z-b.Z)^2) end,
			CWaypoint=function(x,z,y) return p(x,z,y) end,
			RoMScript=function(script, single)
				assert(single)
				if script == "GetCurrentWorldMapID()" then return map end
				assert(#script <= 254)
				if not house then return nil, "RoMScript timed out" end
				local api = {
					tonumber=tonumber,
					Houses_GetHouseInfo=function() return "home", 1, house end,
					Houses_GetTypeCount=function() return 2 end,
					Houses_GetTypeInfo=function(i) return "name", texture, true, i==2 end,
				}
				local code = "return " .. script
				if setfenv then return setfenv(assert(loadstring(code)), api)() end
				return assert(load(code, "house", "t", api))()
			end,
		}, "navigation.lua", "navigation_routes.lua")
		local catalog = env.loadNavigationCatalog("maps")
		local home, _, identity = catalog:selectMap(400, nil, 575523)
		assert(home and identity == 400 and home == catalog:selectMap(400, nil, "542670"))
		local other, _, zone = catalog:selectMap(-1, 400, "Interface\\Icons\\House_System\\HouseType_02.dds")
		assert(other and other ~= home and zone == "zone:400")
		assert(other == catalog:selectMap(nil, 400, 578537))
		assert(not other:route(p(1,1), p(2,2)) and other:route(p(1,1,20), p(2,2,20)))
		assert(not catalog:selectMap(999, 400, 575523))
		for _, unknown in ipairs({0,1,999999,"unknown"}) do
			local selected, reason = catalog:selectMap(400, nil, unknown)
			assert(not selected and reason == "unknown_residence_layout")
		end
		local actor, moves = p(1,1), 0
		function actor:updateXYZ() end
		function actor:moveTo(point)
			moves = moves + 1
			self.X,self.Y,self.Z = point.X,point.Y,point.Z
			return true,0
		end
		assert(env.moveNavigationWaypoint(actor,p(2,2),"maps") and moves == 1)
		assert(not env.moveNavigationWaypoint(actor,p(5,2),"maps") and moves == 1)
		map,house,texture = -1,2,"housetype_02"
		assert(not env.moveNavigationWaypoint(actor,p(1,1),"maps") and moves == 1)
		actor.Y = 20
		assert(env.moveNavigationWaypoint(actor,p(1,1,20),"maps") and moves == 2)
		texture = "housetype_unknown"
		assert(not env.moveNavigationWaypoint(actor,p(2,2,20),"maps") and moves == 2)
		house = nil
		assert(not env.moveNavigationWaypoint(actor,p(2,2,20),"maps") and moves == 2)
	end)

	test("a map lookup timeout pauses Wander and the next request can move", function()
		local start, goal = p(1, 1), p(15, 1)
		local moves, releases, waited = 0, 0, 0
		function start:updateXYZ() end
		function start:moveTo(point)
			moves = moves + 1
			self.X, self.Y, self.Z = point.X, point.Y, point.Z
			return true, 0
		end
		local mapID
		local lookupError = "RoMScript timed out"
		local env = loadProject({
			debug = debug, pcall = pcall, WF_NONE = 0,
			CWaypoint = function(x,z,y) return p(x,z,y) end,
			distance = function(a,b) return math.sqrt((a.X-b.X)^2+(a.Y-b.Y)^2+(a.Z-b.Z)^2) end,
			getZoneId = function() return 2 end,
			isInGame = function() return mapID ~= nil end,
			releaseKeys = function() releases = releases + 1 end,
			yrest = function(ms) waited = waited + ms end,
			printf = function(_, reason) assert(reason == "RoMScript timed out") end,
			RoMScript = function()
				if not mapID then return nil, lookupError end
				return mapID
			end,
		}, "navigation_routes.lua")
		env.loadNavigationCatalog = function()
			return {selectMap=function(_, displayed, zone)
				if displayed ~= 2 then
					if not displayed then assert(zone == 2) end
					return nil, "unmapped_game_map"
				end
				return {route=function() return {goal} end}, nil, 2
			end}
		end
		local wander = {OrigX=start.X, OrigZ=start.Z, Radius=300}
		local moved, reason = env.moveNavigationWaypoint(start, goal, "maps", nil, wander)
		assert(not moved and reason == 0 and moves == 0 and releases == 1 and waited == 1000)
		env.printf = function() end
		lookupError = nil
		assert(not env.moveNavigationWaypoint(start, goal, "maps", nil, wander) and moves == 0)
		mapID = "999"
		assert(env.moveNavigationWaypoint(start, goal, "maps", nil, wander) and moves == 1)
		assert(not env.moveNavigationWaypoint(start, goal, "maps", nil, nil, true) and moves == 1)
		mapID = "2"
		assert(env.moveNavigationWaypoint(start, goal, "maps", nil, wander))
		assert(moves == 2 and start.X == goal.X)
	end)

	test("mapped wander reaches the sampled destination around a wall beyond 24 units", function()
		local vertices = {}
		for i, vertex in ipairs(mesh.vertices) do
			vertices[i] = p(vertex.X * 10, vertex.Z * 10, vertex.Y)
		end
		local files = {
			["atlas/manifest.lua"] = {tiles={["96-96"]=true}, seams={}},
			["atlas/tiles/96-96.lua"] = {vertices=vertices, triangles=mesh.triangles},
		}
		local env = loadProject({
			dofile = function(path) return assert(files[path], path) end,
			setmetatable = setmetatable,
		}, "navigation.lua", "navigation_routes.lua")
		local atlas = env.loadNavigationAtlas("atlas")
		local wander = {OrigX=20, OrigZ=20, Radius=120}
		local start, goal = p(20,20), {X=80,Z=20}
		local route = assert(atlas:route(start, goal, wander))
		assert(#route == 3 and route[1].Z == 60 and route[2].Z == 60)
		assert(route[3].X == 80 and route[3].Z == 20)

		-- Both endpoints fit, but the only way around the wall leaves this area.
		local tight = {OrigX=50, OrigZ=20, Radius=60}
		local rejected, reason = atlas:route(start, goal, tight)
		assert(not rejected and reason == "outside_wander_area")
		-- Combat can pull the player outside. A return route still needs the detour.
		assert(atlas:route(start, goal, {OrigX=80, OrigZ=20, Radius=60}))
	end)

	test("missing coverage tries a short wander step and preserves combat targeting", function()
		local actor, goal = p(0, 0), p(70, 0)
		local miss = "unmapped_wander_start"
		local env = loadProject({
			debug = debug, pcall = pcall, WF_NONE = 0, WF_TARGET = 2, WF_STUCK = 3,
			CWaypoint = function(x, z, y) return p(x, z, y) end,
			releaseKeys = function() end, yrest = function() end, printf = function() end,
		}, "navigation_routes.lua")
		env.loadNavigationCatalog = function()
			return {route = function() return nil, miss end}
		end
		function actor:updateXYZ() end
		local wander = {OrigX=55, OrigZ=0, Radius=60}
		function actor:moveTo(point, _, keepMoving, range, tolerance)
			assert(point.X == 24 and point.Z == 0 and point.Type == goal.Type)
			assert(not keepMoving and not range and tolerance == 1.5)
			return true, 0
		end
		goal.Type = 4
		assert(env.moveNavigationWaypoint(actor, goal, "maps", nil, wander))
		for _, reason in ipairs({"disconnected_tiles", "invalid_corridor", "outside_wander_area"}) do
			miss = reason
			local moved, failure = env.moveNavigationWaypoint(actor, goal, "maps", nil, wander)
			assert(not moved and failure == env.WF_NONE)
		end

		miss = "unmapped_endpoint"
		actor.TargetPtr, goal.Address, goal.HP = 7, 7, 50
		function actor:updateTargetPtr() end
		function goal:isAlive() return not self.dead end
		function goal:updateXYZ() end
		function goal:updateHP() end
		function actor:moveTo(point, ignoreTargets, keepMoving, range, _, stillTargeted)
			assert(point == goal and ignoreTargets and not keepMoving and range == 15 and stillTargeted())
			goal.HP, goal.dead = 2, true
			assert(not stillTargeted())
			goal.dead = false
			self.TargetPtr = 0
			assert(not stillTargeted())
			return false, 2
		end
		local moved, reason = env.moveNavigationWaypoint(actor, goal, "maps", 15)
		assert(not moved and reason == 2)
	end)

	test("moving combat targets use current range and can outrun a route without trapping the actor", function()
		local actor, goal = p(0, 0), p(50, 0)
		actor.TargetPtr, goal.Address, goal.HP = 7, 7, 30
		function actor:updateTargetPtr() end
		function actor:updateXYZ() end
		function goal:isAlive() return true end
		function goal:updateXYZ() end
		function goal:updateHP() end
		local moves, drift = 0, -8
		local env = loadProject({
			debug=debug, pcall=pcall, WF_NONE=0, WF_TARGET=1, WF_DIST=2, WF_STUCK=3,
			distance=function(a,b) return math.abs(a.X-b.X) end,
			CWaypoint=p, WPT_RUN=5, releaseKeys=function() end, yrest=function() end,
		}, "navigation_routes.lua")
		env.loadNavigationCatalog = function()
			return {route=function() return {p(goal.X,goal.Z)} end}
		end
		function actor:moveTo(point, ignore, _, range)
			assert(ignore and range == 15)
			moves = moves + 1
			self.X, goal.X = point.X-14, point.X+drift
			return true, 0
		end
		assert(env.moveNavigationWaypoint(actor, goal, "maps", 15) and moves == 1)
		goal.X, drift = 90, 12
		local arrived, reason = env.moveNavigationWaypoint(actor, goal, "maps", 15)
		assert(not arrived and reason == 2 and moves == 3)
	end)

	test("navigation follows the mesh between direct coverage handoffs", function()
		local files = {
			["atlas/manifest.lua"] = {tiles={["96-96"]=true},seams={}},
			["atlas/tiles/96-96.lua"] = mesh,
			["maps/catalog.lua"] = {version=1,maps={[2]={floor="ground.lua"}}},
			["maps/ground.lua"] = mesh,
			["split/manifest.lua"] = {tiles={["96-96"]=true},seams={}},
			["split/tiles/96-96.lua"] = {vertices=mesh.vertices,triangles={unpack(mesh.triangles,1,4)}},
		}
		local env = loadProject({
			dofile = function(path) return assert(files[path], path) end,
			io = {open = function(path) if files[path] then return {close=function() end} end end},
			debug = debug, pcall = pcall, setmetatable = setmetatable,
			WF_NONE = 0, WF_STUCK = 3, WF_COMBAT = 4,
			CWaypoint = function(x,z,y) return p(x,z,y) end,
			distance = function(a,b) return math.sqrt((a.X-b.X)^2+(a.Y-b.Y)^2+(a.Z-b.Z)^2) end,
			RoMScript = function() return 2 end,
			isInGame = function() return true end,
			releaseKeys = function() end, yrest = function() end, printf = function() end,
		}, "navigation.lua", "navigation_routes.lua")
		local function walker(x,z,y)
			local actor = p(x,z,y)
			actor.moves = {}
			function actor:updateXYZ() end
			function actor:moveTo(point, _, _, _, tolerance)
				self.moves[#self.moves+1] = {point=point,tolerance=tolerance}
				self.X,self.Y,self.Z = point.X,point.Y,point.Z
				return true, 0
			end
			return actor
		end
		for _, directory in ipairs({"atlas", "maps"}) do
			local actor, target = walker(2,2), p(100,2)
			target.Type = 5
			assert(env.moveNavigationWaypoint(actor, target, directory))
			local moves = actor.moves
			assert(#moves >= 4 and moves[1].point.Z == 6 and moves[1].point.Type == target.Type)
			assert(moves[#moves-1].point.X > 9 and moves[#moves-1].point.X <= 10)
			assert(moves[#moves].point == target)

			actor, target = walker(4.81,2,.72), p(2,8)
			assert(env.moveNavigationWaypoint(actor, target, directory))
			assert(#actor.moves >= 2 and actor.moves[1].point.X < 4 and actor.moves[1].tolerance == .25)
			assert(actor.X == target.X and actor.Z == target.Z)

			actor = walker(4.81,2,.72)
			function actor:moveTo()
				assert(#self.moves == 0)
				self.moves[1] = true
				return false, 4
			end
			local moved, reason = env.moveNavigationWaypoint(actor, target, directory)
			assert(not moved and reason == 4 and #actor.moves == 1)
		end

		local actor, target = walker(-.81,2,.72), p(100,2)
		assert(env.moveNavigationWaypoint(actor, target, "atlas"))
		assert(actor.moves[1].tolerance == .25 and actor.moves[1].point.X > 0)
		local detoured = false
		for step = 2, #actor.moves-1 do
			detoured = detoured or actor.moves[step].point.Z >= 6
		end
		assert(detoured and actor.moves[#actor.moves].point == target)

		actor, target = walker(2,2), p(5.6,2)
		assert(env.moveNavigationWaypoint(actor, target, "split"))
		assert(#actor.moves == 2 and actor.moves[1].point.X <= 4 and actor.moves[2].point == target)
		actor = walker(2,2)
		assert(not env.moveNavigationWaypoint(actor, p(8,2), "split") and #actor.moves == 0)
	end)

	test("a displayed map change invalidates remaining steps and replans from the new position", function()
		local id, now, reads, refresh, releases = 2, 0, 0, 0, 0
		local loading, waits = false, 0
		local actor, goal = p(0,0), p(30,0)
		goal.Type = 4
		local env = loadProject({
			debug=debug, pcall=pcall, WF_NONE=0, WF_TARGET=1, WF_STUCK=3,
			CWaypoint=p, printf=function() end,
			distance=function(a,b) return math.abs(a.X-b.X) end,
			getTime=function() return now end, deltaTime=function(a,b) return a-b end,
			isInGame=function() return not loading end, getZoneId=function() return 1002 end,
			RoMScript=function() reads=reads+1; return id end,
			releaseKeys=function() releases=releases+1 end, yrest=function()
				if loading or id==0 then
					waits=waits+1
					loading=false
					id=waits<3 and 0 or 3
				end
			end,
		}, "navigation_routes.lua")
		function actor:updateXYZ() end
		function actor:checkAddress() refresh=refresh+1 end
		local routeMode
		env.loadNavigationCatalog = function()
			return {selectMap=function(_,map)
				if map == 2 then return {route=function() return {p(10,0),p(20,0),goal} end} end
				assert(map == 3)
				return {route=function(_,start,target)
					assert(start.X==10 and target==goal and refresh>0)
					if routeMode=="gap" then return nil,"unmapped_endpoint" end
					return {p(25,0),goal}
				end}
			end}
		end
		local steps
		function actor:moveTo(point,ignore,_,_,_,guard)
			steps[#steps+1]=point.X
			assert(not ignore and point.Type==4 and guard())
			self.X=point.X
			if point.X==10 then
				id=3
				if routeMode=="loading" then
					loading=true
					assert(not guard())
					return false,env.WF_TARGET
				end
				if routeMode=="during" then
					local before=reads
					now=now+100
					assert(guard() and reads==before)
					now=now+1000
					assert(not guard())
					return false,env.WF_TARGET
				end
			end
			return true,0
		end
		for _,mode in ipairs({"between","during","loading","gap","wander","portal"}) do
			routeMode, actor.X, id, steps, refresh, releases = mode, 0, 2, {}, 0, 0
			local ok = env.moveNavigationWaypoint(actor,goal,"maps",nil,mode=="wander" and {} or nil,mode=="portal")
			assert(releases>0)
			if mode=="between" or mode=="during" or mode=="loading" then
				assert(ok and refresh==1 and table.concat(steps,",")=="10,25,30")
				if mode=="loading" then assert(waits==3) end
			else
				assert(not ok and #steps==1)
			end
		end
		id,steps=0,{}
		assert(not env.moveNavigationWaypoint(actor,goal,"maps") and #steps==0)
	end)

	test("a winding map boundary allows progress but repeated stationary changes stop", function()
		local actor,goal=p(0,0),p(50,0)
		local id,steps,limit
		local env=loadProject({
			debug=debug,pcall=pcall,WF_NONE=0,WF_TARGET=1,WF_STUCK=3,CWaypoint=p,
			releaseKeys=function() end,printf=function() end,yrest=function() end,
			isInGame=function() return true end,RoMScript=function() return id end,
			distance=function(a,b) return math.abs(a.X-b.X) end,
		},"navigation_routes.lua")
		local atlas={}
		function atlas:route(start,target)
			if steps>=limit then return {target} end
			return {p(start.X+2,0),p(-1,0),target}
		end
		env.loadNavigationCatalog=function()
			return {selectMap=function(_,map) assert(map==id); return atlas end}
		end
		function actor:checkAddress() end
		function actor:updateXYZ() end
		function actor:moveTo(point,_,_,_,_,guard)
			assert(point.X>=0 and guard())
			steps=steps+1
			if limit==4 then self.X=point.X end
			if steps<=limit then id=id==2 and 10000 or 2 end
			return true,0
		end
		id,steps,limit=2,0,4
		assert(env.moveNavigationWaypoint(actor,goal,"maps") and actor.X==50 and steps==5)
		id,steps,limit,actor.X=2,0,100,0
		local ok,why=env.moveNavigationWaypoint(actor,goal,"maps")
		assert(not ok and why==env.WF_NONE and steps==3)
	end)

	test("cross-map NPC transport waits for a stable destination and settled position", function()
		local actor, stage, arrival = p(1,1), p(1,1), p(55,1)
		local mode, ticks, selected, started, option
		local env = loadProject({
			CWaypoint=p, pcall=pcall, PT_NPC=4, WF_NONE=0,
			distance=function(a,b) return math.abs(a.X-b.X) end,
			isInGame=function() return not started or ticks~=1 end,
			getZoneId=function() return 1002 end,
			RoMCode=function() end,
			RoMScript=function(q)
				if q=="GetNumSpeakOption()" then return 1 end
				if q=="GetSpeakOption(1)" then return option end
				assert(q=="GetCurrentWorldMapID()")
				if not started then return 2 end
				if mode=="missing" then return 0 end
				if mode=="wrong" then return 99 end
				if ticks==0 then return nil,"timeout" end
				if ticks==2 then return 0 end
				if ticks==3 then return -1 end
				if ticks==4 then return 99 end
				return 10000
			end,
			ChoiceOptionByName=function(value)
				assert(value==option)
				selected=selected+1
				started=true
				return true
			end,
			yrest=function()
				ticks=ticks+1
				if ticks==7 and mode~="position" then actor.X=arrival.X end
			end,
		}, "navigation_routes.lua")
		function actor:updateXYZ() end
		function actor:checkAddress() end
		function actor:getMovement() return ticks==7 and 1 or 0 end
		function actor:findNearestNameOrId(id) return {X=1,Id=id} end
		function actor:target_NPC(id) return id==110755 end
		local name="varanas-gates-to-class"
		local original="Please transport me to the Class Hall"
		env.loadNavigationCatalog=function()
			return {portals={[name]={from=2,to=10000,staging=stage,arrival=arrival,npc={id=110755,option=original}}}}
		end
		local function run(case,dialog)
			actor.X,mode,ticks,selected,started,option=1,case,0,0,false,dialog or original
			local ok,reason=env.moveNavigationPortal(actor,"maps",name)
			assert(selected==(case=="other" and 0 or 1))
			return ok,reason
		end
		assert(run("normal") and ticks>=9)
		assert(run("normal","I want transport to Varanas Class Hall"))
		for case,expected in pairs({other="portal_option_unavailable",wrong="wrong_portal_destination_map",
			missing="portal_transition_timeout",position="unexpected_portal_arrival"}) do
			local ok,reason=run(case,case=="other" and "I want transport to Lower City East of Varanas" or original)
			assert(not ok and reason==expected)
		end
	end)

	test("a trigger portal tolerates loading, an invalid map ID and a refreshed player address", function()
		local actor,stage,arrival=p(0,0),p(0,0),p(50,50)
		local loading,ticks,triggered,refreshed=false,0,false,false
		local env=loadProject({
			pcall=pcall,debug=debug,WF_NONE=0,WF_TARGET=1,WF_STUCK=3,CWaypoint=p,
			isInGame=function() return not loading end,
			releaseKeys=function() end,
			distance=function(a,b,c,d)
				if type(a)=="number" then return math.abs(a-c) end
				return math.abs(a.X-b.X)
			end,
			RoMScript=function()
				if not triggered then return 1 end
				assert(not loading)
				return ticks==2 and 0 or 301
			end,
			yrest=function()
				if triggered then
					ticks=ticks+1
					loading=ticks<2
				end
			end,
		}, "navigation_routes.lua")
		env.loadNavigationCatalog=function()
			return {
				portals={enter={from=1,to=301,staging=stage,trigger=p(7,0),arrival=arrival}},
				selectMap=function() return {route=function() return {stage} end} end,
			}
		end
		function actor:updateXYZ() if refreshed then self.X,self.Z=arrival.X,arrival.Z end end
		function actor:checkAddress() refreshed=true end
		function actor:getMovement() return 0 end
		function actor:moveTo(wp,_,_,_,_,guard)
			assert(guard())
			if wp.X==stage.X then return true,0 end
			assert(wp.X==7 and not triggered)
			triggered,loading=true,true
			assert(not guard())
			return false,env.WF_TARGET
		end
		assert(env.moveNavigationPortal(actor,"maps","enter"))
		assert(refreshed and ticks==4 and actor.X==arrival.X)
	end)

	test("same-map NPC transport requires the selected option and a settled arrival", function()
		local stage, arrival = p(1, 1), p(101, 1)
		local option, destination, waits = "Transport to the district", arrival, 0
		local actor = p(1, 1)
		function actor:updateXYZ() end
		function actor:checkAddress() end
		function actor:getMovement() return 0 end
		function actor:findNearestNameOrId(id, _, filter)
			local npc = {X=1,Y=0,Z=1,Id=id,Type=4}
			return filter(nil,npc) and npc
		end
		function actor:target_NPC(id) return id == 5 end
		local env = loadProject({
			CWaypoint = function(x, z, y) return p(x,z,y) end,
			distance = function(a, b) return math.sqrt((a.X-b.X)^2+(a.Y-b.Y)^2+(a.Z-b.Z)^2) end,
			pcall = pcall,
			PT_NPC = 4,
			isInGame = function() return true end,
			RoMCode = function() end,
			RoMScript = function(query)
				if query == "GetCurrentWorldMapID()" then
					if waits == 1 then return nil, "RoMScript timed out" end
					return 10000
				end
				if query == "GetNumSpeakOption()" then return 1 end
				return option
			end,
			ChoiceOptionByName = function() return true end,
			yrest = function()
				waits = waits + 1
				if waits == 3 and destination then actor.X = destination.X end
			end,
		}, "navigation_routes.lua")
		env.loadNavigationCatalog = function()
			return {portals={district={from=10000,to=10000,staging=stage,arrival=arrival,
				npc={id=5,option="Transport to the district"}}}}
		end
		assert(env.moveNavigationPortal(actor,"maps","district") and waits > 3)
		actor.X, option = stage.X, "Transport to a different district"
		local ok, reason = env.moveNavigationPortal(actor,"maps","district")
		assert(not ok and reason == "portal_option_unavailable")
		waits, option, destination = 0, "Transport to the district", nil
		ok, reason = env.moveNavigationPortal(actor,"maps","district")
		assert(not ok and reason == "portal_transition_timeout")
	end)

	test("a ground leg uses its named floor to recover a close stop", function()
		local files = {
			["atlas/manifest.lua"] = {tiles={},seams={},areas={street={tile="96-96",mesh="street.lua",landings={}}}},
			["atlas/street.lua"] = mesh,
		}
		local env = loadProject({
			dofile = function(path) return assert(files[path]) end,
			setmetatable = setmetatable,
			distance = function(a, b) return math.sqrt((a.X-b.X)^2+(a.Y-b.Y)^2+(a.Z-b.Z)^2) end,
		}, "navigation.lua", "navigation_routes.lua")
		local atlas = env.loadNavigationAtlas("atlas")
		local route = assert(atlas:route(p(1,9),p(5,9)))
		assert(route[1].groundSurface == "street")
		assert(atlas:canFinishGroundLeg(p(8,9),route[1]))
		assert(not atlas:canFinishGroundLeg(p(5,9,5),route[1]))
	end)

	test("a stair flight retains continuous running at the next surface handoff", function()
		local foot, top = p(0,2), p(10,2,5)
		foot.continuous, foot.walking = true, false
		top.continuous, top.walking, top.arrivalRange = true, false, 3.6
		local faces = {{1,2,3},{2,4,3}}
		local files = {
			["atlas/manifest.lua"] = {tiles={},seams={},areas={
				stairs={tile="96-96",mesh="stairs.lua",centerline="stations.lua",
					landings={{tile="landing",entry=top,exit=top}}},
				landing={tile="96-96",mesh="landing.lua",landings={}},
			}},
			["atlas/stairs.lua"] = {vertices={p(0,0),p(10,0,5),p(0,4),p(10,4,5)},triangles=faces},
			["atlas/landing.lua"] = {vertices={p(10,0,5),p(20,0,5),p(10,4,5),p(20,4,5)},triangles=faces},
			["atlas/stations.lua"] = {foot,top},
		}
		local env = loadProject({
			dofile = function(path) return assert(files[path]) end,
			setmetatable = setmetatable,
			distance = function(a, b) return math.sqrt((a.X-b.X)^2+(a.Y-b.Y)^2+(a.Z-b.Z)^2) end,
		}, "navigation.lua", "navigation_routes.lua")
		local atlas = env.loadNavigationAtlas("atlas")
		local route = assert(atlas:route(foot,p(19,2,5)))
		assert(route[1].waterfallDestination == "landing" and route[1].waterfallContinuous)
		assert(route[1].waterfallWalking == false and route[1].waterfallArrivalRange == 3.6)
	end)
end
