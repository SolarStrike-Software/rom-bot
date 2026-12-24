-- Run from the repository root against a build made with --all-maps.
dofile("navigation.lua")
dofile("navigation_routes.lua")

function distance(a, b)
	return math.sqrt((a.X-b.X)^2 + (a.Y-b.Y)^2 + (a.Z-b.Z)^2)
end

local directory = assert(arg[1], "Expected generated atlas directory")
local catalog = loadNavigationCatalog(directory)
local releasePrefix = assert(catalog.maps[2].atlas):gsub("[^/]+$", "")
local releaseDirectory = directory .. "/" .. releasePrefix
local checked, coverage, seen = {}, {}, {}
local maps = 0
local unavailable = {[39]="missing_archive", [452]="missing_archive", [9999]="overview"}

for line in io.lines(releaseDirectory .. "candidates/maps.tsv") do
	local key, status, tileCount, path, detail = line:match("^([^\t]+)\t[^\t]*\t[^\t]*\t([^\t]+)\t(%d+)\t([^\t]*)\t(.*)$")
	local id = tonumber(key)
	if id then
		assert(not seen[id], "Duplicate report for map " .. id)
		seen[id] = true
		maps = maps + 1
		local entry = catalog.maps[id]
		coverage[status] = (coverage[status] or 0) + 1
		if path == "" then
			assert(not entry, "Unmapped ID was silently added: " .. id)
			-- Older releases reported 400 as having no displayed archive.
			assert(unavailable[id] == status or (id == 400 and status == "no_archive"),
				"Unexpected coverage loss on map " .. id .. " (" .. status .. ")")
		elseif status == "residence_candidate" then
			assert(id == 400 and entry.residence == releasePrefix .. path and tonumber(tileCount) == 0)
			dofile("devtools/navmesh-builder/verify_residence.lua")
		else
			assert(entry and (entry.atlas or entry.floor) == releasePrefix .. path, "Catalog differs from report for map " .. id)
			if status == "geometry_candidate" then
				assert(entry.atlas, "Geometry candidate is missing its atlas for map " .. id)
			end
			if checked[path] == nil then
				local atlas = assert(catalog:selectMap(id))
				checked[path] = 0
				if status ~= "verified" then
					local base = releaseDirectory .. path
					local mesh
					if entry.atlas then
						local manifest = dofile(base .. "/manifest.lua")
						local tile
						for name in pairs(manifest.tiles) do
							checked[path] = checked[path] + 1
							if not tile or name < tile then tile = name end
						end
						if status == "geometry_candidate" then
							local report = assert(detail:match("see ([^\t]+/geometry%.tsv)$"), "Missing geometry report for map " .. id)
							local augmented, graphless
							for row in io.lines(releaseDirectory .. report) do
								local name, native = row:match("^([^\t]+)\textended\t(%a+)\t")
								if name and manifest.tiles[name] then
									augmented = augmented or name
									if native == "false" then graphless = graphless or name end
								end
							end
							tile = assert(graphless or augmented, "No augmented tile in geometry atlas for map " .. id)
						end
						mesh = dofile(base .. "/tiles/" .. assert(tile) .. ".lua")
					else
						mesh = dofile(base)
					end
					local triangle = assert(mesh.triangles[1])
					local a, b, c = mesh.vertices[triangle[1]], mesh.vertices[triangle[2]], mesh.vertices[triangle[3]]
					local point = {X=(a.X+b.X+c.X)/3, Y=(a.Y+b.Y+c.Y)/3, Z=(a.Z+b.Z+c.Z)/3}
					assert(atlas:route(point, point), "Could not route on sampled floor for map " .. id)
				end
			end
			assert(checked[path] == tonumber(tileCount), "Tile count differs from report for map " .. id)
		end
	elseif key == "zone:304" then
		assert(not seen[key] and status == "verified")
		seen[key] = true
		assert(catalog.runtimeZones[304].floor == releasePrefix .. path)
		assert(catalog:selectMap(-1, 304))
	end
end

assert(maps == 209 and coverage.verified == 4 and seen["zone:304"], "Unexpected map inventory")
assert(seen[400] and (coverage.residence_candidate == 1 or coverage.no_archive == 1), "Missing Residence report")
assert(coverage.geometry_candidate and coverage.structure_candidate, "Missing geometry atlases or standalone structural floors")
local silverspringCoverage = assert(io.open(releaseDirectory .. "geometry/2/coverage.tsv", "r"), "Missing detailed Silverspring coverage")
silverspringCoverage:close()
print("All 209 map IDs accounted for; every distinct candidate loads and routes on a sampled floor")
