-- lua devtools/navmesh-builder/verify_residence.lua <all-maps or --geometry-map 400 directory>
dofile("navigation.lua")
dofile("navigation_routes.lua")

function distance(a, b)
	return math.sqrt((a.X-b.X)^2 + (a.Y-b.Y)^2 + (a.Z-b.Z)^2)
end

local directory = assert(arg[1], "Expected generated atlas directory")
local catalog = loadNavigationCatalog(directory)
local path = assert(catalog.maps[400].residence)
local layouts = dofile(directory .. "/" .. path .. "/layouts.lua")
local origin = {X=0,Y=0,Z=0}

local function checkLeg(floor, start, goal)
	local route = assert(floor:route(start,goal))
	assert(#route > 0 and distance(route[#route],goal) < .01)
	local previous = start
	for _,step in ipairs(route) do
		assert(findPreparedNavigationPath(floor.polys,previous,step,true), "Route left the connected floor")
		previous = step
	end
end

local function checkFloor(floor)
	-- Start at the model origin and find a distant point on the same floor.
	-- Also exercise the biggest separate room or storey on this layout.
	local root, start = floor:surfaceAt(origin,0)
	assert(root and start, "Missing house entrance candidate")
	local groups = {}
	for i,poly in ipairs(floor.polys) do
		local id = floor.roots[i]
		local point = {X=poly[4],Y=poly[5],Z=poly[6]}
		local group = groups[id] or {a=id==root and start or point, count=0, span=0}
		groups[id] = group
		group.count = group.count+1
		local length = distance(group.a,point)
		if length > group.span then group.span, group.b = length, point end
	end
	local other
	for id,group in pairs(groups) do
		if id ~= root and (not other or other.count < group.count) then other = group end
	end
	assert(other and other.span > 20 and groups[root].span > 30)
	for _,group in ipairs({groups[root],other}) do
		checkLeg(floor,group.a,group.b)
		checkLeg(floor,group.b,group.a)
	end
	assert(not floor:route(start,other.a), "Crossed a disconnected house surface")
	assert(not floor:route(start,{X=start.X,Y=start.Y+1000,Z=start.Z}))
	assert(not floor:route(start,{X=10000,Y=start.Y,Z=10000}))
end

local count, collision, rendered = 0, 0, 0
for style,layout in pairs(layouts) do
	local floor, _, id = catalog:selectMap(400,nil,style)
	assert(floor and id == 400 and #floor.polys == layout.faces)
	local same, _, zone = catalog:selectMap(-1,400,layout.icon)
	assert(same == floor and zone == "zone:400")
	assert(catalog:selectMap(400,nil,layout.key) == floor)
	assert(not catalog:selectMap(400) and not catalog:selectMap(-1,400,"unknown"))
	checkFloor(floor)
	count = count+1
	if layout.source == "collision" then collision = collision+1 end
	if layout.source == "render" then rendered = rendered+1 end
	print("Residence",style,layout.source,layout.faces,"faces")
end
assert(count == 7 and collision == 5 and rendered == 2)
print("Verified 7 Residence layouts, 28 route legs, separated floors and unsupported targets")
