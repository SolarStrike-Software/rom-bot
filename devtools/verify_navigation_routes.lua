-- Uses the prepared full bake and a movement stub to exercise the ordinary hook.
dofile("navigation.lua")
dofile("navigation_routes.lua")

local function p(x, y, z)
	return {X = x, Y = y, Z = z}
end

function distance(a, b)
	return math.sqrt((a.X - b.X)^2 + (a.Y - b.Y)^2 + (a.Z - b.Z)^2)
end

local directory = assert(arg[1], "Usage: lua devtools/verify_navigation_routes.lua <data directory>")
local atlas = loadNavigationAtlas(directory)
local south = p(-391.438, .737, -6245.151)
local north = p(-398.622, 1.191, -6233.845)
local outside = p(492.986, 23.106, -8160.800)
local inside = p(451.441, 25.409, -8164.530)
local function check(start, goal, handoff)
	local route = assert(atlas:route(start, goal))
	assert(#route >= 2 and route[#route].X == goal.X and route[#route].Z == goal.Z)
	for _, step in ipairs(route) do
		if handoff(step) then return #route end
	end
	error("Expected a tile or doorway waypoint")
end
local function seam(step) return step.Z == -6240 and math.abs(step.X - south.X) < 12 end
local function door(step) return math.abs(step.X - 483.61969) < .01 and math.abs(step.Z + 8161.567871) < .01 end
print("Automatic seam:", check(south, north, seam), check(north, south, seam))
print("Automatic doorway:", check(outside, inside, door), check(inside, outside, door))
local far = p(-485.959625, 16.758146, -6107.639648)
local three = assert(atlas:route(south, far))
local crossedZ, crossedX = false, false
for _, step in ipairs(three) do
	crossedZ = crossedZ or step.Z == -6240
	crossedX = crossedX or step.X == -480
end
assert(crossedZ and crossedX and three[#three].X == far.X)
print("Three-tile route:", #three)

WF_NONE, WF_STUCK = 0, 4
function CWaypoint(x, z, y) return p(x, y, z) end
function yrest() end
function releaseKeys() end
function printf(...) print(string.format(...)) end
local actor = {X = outside.X, Y = outside.Y, Z = outside.Z, calls = 0}
function actor:updateXYZ() end
function actor:moveTo(step, _, keepMoving, _, tolerance)
	self.calls = self.calls + 1
	if self.calls == 1 then assert(door(step)) end
	assert(step.Type == 4 and not keepMoving and tolerance == 1.5)
	assert(step.Action == nil)
	self.X, self.Y, self.Z = step.X, step.Y, step.Z
	return true, WF_NONE
end
inside.Type, inside.Action = 4, "original route action"
assert(moveNavigationWaypoint(actor, inside, directory))
assert(actor.calls >= 2 and actor.X == inside.X and actor.Z == inside.Z)
assert(inside.Action == "original route action")
local unchanged = {moveTo = function(_, waypoint, _, keepMoving)
	assert(waypoint == inside and keepMoving)
	return true, WF_NONE
end}
assert(moveNavigationWaypoint(unchanged, inside))
print("Ordinary waypoint hook and legacy fallback passed")

assert(not getProfileNavigationData({NAVIGATION_DATA=directory}))
assert(not getProfileNavigationData({NAVIGATION_DATA=directory, NAVIGATION_ENABLED=false}))
assert(getProfileNavigationData({NAVIGATION_DATA=directory, NAVIGATION_ENABLED=true}) == directory)
local wanderer = {X=outside.X,Y=outside.Y,Z=outside.Z,calls=0}
function wanderer:updateXYZ() end
function wanderer:moveTo(step)
	self.calls = self.calls + 1
	self.X,self.Y,self.Z = step.X,step.Y,step.Z
	return true, WF_NONE
end
local wanderGoal = {X=500,Z=-8160.8}
local wander = {OrigX=outside.X,OrigZ=outside.Z,Radius=60}
assert(moveNavigationWaypoint(wanderer,wanderGoal,directory,nil,wander))
assert(wanderer.calls > 0 and wanderer.X == wanderGoal.X)
local walked = wanderer.calls
local badWanderGoal = {X=999999,Z=999999}
assert(moveNavigationWaypoint(wanderer,badWanderGoal,directory,nil,wander))
assert(wanderer.calls > walked and math.abs(wanderer.X-wander.OrigX) <= 30 and math.abs(wanderer.Z-wander.OrigZ) <= 30)
print("Profile opt-in gates the atlas and wander replaces an unreachable sample with a reachable goal")

-- This side of the retained Logar terrain edge remains unmapped after the detailed bake.
local offMesh = p(-227,16.04513107935,-6682)
local recoveryBounds = {OrigX=offMesh.X,OrigZ=offMesh.Z,Radius=300}
local _, noFloor = atlas:route(offMesh, offMesh)
assert(noFloor == "unmapped_endpoint", "Expected an off-mesh recovery fixture")
local recovery = assert(atlas:route(offMesh, wanderGoal, recoveryBounds))
assert(#recovery == 1 and distance(offMesh,recovery[1]) <= 8 and math.abs(offMesh.Y-recovery[1].Y) <= 1)
assert(atlas:route(recovery[1], recovery[1]))
local wrongHeight = p(offMesh.X,offMesh.Y+10,offMesh.Z)
local _, noRecovery = atlas:route(wrongHeight, wanderGoal, recoveryBounds)
assert(noRecovery == "unmapped_wander_start")
print("Wander recovers an off-mesh start and rejects a different floor")

local originalAtlasLoader = loadNavigationAtlas
local gapQueries = 0
function loadNavigationAtlas()
	return {route = function()
		gapQueries = gapQueries + 1
		return nil, "unmapped_wander_start"
	end}
end
local beforeGap = wanderer.calls
assert(moveNavigationWaypoint(wanderer,wanderGoal,"mock unmapped wander",nil,wander))
assert(wanderer.calls == beforeGap + 1 and gapQueries == 1)
loadNavigationAtlas = originalAtlasLoader
print("Wander tries direct movement when it cannot locate its start")

local loadAtlas = loadNavigationAtlas
local hotkeyHook = assert(loadstring("return function() end", "@test/lib.lua"))()
local polledDuringPlan
function loadNavigationAtlas()
	return {route = function()
		local hook, mask, count = debug.gethook()
		polledDuringPlan = hook == hotkeyHook and mask == "" and count == 10000
		return nil, "simulated_missing_route"
	end}
end
debug.sethook(hotkeyHook, "l", 20)
assert(not moveNavigationWaypoint(wanderer,wanderGoal,"mock hotkey atlas"))
local hook, mask, count = debug.gethook()
debug.sethook()
loadNavigationAtlas = loadAtlas
assert(polledDuringPlan and hook == hotkeyHook and mask == "l" and count == 20)
print("Planning preserves MicroMacro's stop hook and restores normal polling")

WF_COMBAT = 5
local goal = p(478, 23.555, -8162)
local function replay(label, stopped, failure, retryFails, expectedSuccess, expectedCalls, expectedReason)
	local walker = {X = outside.X, Y = outside.Y, Z = outside.Z, calls = 0}
	function walker:updateXYZ() end
	function walker:moveNavigationHandoff() return false, WF_STUCK end
	function walker:moveTo(step)
		self.calls = self.calls + 1
		if self.calls == 1 then
			assert(step.X == 480)
			self.X, self.Y, self.Z = stopped.X, stopped.Y, stopped.Z
			return false, failure
		end
		assert(step.X == goal.X and step.Z == goal.Z, "Retry should start on the receiving tile")
		if retryFails then return false, WF_STUCK end
		self.X, self.Y, self.Z = step.X, step.Y, step.Z
		return true, WF_NONE
	end
	local success, reason = moveNavigationWaypoint(walker, goal, directory)
	assert(success == expectedSuccess and reason == expectedReason and walker.calls == expectedCalls, label)
	print(label)
end

local landed = p(477.466, 23.567, -8162.147)
replay("Replans from the settled position", landed, WF_STUCK, false, true, 2, WF_NONE)
replay("Falls back after the single retry fails", landed, WF_STUCK, true, false, 2, WF_STUCK)
replay("Uses direct movement if the stopped position is off mesh", p(477.466, 30, -8162.147), WF_STUCK,
	false, true, 2, WF_NONE)
replay("Combat interruption skips the replan", landed, WF_COMBAT, false, false, 1, WF_COMBAT)

local treeLanding = p(195.236893, 22.090126, -6527.055664)
local treeTurn = p(192, 22.088846, -6528)
local treeNext = p(228, 20.348735, -6528)
assert(atlas:canContinueAcrossSeam(treeLanding, treeTurn, treeNext))
assert(not atlas:canContinueAcrossSeam(treeLanding, treeTurn, nil))
assert(not atlas:canContinueAcrossSeam(p(200, 22, -6527), treeTurn, treeNext))
print("Bounded same-tile overshoot continues only to a clear next step")
local outdoorSeam = {X=-126, Y=20.80730431875, Z=-6720, seamDestination="95-82"}
local outdoorNext = p(0, 23.63809013365, -6650)
assert(atlas:canContinueAcrossSeam(p(-122.305695, 20.871254, -6718.189941), outdoorSeam, outdoorNext))
assert(not atlas:canContinueAcrossSeam(p(-120, 20.871254, -6718.189941), outdoorSeam, outdoorNext))
print("Outdoor seam accepts the recorded coast into the receiving tile")
local treeGoal = p(253.333333333333, 15.4376736535, -6554.666666666667)
assert(atlas:canFinishGroundLeg(p(251.755, 15.964, -6550.521), treeGoal))
assert(not atlas:canFinishGroundLeg(treeLanding, treeGoal))
local sharedBoundary = p(-530, 19.31665738425, -5280)
local southLanding = p(-531.398865, 19.487968, -5283.377441)
assert(atlas:canFinishGroundLeg(southLanding, sharedBoundary))
assert(not atlas:canFinishGroundLeg(southLanding, p(-530, 19.31665738425, -5279.5)))
assert(not atlas:canFinishGroundLeg(southLanding, p(-530, 21, -5280)))
print("Final ground correction requires a nearby clear leg")

local slopeStop = p(477.014862, 42.028492, -5268.763184)
local slopeGoal = p(328, 39.031, -5272)
local slopeRoute = assert(atlas:route(slopeStop, slopeGoal))
assert(#slopeRoute == 2 and atlas:canFinishGroundLeg(slopeStop, slopeRoute[1]))
assert(not atlas:canContinueAcrossSeam(slopeStop, slopeRoute[1], slopeRoute[2]))
local slopeWalker = p(slopeStop.X, slopeStop.Y, slopeStop.Z)
local corrected = false
function slopeWalker:updateXYZ() end
function slopeWalker:moveTo(step)
	if step.X == slopeRoute[1].X then return true, WF_NONE end
	assert(corrected and step.X == slopeGoal.X)
	self.X, self.Y, self.Z = step.X, step.Y, step.Z
	return true, WF_NONE
end
function slopeWalker:moveNavigationHandoff(step, _, checkLeg)
	assert(step.X == slopeRoute[1].X and step.Z == slopeRoute[1].Z and checkLeg(self))
	self.X, self.Y, self.Z = step.X, step.Y, step.Z
	local _, arrived = checkLeg(self)
	assert(arrived)
	corrected = true
	return true, WF_NONE
end
assert(moveNavigationWaypoint(slopeWalker, slopeGoal, directory) and slopeWalker.X == slopeGoal.X)
print("A short intermediate ground turn corrects the recorded bounce before continuing")

local raisedTurn = p(-607.924, 27.170063, -5768.014)
local nextRoad = p(-530, 19.317, -5280)
local raisedWaypoint = p(-608, 25.3709809621, -5768)
assert(atlas:route(raisedTurn, nextRoad))
assert(distance(raisedTurn, raisedWaypoint) > 1.5 and atlas:canFinishGroundLeg(raisedTurn, raisedWaypoint))
-- Reproduce the recorded interruption even when added terrain changes the route's first turn.
local raisedRoute = assert(atlas:route(raisedWaypoint, nextRoad))
table.insert(raisedRoute, 1, raisedWaypoint)
function loadNavigationAtlas()
	return setmetatable({route = function() return raisedRoute end}, {__index = atlas})
end
local raisedAligned = false
function raisedTurn:updateXYZ() end
function raisedTurn:moveTo(step)
	if step.X == raisedWaypoint.X and step.Z == raisedWaypoint.Z then return false, WF_STUCK end
	self.X, self.Y, self.Z = step.X, step.Y, step.Z
	return true, WF_NONE
end
function raisedTurn:moveNavigationHandoff(step, _, checkLeg)
	local clear, arrived = checkLeg(self)
	assert(step == raisedWaypoint and clear and arrived)
	raisedAligned = true
	return true, WF_NONE
end
assert(moveNavigationWaypoint(raisedTurn, nextRoad, "mock raised turn replay") and raisedTurn.Z == nextRoad.Z and raisedAligned)
loadNavigationAtlas = originalAtlasLoader
print("The raised intermediate stop advances after its horizontal alignment is verified")

local logarStop = p(-191.396530, 13.603128, -6443.855957)
local logarGoal = p(-190.0233, 13.439068, -6441.841797)
local logarWalker = p(logarStop.X, logarStop.Y, logarStop.Z)
assert(#assert(atlas:route(logarStop, logarGoal)) == 1 and distance(logarStop, logarGoal) > 2)
function logarWalker:updateXYZ() end
function logarWalker:moveTo() return true, WF_NONE end
function logarWalker:moveNavigationHandoff(step, _, checkLeg)
	assert(checkLeg(self))
	self.X, self.Y, self.Z = step.X, step.Y, step.Z
	return true, WF_NONE
end
assert(moveNavigationWaypoint(logarWalker, logarGoal, directory) and logarWalker.X == logarGoal.X)
print("The recorded final coast triggers a short correction inside the two-unit stop limit")

local northRoadStop = p(-648.004395, -33.297508, -3377.250977)
local northRoadGoal = p(-646, -33.789431, -3376.8)
local fenceStop = p(-1288.033081, 36.317291, -6076.005371)
local fenceGoal = p(-1286.444, 36.789, -6077.111)
local logarEdgeStop = p(-247.899200, 10.894377, -6241.376953)
local logarEdgeGoal = p(-251, 10.562389793375, -6241.4)
assert(atlas:route(northRoadStop, northRoadGoal))
assert(atlas:route(fenceStop, fenceGoal))
assert(atlas:route(logarEdgeStop, logarEdgeGoal))
assert(not atlas:route(p(northRoadStop.X, northRoadStop.Y + 3, northRoadStop.Z), northRoadGoal))
local retainedEdge = p(-224.05,offMesh.Y,offMesh.Z)
local retainedGround = p(-223.5,offMesh.Y,offMesh.Z)
assert(atlas:route(retainedEdge, retainedGround))
assert(not atlas:route(retainedGround, retainedEdge))
assert(not atlas:route(p(-224.2,offMesh.Y,offMesh.Z), retainedGround))
assert(not atlas:route(p(retainedEdge.X,retainedEdge.Y + 3,retainedEdge.Z), retainedGround))
print("Outdoor stops route and the retained edge rejects off-mesh targets and another floor")

local treeStart = p(173.371460, 21.981949, -6549.360352)
local treeRoute = assert(atlas:route(treeStart, treeGoal))
assert(#treeRoute > 1)
local firstTreeX = treeRoute[1].X
treeRoute[1].X = firstTreeX + 100
assert(assert(atlas:route(treeStart, treeGoal))[1].X == firstTreeX)
treeRoute[1].X = firstTreeX
WF_TARGET, WPT_RUN = 1, 2
treeGoal.Address, treeGoal.HP = 42, 100
function treeGoal:isAlive() return not self.dead end
function treeGoal:updateHP() end
function treeGoal:updateXYZ() end
local combatant = p(treeStart.X, treeStart.Y, treeStart.Z)
combatant.TargetPtr, combatant.calls = treeGoal.Address, 0
function combatant:updateTargetPtr() end
function combatant:updateXYZ() end
function combatant:moveTo(step, ignoreTargets, _, range, tolerance, stillTargeted)
	self.calls = self.calls + 1
	assert(ignoreTargets and step.Type == WPT_RUN and tolerance == 1.5 and stillTargeted())
	assert(distance(step, treeRoute[self.calls]) < .001)
	assert(not range)
	self.X, self.Y, self.Z = step.X, step.Y, step.Z
	return true, WF_NONE
end
assert(moveNavigationWaypoint(combatant, treeGoal, directory, 50))
assert(combatant.calls == #treeRoute - 1 and distance(combatant, treeGoal) < 50)
treeGoal.dead, treeGoal.HP = true, 2
local reachedDead, deadReason = moveNavigationWaypoint(combatant, treeGoal, directory, 50)
assert(not reachedDead and deadReason == WF_TARGET and combatant.calls == #treeRoute - 1)
treeGoal.dead, treeGoal.HP = false, 100
combatant.TargetPtr = 0
local arrived, failure = moveNavigationWaypoint(combatant, treeGoal, directory, 50)
assert(not arrived and failure == WF_TARGET and combatant.calls == #treeRoute - 1)
print("Combat approach takes the tree detour before stopping in range and abandons a lost target")

-- The all-maps expansion used to put walkable ground through both wooden
-- fences beside the road out of Logar. Check where each leg crosses the rail.
do
	local road = p(-180, 15, -6686)
	local east, west = p(-90, 20.2, -6686), p(-272, 18.29, -6686)
	local function checkFence(a, b, x, low, high)
		local route = assert(atlas:route(a, b))
		assert(distance(route[#route], b) < 1)
		for _, step in ipairs(route) do
			if (a.X < x) ~= (step.X < x) then
				local z = a.Z + (step.Z - a.Z) * (x - a.X) / (step.X - a.X)
				assert(z < low or z > high, "Route crosses a Logar fence at Z=" .. z)
			end
			a = step
		end
		return route
	end
	local detour = checkFence(road, east, -150, -6721, -6659)
	checkFence(east, road, -150, -6721, -6659)
	checkFence(road, west, -235, -6706, -6676)
	checkFence(west, road, -235, -6706, -6676)
	assert(#assert(atlas:route(road, {X=-180, Z=-6620})) == 1)

	local fighter = p(road.X, road.Y, road.Z)
	fighter.TargetPtr, east.Address, east.HP = 42, 42, 100
	function fighter:updateXYZ() end
	function fighter:updateTargetPtr() end
	function east:updateXYZ() end
	function east:updateHP() end
	function east:isAlive() return true end
	local legs = 0
	function fighter:moveTo(step, ignoreTargets, _, range)
		legs = legs + 1
		assert(ignoreTargets and distance(step, detour[legs]) < 0.001)
		assert(not range or legs == #detour)
		self.X, self.Y, self.Z = step.X, step.Y, step.Z
		return true, WF_NONE
	end
	function fighter:moveNavigationHandoff(landing, _, checkLeg)
		assert(checkLeg(self))
		self.X, self.Y, self.Z = landing.X, landing.Y, landing.Z
		local clear, continued = checkLeg(self)
		assert(clear and continued)
		return true, WF_NONE
	end
	assert(moveNavigationWaypoint(fighter, east, directory, 45))
	assert(legs >= #detour - 1 and fighter.X > -150)
	print("Logar fence detours work in both directions, in combat and along the open road")
end

local previousStation = {X=0,Y=0,Z=0,waterfallSurface="waterfallApproach",waterfallWalking=true}
local bendTarget = {X=2,Y=0,Z=0,waterfallSurface="waterfallApproach",waterfallWalking=true}
local bendWalker = p(0, 0, -1)
local bendCalls, alignments, plans = 0, 0, 0
function bendWalker:updateXYZ() end
function bendWalker:withNavigationGait(follow)
	return follow(function() return true end)
end
function bendWalker:moveNavigationHandoff(point, _, check)
	bendCalls = bendCalls + 1
	if bendCalls == 2 then
		assert(point == bendTarget)
		self.X = .9
		return false, WF_STUCK
	end
	if bendCalls == 3 then assert(point == previousStation) end
	assert(check(self))
	self.X, self.Y, self.Z = point.X, point.Y, point.Z
	assert(check(self))
	return true, WF_NONE
end
function loadNavigationAtlas()
	return {
		route = function()
			plans = plans + 1
			return {previousStation, bendTarget}
		end,
		waterfallLeg = function(_, _, point, nextPoint, alignmentRange)
			if alignmentRange then
				assert(point == previousStation and nextPoint == bendTarget and alignmentRange == .65)
				alignments = alignments + 1
			end
			return true, true
		end,
	}
end
assert(moveNavigationWaypoint(bendWalker, bendTarget, "mock waterfall alignment"))
loadNavigationAtlas = loadAtlas
assert(bendCalls == 4 and alignments == 2 and plans == 1 and bendWalker.X == bendTarget.X)
print("A blocked waterfall bend realigns once before spending the ordinary replan")

local manifest = dofile(directory .. "/manifest.lua")
if manifest.waterfall then
	local ground = p(1031.343, -58.275, -5124.894)
	local shelf = p(1046.489, -65.598, -5137.568)
	local priorStop = p(1043.166, -65.595, -5136.132)
	for _, test in ipairs({{ground, shelf, "waterfall"}, {shelf, ground, "98-85"}}) do
		local route = assert(atlas:route(test[1], test[2]))
		assert(#route == 2 and route[1].waterfallDestination == test[3])
		assert(route[2].X == test[2].X and route[2].Z == test[2].Z)
		if test[3] == "waterfall" then
			assert(atlas:canContinueAcrossSeam(priorStop, route[1], route[2]))
			local stopped = p(1042.792, -65.740, -5132.866)
			local walkable, arrived = atlas:waterfallLeg(stopped, route[1], route[2])
			assert(walkable and not arrived, "Prior ordinary stop can approach the transfer")
			walkable, arrived = atlas:waterfallLeg(priorStop, route[1], route[2])
			assert(walkable and arrived, "Receiving-side landing can continue")
			local downhillLanding = p(1043.332, -65.605, -5136.746)
			walkable, arrived = atlas:waterfallLeg(downhillLanding, route[1], route[2])
			assert(walkable and arrived, "Downhill landing has a clear continuation")
			local wideLanding = p(1043.188, -65.610, -5137.041)
			walkable, arrived = atlas:waterfallLeg(wideLanding, route[1], route[2])
			assert(walkable and arrived, "Recorded dry coast just beyond three units can continue")
		end
		local walker = {X=test[1].X, Y=test[1].Y, Z=test[1].Z, calls=0}
		function walker:updateXYZ() end
		function walker:moveTo(step)
			self.calls = self.calls + 1
			self.X, self.Y, self.Z = step.X, step.Y, step.Z
			return true, WF_NONE
		end
		function walker:moveNavigationHandoff(step, _, checkLeg)
			assert(checkLeg(self))
			self:moveTo(step)
			local _, arrived = checkLeg(self)
			assert(arrived)
			return true, WF_NONE
		end
		assert(moveNavigationWaypoint(walker, test[2], directory))
		assert(walker.calls == #route and walker.X == test[2].X and walker.Z == test[2].Z)
		print("Full atlas waterfall transfer to " .. test[3])
	end
end

if manifest.moongorge then
	local outsideCave = p(1029.415, -64.018, -5166.533)
	local lowerCave = p(1258.697144, -160.587860, -5264.409668)
	assert(check(outsideCave, lowerCave, function(step) return step.waterfallDestination == "moongorge" end) >= 60)
	assert(check(lowerCave, outsideCave, function(step)
		return step.waterfallSurface == "moongorge" and step.waterfallDestination == "98-85"
	end) >= 60)
	assert(not atlas:route(lowerCave, p(lowerCave.X, -290.075, lowerCave.Z)))
	print("Outdoor cave approaches route both ways without switching to the terrain below")
end

local quarry = manifest.areas and manifest.areas["hidden-valley-mines"]
if quarry and quarry.preferOnOverlap then
	local overlap = p(-1264.9142, 229.9348, -10025.7383)
	local function groundDetour(step)
		return step.waterfallSurface == "hidden-valley-mines" and
			step.X > -1338 and step.X < -1328 and step.Z <= -10023
	end
	check(overlap, quarry.entry, groundDetour)
	check(quarry.entry, overlap, groundDetour)
	print("The shared quarry floor keeps the measured ground-level detour")
end

local deadTree = manifest.areas and manifest.areas["dead-tree"]
if deadTree then
	local east = p(-3958.7776, 14.2294, -5949.9766)
	local west = p(-3982.2873, 15.3746, -5950.0381)
	local drift = p(-3967.2004, 14.0105, -5951.0366)
	local function crossesRise(step) return step.waterfallSurface == "dead-tree" and step.waterfallContinuous end
	check(east, west, crossesRise)
	check(west, east, crossesRise)
	check(drift, west, crossesRise)
	print("The Dead Tree rise keeps a continuous handoff from both sides and the recorded drift")
	if deadTree.centerline == "areas/dead-tree-extended-stations.lua" then
		local branch = p(-4662.1367, 12.1601, -5879.1162)
		assert(check(deadTree.entry, branch, crossesRise) >= 333)
		assert(check(branch, deadTree.entry, crossesRise) >= 333)
		assert(not atlas:route(branch, p(-4965, -45.836, -5879)))
		print("The Dead Tree side passage connects both ways and keeps the lower floor separate")
	end
end
