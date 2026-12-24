-- Verify the added passage and keep old cave arrival heights distinct.
dofile("navigation.lua")
dofile("navigation_routes.lua")

function distance(a, b)
	return math.sqrt((a.X-b.X)^2 + (a.Y-b.Y)^2 + (a.Z-b.Z)^2)
end

local directory = assert(arg[1], "Expected the staged outdoor atlas directory")
local areas = directory .. "/areas/"
local line = dofile(areas .. "moongorge-extended-stations.lua")
local floor = assert(prepareNavigationMesh(dofile(areas .. "moongorge-extended.lua")))
for i = 2, #line do
	assert(findPreparedNavigationPath(floor,line[i-1],line[i],true), "Gap at station " .. i)
end
local atlas = loadNavigationAtlas(directory)
local ground = {X=1029.790039,Y=-63.92049,Z=-5166.655273}
local deeper = line[#line]
local outbound = assert(atlas:route(ground,deeper))
local inbound = assert(atlas:route(deeper,ground))
assert(#outbound >= #line and #inbound >= #line)
assert(distance(outbound[#outbound],deeper) < .001)
assert(atlas:route(line[60],deeper) and atlas:route(deeper,line[60]))
assert(not atlas:route(deeper,{X=deeper.X,Y=deeper.Y-80,Z=deeper.Z}))
print(("Verified %d cave stations with %d outward and %d return legs"):format(#line,#outbound,#inbound))
