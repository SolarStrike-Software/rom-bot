-- Compare the active movement instructions and direct legs against a prior release.
dofile("navigation.lua")

function distance(a, b)
	return math.sqrt((a.X-b.X)^2 + (a.Y-b.Y)^2 + (a.Z-b.Z)^2)
end

local function loadAtlas(directory)
	local world = directory .. "/world/"
	local manifest = dofile(world .. "manifest.lua")
	local routes = {waterfallApproach=manifest.waterfallApproach, moongorge=manifest.moongorge}
	for name, area in pairs(manifest.areas) do
		if area.centerline then routes[name] = area end
	end
	return world, routes
end

local previous, current = ...
assert(previous and current, "Usage: lua devtools/navmesh-builder/verify_survey_routes.lua <previous> <current>")
local oldRoot, old = loadAtlas(previous)
local newRoot, new = loadAtlas(current)
local checked, direct, gained = 0, 0, 0
for name, area in pairs(old) do
	local replacement = assert(new[name], name .. " is missing")
	local before = dofile(oldRoot .. area.centerline)
	local after = dofile(newRoot .. replacement.centerline)
	local source = assert(prepareNavigationMesh(dofile(oldRoot .. area.mesh)))
	local result = assert(prepareNavigationMesh(dofile(newRoot .. replacement.mesh)))
	assert(#before == #after, name .. " station count changed")
	for i, p in ipairs(before) do
		local q = after[i]
		assert(distance(p, q) < .0001 and p.walking == q.walking and p.continuous == q.continuous
			and p.arrivalRange == q.arrivalRange, name .. " changed movement at station " .. i)
	end
	for i = 2, #before do
		for j = 0, 1 do
			local a, b = i-j, i-1+j
			local was = findPreparedNavigationPath(source, before[a], before[b], true)
			local now = findPreparedNavigationPath(result, after[a], after[b], true)
			checked = checked + 1
			if was then
				assert(now, name .. " lost direct leg " .. a .. " to " .. b)
				direct = direct + 1
			elseif now then
				gained = gained + 1
			end
		end
	end
end
assert(direct > 0)
print(("Checked %d directed legs, retained all %d direct legs, gained %d"):format(checked, direct, gained))
