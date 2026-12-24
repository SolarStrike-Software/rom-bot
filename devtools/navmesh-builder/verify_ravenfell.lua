-- Run from the repository root against a build made with --include-ravenfell.
dofile("navigation.lua")
dofile("navigation_routes.lua")

function distance(a, b)
	return math.sqrt((a.X-b.X)^2 + (a.Y-b.Y)^2 + (a.Z-b.Z)^2)
end

local directory = assert(arg[1], "Expected generated atlas directory")
local catalog = loadNavigationCatalog(directory)
local world = assert(catalog:selectMap(2))
local ravenfell = assert(catalog:selectMap(3))
assert(ravenfell ~= world)

local function crossing(a, b, axis, coordinate)
	local function test(start, target)
		local path = assert(ravenfell:route(start, target))
		local found
		for _, point in ipairs(path) do
			if point[axis] == coordinate and point.seamDestination then found = true end
		end
		assert(found, "Expected a route over the sampled tile seam")
		assert(distance(path[#path], target) < 0.01)
	end
	test(a, b)
	test(b, a)
end

-- Centroids on opposite banks of two native seams, sampled from the bake.
crossing({X=3358.66667,Y=4.42177,Z=806.66667},
	{X=3361.33333,Y=4.66544,Z=805.33333}, "X", 3360)
crossing({X=3202.66667,Y=9.13525,Z=958.66667},
	{X=3201.33333,Y=8.83247,Z=961.33333}, "Z", 960)
assert(not ravenfell:route({X=3358.66667,Y=4.42177,Z=806.66667},
	{X=3361.33333,Y=-100,Z=805.33333}))

print("Ravenfell map selection, bidirectional X/Z seams, and wrong-height rejection passed")
