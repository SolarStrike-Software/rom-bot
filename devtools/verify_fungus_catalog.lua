-- Verify the measured approach, interior route and map-qualified portal data.
dofile("navigation.lua")
dofile("navigation_routes.lua")

function distance(a, b)
	return math.sqrt((a.X-b.X)^2 + (a.Y-b.Y)^2 + (a.Z-b.Z)^2)
end

local directory = assert(arg[1], "Expected the directory containing catalog.lua")
local catalog = loadNavigationCatalog(directory)
local enter = assert(catalog.portals["fungus-enter"])
local leave = assert(catalog.portals["fungus-exit"])
assert(enter.from == leave.to and enter.to == leave.from)
local outdoor = assert(catalog:selectMap(enter.from))
assert(outdoor == catalog:selectMap(2))
local interior = assert(catalog:selectMap(enter.to))

local start = leave.arrival
local route = assert(outdoor:route(start, enter.staging))
assert(#route > 100 and distance(route[#route], enter.staging) < .001)
assert(outdoor:route(enter.staging, start))
local foundApproach
for _, step in ipairs(route) do
	foundApproach = foundApproach or step.waterfallDestination == "fungus"
end
assert(foundApproach, "Expected the measured cave approach")
assert(not interior:route(start, enter.staging))
local exitRoute = assert(interior:route(enter.arrival, leave.staging))
assert(distance(exitRoute[#exitRoute], leave.staging) < .001)
assert(interior:route(leave.staging, enter.arrival))

local short = {X=-1953.9689,Y=191.4913,Z=-7680.6240}
local resume = assert(outdoor:route(short, enter.staging))
local first, second = resume[1], resume[2]
local landing = assert(outdoor:seamLanding(short, first))
assert(outdoor:canContinueAcrossSeam(landing, first, second))
assert(not outdoor:seamLanding({X=short.X,Y=short.Y-6,Z=short.Z}, first))
print("Verified the outdoor and interior routes, map isolation, and receiving-tile correction")
