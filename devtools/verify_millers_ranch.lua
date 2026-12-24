-- Exercise runtime zone selection and the measured connection to the dry field.
dofile("navigation.lua")
dofile("navigation_routes.lua")

function distance(a,b)
	return math.sqrt((a.X-b.X)^2+(a.Y-b.Y)^2+(a.Z-b.Z)^2)
end

local catalog = loadNavigationCatalog(assert(arg[1], "Expected a staged catalog"))
local ranch = assert(catalog:selectMap(-1,304))
local arrival = {X=4033.2,Y=-.0037,Z=3450.8}
local field = {X=4197.5,Y=-.00315,Z=3357.5}
local npc = {X=4018.1318,Y=-.0037,Z=3433.1643}
for _, target in ipairs({field,npc}) do
	assert(ranch:route(arrival,target))
	assert(ranch:route(target,arrival))
end
assert(not ranch:route(arrival,{X=arrival.X,Y=-80,Z=arrival.Z}))
assert(not catalog:selectMap(-1,305))
assert(not catalog:selectMap(999,304))
print("Verified the ranch arrival, dry field, and Pykesile approach in both directions")
