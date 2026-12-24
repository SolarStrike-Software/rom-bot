-- Atlas routing for ordinary, opt-in waypoint movement.
local function tileName(point)
	return (math.floor(point.X / 480) + 96) .. "-" .. (math.floor(point.Z / 480) + 96)
end

local function inWanderArea(wander, x, z)
	local half = wander.Radius / 2
	return math.abs(x-wander.OrigX) <= half and math.abs(z-wander.OrigZ) <= half
end

-- Limit unverified movement across coverage gaps only. Mapped routes use
-- the full destination sampled by CWaypointListWander.
local function wanderGapStep(start, target)
	local dx, dz = target.X-start.X, target.Z-start.Z
	local length = math.sqrt(dx*dx + dz*dz)
	if length > 24 then
		return {X=start.X+24*dx/length,Z=start.Z+24*dz/length}
	end
	return target
end

local function componentTile(component)
	return component:match("^([^/]+)/")
end

local function side(a, b, p)
	return (b.X - a.X) * (p.Z - a.Z) - (b.Z - a.Z) * (p.X - a.X)
end

local function findSurface(index, p, preferredY, component)
	local best, errorY, face
	for _, i in ipairs(navigationMeshCandidates(index.polys, p)) do
		local poly = index.polys[i]
		local a, b, c = poly[1], poly[2], poly[3]
		local wa, wb, wc = side(b, c, p), side(c, a, p), side(a, b, p)
		if (not component or index.roots[i] == component) and math.min(wa, wb, wc) >= -1e-7 then
			local y = (wa * a.Y + wb * b.Y + wc * c.Y) / side(a, b, c)
			local errorHere = math.abs(y - preferredY)
			if (not p.Y or errorHere <= 2) and
				(not best or errorHere < errorY or (errorHere == errorY and i < face)) then
				best, errorY, face = {X = p.X, Y = y, Z = p.Z}, errorHere, i
			end
		end
	end
	return best, face, errorY
end

-- Recover small live position errors at a settled start without changing the mesh.
local function nearestSurfaceEdge(index, point, edgeTolerance, heightTolerance)
	local best, bestFace, bestDistance
	for _, face in ipairs(navigationMeshCandidates(index.polys, point, edgeTolerance)) do
		local poly = index.polys[face]
		for i = 1, 3 do
			local a, b = poly[i], poly[i % 3 + 1]
			if point.X >= math.min(a.X, b.X) - edgeTolerance and
				point.X <= math.max(a.X, b.X) + edgeTolerance and
				point.Z >= math.min(a.Z, b.Z) - edgeTolerance and
				point.Z <= math.max(a.Z, b.Z) + edgeTolerance then
				local dx, dz = b.X - a.X, b.Z - a.Z
				local length = dx*dx + dz*dz
				if length > 0 then
					local t = ((point.X-a.X)*dx + (point.Z-a.Z)*dz) / length
					t = math.max(0, math.min(1, t))
					local x, z, y = a.X + t*dx, a.Z + t*dz, a.Y + t*(b.Y-a.Y)
					local delta = (point.X-x)^2 + (point.Z-z)^2
					if delta <= edgeTolerance^2 and math.abs(point.Y-y) <= heightTolerance and
						(not bestDistance or delta < bestDistance or
							(delta == bestDistance and face < bestFace)) then
						best, bestFace, bestDistance = {X=x, Y=y, Z=z}, face, delta
					end
				end
			end
		end
	end
	return best, bestFace
end

local groundEdgeTolerance, groundHeightTolerance = .12, .25
local waterfallEdgeTolerance, waterfallHeightTolerance = .30, 2

local function gapLanding(index, point)
	local edge, face = nearestSurfaceEdge(index, point, 24, 2)
	if not edge then return end
	local poly = index.polys[face]
	local dx, dy, dz = poly[4]-edge.X, poly[5]-edge.Y, poly[6]-edge.Z
	local length = math.sqrt(dx*dx+dz*dz)
	local inset = length > .5 and .5/length or 1
	return {X=edge.X+dx*inset,Y=edge.Y+dy*inset,Z=edge.Z+dz*inset}
end

local function routeAlongCenterline(polys, centerline, start, target)
	local function nearestStation(point)
		local index, closest = nil, 3.5
		for i, station in ipairs(centerline) do
			local delta = distance(point, station)
			if delta < closest and findPreparedNavigationPath(polys, point, station, true) then
				index, closest = i, delta
			end
		end
		return index
	end

	local first, last = nearestStation(start), nearestStation(target)
	if not first or not last or first == last then return nil end
	local route = {}
	for i = first, last, first < last and 1 or -1 do
		if i ~= first or distance(start, centerline[i]) > .0001 then
			route[#route + 1] = centerline[i]
		end
	end
	local lastPoint = route[#route]
	if distance(lastPoint, target) > .0001 then
		route[#route + 1] = target
	else
		route[#route] = {X=target.X, Y=target.Y, Z=target.Z, walking=lastPoint.walking,
			continuous=lastPoint.continuous, arrivalRange=lastPoint.arrivalRange}
	end
	return route
end

function collectNavigationSeamPoints(index, component, edge)
	local axis, fixed = unpack(edge)
	local cacheKey = axis .. ":" .. fixed .. ":" .. component
	if index.seams[cacheKey] then return index.seams[cacheKey] end
	local across, along = "X", "Z"
	if axis == 2 then across, along = "Z", "X" end
	local points = {}
	for i, poly in ipairs(index.polys) do
		if index.roots[i] == component then
			for j = 1, 3 do
				local a, b = poly[j], poly[j % 3 + 1]
				if a[across] == fixed and b[across] == fixed then
					if a[along] > b[along] then a, b = b, a end
					local key = a[along] .. ":" .. b[along]
					points[key] = {point = {X = (a.X + b.X) / 2, Y = (a.Y + b.Y) / 2,
						Z = (a.Z + b.Z) / 2}, lowerY = a.Y, upperY = b.Y}
				end
			end
		end
	end
	index.seams[cacheKey] = points
	return points
end

local function recoveredSeamPoint(points, edge)
	local axis, fixed, start, finish = unpack(edge)
	local along = (start + finish) / 2
	local options = {}
	for key, candidate in pairs(points) do
		local lo, hi = key:match("^([^:]+):([^:]+)$")
		lo, hi = tonumber(lo), tonumber(hi)
		if lo and hi and hi > lo and lo <= start and hi >= finish then
			local function height(p)
				return candidate.lowerY + (p-lo)/(hi-lo)*(candidate.upperY-candidate.lowerY)
			end
			local p = {X=axis == 0 and fixed or along, Y=height(along), Z=axis == 2 and fixed or along}
			options[#options+1] = {point=p, lowerY=height(start), upperY=height(finish)}
		end
	end
	return options
end

local function chain(links, start, target)
	local queue, seen, parent = {start}, {[start] = true}, {}
	local head = 1
	while queue[head] do
		local node = queue[head]
		if node == target then
			local route = {}
			while parent[node] do
				table.insert(route, 1, parent[node])
				node = parent[node].from
			end
			return route
		end
		for _, edge in ipairs(links[node] or {}) do
			if not seen[edge.to] then
				seen[edge.to], parent[edge.to] = true, edge
				queue[#queue + 1] = edge.to
			end
		end
		head = head + 1
	end
end

function loadNavigationAtlas(directory)
	local manifest = dofile(directory .. "/manifest.lua")
	local links = {}
	local function link(from, to, edge, entry, exit)
		links[from] = links[from] or {}
		links[from][#links[from] + 1] = {from = from, to = to, edge = edge, entry = entry, exit = exit}
	end
	for _, seam in ipairs(manifest.seams) do
		link(seam[1], seam[2], seam[3])
		link(seam[2], seam[1], seam[3])
	end
	local atlas = {}
	local transfers = {shed = manifest.doorway, waterfall = manifest.waterfall,
		waterfallApproach = manifest.waterfallApproach, moongorge = manifest.moongorge}
	local transferOrder = {"shed", "waterfall", "waterfallApproach", "moongorge"}
	local extraAreas = {}
	for name, area in pairs(manifest.areas or {}) do
		assert(not transfers[name], "Duplicate navigation area " .. name)
		transfers[name] = area
		extraAreas[#extraAreas+1] = name
	end
	table.sort(extraAreas)
	for _, name in ipairs(extraAreas) do transferOrder[#transferOrder+1] = name end
	local centerlines = {}
	for surface, transfer in pairs(transfers) do
		if transfer.centerline then centerlines[surface] = dofile(directory .. "/" .. transfer.centerline) end
	end
	local function meshFile(name)
		return transfers[name] and transfers[name].mesh or "tiles/" .. name .. ".lua"
	end
	-- Own prepared meshes per atlas. Evicted tiles stay alive only while a query uses them.
	local cache, cacheFaces, cacheCount, clock = {}, 0, 0, 0
	local maxFaces, maxTiles = 350000, 16
	local function loadTile(name)
		clock = clock + 1
		local tile = cache[name]
		if tile then
			tile.lastUse = clock
			return tile
		end
		local polys, roots, seams
		if manifest.preparedFormat == 1 and manifest.tiles[name] then
			local path = directory .. "/prepared/" .. name
			local chunk = loadfile(path .. ".luac") or loadfile(path .. ".lua")
			if chunk then polys, roots, seams = chunk() end
		end
		if not polys then
			polys, roots = prepareNavigationMesh(dofile(directory .. "/" .. meshFile(name)), true)
		end
		if not polys then error("Invalid navigation mesh: " .. name) end
		tile = {polys = polys, roots = roots, seams = seams or {}, lastUse = clock}
		local faces = #polys
		if faces <= maxFaces then
			while cacheCount >= maxTiles or cacheFaces + faces > maxFaces do
				local oldestName, oldest
				for candidateName, candidate in pairs(cache) do
					if not oldest or candidate.lastUse < oldest.lastUse then
						oldestName, oldest = candidateName, candidate
					end
				end
				cache[oldestName] = nil
				cacheFaces, cacheCount = cacheFaces - #oldest.polys, cacheCount - 1
			end
			cache[name] = tile
			cacheFaces, cacheCount = cacheFaces + faces, cacheCount + 1
		end
		return tile
	end
	for surface, transfer in pairs(transfers) do
		for _, landing in ipairs(transfer.landings or {}) do
			local ground, area = loadTile(landing.tile), loadTile(surface)
			local _, sourceFace = findSurface(ground, landing.entry, landing.entry.Y)
			local _, destFace = findSurface(area, landing.exit, landing.exit.Y)
			assert(sourceFace and destFace, "Invalid navigation landing for " .. surface)
			local out = landing.tile .. "/" .. ground.roots[sourceFace]
			local inside = surface .. "/" .. area.roots[destFace]
			link(out, inside, nil, landing.entry, landing.exit)
			link(inside, out, nil, landing.exit, landing.entry)
		end
	end
	function atlas:surfaceAt(point, preferredY, allowApproachEdge)
		local name = tileName(point)
		local bestName, best, face, err
		if manifest.tiles[name] then
			best, face, err = findSurface(loadTile(name), point, preferredY)
			if best then bestName = name end
		end
		for _, surface in ipairs(transferOrder) do
			local transfer = transfers[surface]
			if transfer and (name == transfer.tile or (transfer.worldTiles and transfer.worldTiles[name]) or
				(surface == "shed" and name == "96-78")) then
				local area = loadTile(surface)
				local p, i, e = findSurface(area, point, preferredY)
				if not p and allowApproachEdge and (surface == "waterfallApproach" or centerlines[surface]) then
					p, i = nearestSurfaceEdge(area, point, waterfallEdgeTolerance, waterfallHeightTolerance)
					if p then e = math.abs(p.Y - preferredY) end
				end
				local sameHeight = p and best and math.abs(p.Y - best.Y) <= .35
				if p and (not best or (sameHeight and transfer.preferOnOverlap) or
					(not sameHeight and e < err)) then
					bestName, best, face, err = surface, p, i, e
				end
			end
		end
		if best then return bestName .. "/" .. loadTile(bestName).roots[face], best end
	end
	function atlas:gapEntry(point)
		local best, nearest
		local checked = {}
		local function consider(name)
			if checked[name] then return end
			checked[name] = true
			local candidate = gapLanding(loadTile(name), point)
			if candidate then
				local gap = (candidate.X-point.X)^2 + (candidate.Z-point.Z)^2
				if not nearest or gap < nearest then best, nearest = candidate, gap end
			end
		end
		for x = math.floor((point.X-24)/480), math.floor((point.X+24)/480) do
			for z = math.floor((point.Z-24)/480), math.floor((point.Z+24)/480) do
				local name = (x+96) .. "-" .. (z+96)
				if manifest.tiles[name] then consider(name) end
				for _, surface in ipairs(transferOrder) do
					local area = transfers[surface]
					if area and (area.tile == name or (area.worldTiles and area.worldTiles[name]) or
						(surface == "shed" and name == "96-78")) then consider(surface) end
				end
			end
		end
		return best
	end
	function atlas:route(start, target, wander)
		local first, a = self:surfaceAt(start, start.Y, not wander and start.Y ~= nil)
		local startTile = tileName(start)
		if not first and not wander and start.Y and manifest.tiles[startTile] then
			local index = loadTile(startTile)
			local projected, face = nearestSurfaceEdge(index, start, groundEdgeTolerance, groundHeightTolerance)
			if projected then
				first, a = startTile .. "/" .. index.roots[face], projected
			end
		end
		if not first and wander and manifest.tiles[startTile] then
			local best, nearest = nil, 8^2
			for _, poly in ipairs(loadTile(startTile).polys) do
				local x, y, z = poly[4], poly[5], poly[6]
				local delta = (x-start.X)^2 + (z-start.Z)^2
				if delta < nearest and math.abs(y-start.Y) <= 1 and inWanderArea(wander, x, z) then
					best, nearest = {X=x,Y=y,Z=z}, delta
				end
			end
			if best then return {best} end
		end
		if not first then return nil, wander and "unmapped_wander_start" or "unmapped_endpoint" end
		local function localWanderGoal()
			local tile = loadTile(componentTile(first))
			local component = tonumber(first:match("/(%d+)$"))
			local minStep = math.min(4, wander.Radius / 4)
			local best, bestDistance
			for i, poly in ipairs(tile.polys) do
				if tile.roots[i] == component then
					local x, y, z = poly[4], poly[5], poly[6]
					local cost = (x-target.X)^2 + (z-target.Z)^2
					if (not bestDistance or cost < bestDistance) and inWanderArea(wander, x, z) and
						(x-a.X)^2 + (z-a.Z)^2 >= minStep^2 then
						best, bestDistance = {X=x,Y=y,Z=z}, cost
					end
				end
			end
			return best
		end
		local last, b = self:surfaceAt(target, target.Y or start.Y)
		if wander and (not last or (b.X-a.X)^2 + (b.Z-a.Z)^2 < math.min(4,wander.Radius/4)^2) then
			b = localWanderGoal()
			last = b and first or nil
		end
		if not last then return nil, "unmapped_endpoint" end
		local routingLinks = setmetatable({}, {__index = links})
		for surface, transfer in pairs(transfers) do
			local firstSurface, lastSurface = componentTile(first), componentTile(last)
			if not transfer.landings and (firstSurface == surface or lastSurface == surface or
				(surface == "waterfall" and (firstSurface == "waterfallApproach" or lastSurface == "waterfallApproach"))) then
				local ground, area = loadTile(transfer.tile), loadTile(surface)
				local _, sourceFace = findSurface(ground, transfer.entry, transfer.entry.Y)
				local _, destFace = findSurface(area, transfer.exit, transfer.exit.Y)
				if not sourceFace or not destFace then return nil, "invalid_" .. surface .. "_transfer" end
				local out = transfer.tile .. "/" .. ground.roots[sourceFace]
				local inside = surface .. "/" .. area.roots[destFace]
				routingLinks[out] = rawget(routingLinks, out) or {unpack(links[out] or {})}
				table.insert(routingLinks[out], {from = out, to = inside, entry = transfer.entry, exit = transfer.exit,
					arrivalVia = transfer.approachPoint, landingRange = transfer.landingRange})
				routingLinks[inside] = rawget(routingLinks, inside) or {}
				table.insert(routingLinks[inside], {from = inside, to = out, entry = transfer.exit, exit = transfer.entry,
					departureVia = transfer.approachPoint})
			end
		end
		local transitions = chain(routingLinks, first, last)
		if not transitions and wander then
			b = localWanderGoal()
			if b then last, transitions = first, {} end
		end
		if not transitions then return nil, "disconnected_tiles" end
		-- Preserve local route and recovery turns. Weighted search is an atlas
		-- option for longer ground routes where there is more work to skip.
		local longRouteWeight = #transitions >= 4 and manifest.searchWeight or nil
		local result, current, fromSeam = {}, a, false
		local function append(surface, destination, toSeam)
			local tile = loadTile(surface)
			local polys = tile.polys
			local weight = manifest.tiles[surface] and longRouteWeight or nil
			local points, reason
			local centerline = centerlines[surface]
			if centerline then
				points = routeAlongCenterline(polys, centerline, current, destination)
			end
			if fromSeam and toSeam and not centerline then
				-- Portal tables live with the tile and identify exact XYZ crossings.
				if tile.pathWeight ~= weight then
					tile.paths, tile.pathCount, tile.pathWeight = nil, 0, weight
				end
				local paths = tile.paths and tile.paths[current]
				points = paths and paths[destination]
				if not points then
					points, reason = findPreparedNavigationPath(polys, current, destination, nil, weight)
					if points then
						if not tile.paths or tile.pathCount == 32 then
							tile.paths, tile.pathCount = {}, 0
						end
						paths = tile.paths[current] or {}
						tile.paths[current], paths[destination] = paths, points
						tile.pathCount = tile.pathCount + 1
					end
				end
			elseif not points then
				points, reason = findPreparedNavigationPath(polys, current, destination, nil, weight)
			end
			if not points then return nil, reason end
			for _, point in ipairs(points) do
				local previous = result[#result]
				-- Route consumers own their waypoints. Cache vertices and centerlines
				-- may be reused on subsequent lookups.
				local step = {X=point.X, Y=point.Y, Z=point.Z}
				if surface == "waterfall" or surface == "waterfallApproach" or centerline or
					(previous and previous.waterfallDestination == surface and
					distance(previous, point) <= 20) then
					step.waterfallSurface = surface
					if centerline then step.waterfallWalking = point.walking ~= false end
					step.waterfallArrivalRange = point.arrivalRange
					step.waterfallContinuous = point.continuous
				elseif transfers[surface] then
					step.groundSurface = surface
				end
				result[#result + 1] = step
			end
			return true
		end
		for _, transition in ipairs(transitions) do
			local from, to = componentTile(transition.from), componentTile(transition.to)
			local entry, exit = transition.entry, transition.exit
			local seamTolerance = .02
			if transition.edge then
				local source = collectNavigationSeamPoints(loadTile(from), tonumber(transition.from:match("/(%d+)$")), transition.edge)
				local dest = collectNavigationSeamPoints(loadTile(to), tonumber(transition.to:match("/(%d+)$")), transition.edge)
				local best, bestKey
				if transition.edge[5] then
					seamTolerance = transition.edge[5]
					if type(seamTolerance) ~= "number" or seamTolerance < .02 or seamTolerance > .15 then
						return nil, "invalid_connection"
					end
					local edge = transition.edge
					local function matches(candidate, i)
						return type(edge[i]) == "number" and type(edge[i+1]) == "number" and
							math.abs(candidate.lowerY-edge[i]) <= .0001 and math.abs(candidate.upperY-edge[i+1]) <= .0001
					end
					source = recoveredSeamPoint(source, transition.edge)
					dest = recoveredSeamPoint(dest, transition.edge)
					for _, candidate in ipairs(source) do
						for _, other in ipairs(dest) do
							if ((matches(candidate, 6) and matches(other, 8)) or
								(matches(candidate, 8) and matches(other, 6))) and
								math.abs(candidate.lowerY - other.lowerY) <= seamTolerance and
								math.abs(candidate.upperY - other.upperY) <= seamTolerance then
								local cost = distance(current, candidate.point) + distance(candidate.point, b)
								if not best or cost < best then
									entry, exit, best = candidate.point, other.point, cost
								end
							end
						end
					end
				else
					for key, candidate in pairs(source) do
						local other = dest[key]
						if other and math.abs(candidate.lowerY - other.lowerY) <= .02 and
							math.abs(candidate.upperY - other.upperY) <= .02 then
							local cost = distance(current, candidate.point) + distance(candidate.point, b)
							if not best or cost < best or cost == best and key < bestKey then
								entry, exit, best, bestKey = candidate.point, other.point, cost, key
							end
						end
					end
				end
			end
			if not entry or not exit or math.abs(entry.Y - exit.Y) > seamTolerance then
				return nil, "invalid_connection"
			end
			if transition.departureVia then
				local ok, reason = append(from, transition.departureVia)
				if not ok then return nil, reason end
				result[#result].waterfallVia = true
				current = transition.departureVia
			end
			local ok, reason = append(from, entry, transition.edge ~= nil)
			if not ok then return nil, reason end
			if transition.edge then
				result[#result] = {X = entry.X, Y = entry.Y, Z = entry.Z, seamDestination = to}
				if transition.edge[5] then
					result[#result].recoveredSeam = {
						span={unpack(transition.edge)}, source=tonumber(transition.from:match("/(%d+)$")),
						destination=tonumber(transition.to:match("/(%d+)$")), exitY=exit.Y
					}
				end
			elseif from == "waterfall" or to == "waterfall" or from == "moongorge" or to == "moongorge" or
				centerlines[from] or centerlines[to] then
				local arrival = result[#result]
				local handoff = {X = entry.X, Y = entry.Y, Z = entry.Z,
					waterfallSurface = from, waterfallDestination = to, landingRange = transition.landingRange}
				if arrival.waterfallContinuous then
					handoff.waterfallContinuous = true
					handoff.waterfallArrivalRange = arrival.waterfallArrivalRange
					handoff.waterfallWalking = arrival.waterfallWalking
				elseif centerlines[from] then
					handoff.waterfallWalking = true
				end
				result[#result] = handoff
			end
			current = exit
			fromSeam = transition.edge ~= nil
			if transition.arrivalVia then
				local ok, reason = append(to, transition.arrivalVia)
				if not ok then return nil, reason end
			result[#result].waterfallVia = true
				current = transition.arrivalVia
			end
		end
		local ok, reason = append(componentTile(last), b)
		if not ok then return nil, reason end
		-- Reject detours out of the wander area, but allow a return after combat.
		if wander and inWanderArea(wander, a.X, a.Z) then
			for _, point in ipairs(result) do
				if not inWanderArea(wander, point.X, point.Z) then return nil, "outside_wander_area" end
			end
		end
		return result
	end
	function atlas:canContinueAcrossSeam(position, seam, nextPoint)
		local destination = seam.seamDestination or seam.waterfallDestination or seam.groundSurface
		if not destination and nextPoint and tileName(position) == tileName(seam) and
			tileName(nextPoint) == tileName(seam) then
			destination = tileName(seam)
		end
		local coastLimit = seam.waterfallDestination and 3 or (seam.seamDestination and 5 or 4)
		if not destination or not nextPoint or (seam.seamDestination and tileName(position) ~= destination) or
			distance(position, seam) > coastLimit then return false end
		local tile = loadTile(destination)
		local projected = findSurface(tile, position, position.Y)
		local target = findSurface(tile, nextPoint, nextPoint.Y)
		return projected and target and math.abs(target.Y - nextPoint.Y) <= .0001 and
			findPreparedNavigationPath(tile.polys, projected, target, true) ~= nil
	end
	function atlas:canFinishGroundLeg(position, target)
		local name = target.groundSurface or tileName(position)
		if not (manifest.tiles[name] or transfers[name]) or distance(position, target) > 6 then return false end
		local tile = loadTile(name)
		local from = findSurface(tile, position, position.Y) or
			nearestSurfaceEdge(tile, position, groundEdgeTolerance, groundHeightTolerance)
		local to = findSurface(tile, target, target.Y)
		local heightTolerance = (target.groundSurface or tileName(target) == name) and .0001 or .02
		return from and to and math.abs(to.Y-target.Y) <= heightTolerance and
			findPreparedNavigationPath(tile.polys, from, to, true) ~= nil
	end
	function atlas:seamLanding(position, seam)
		local name = tileName(position)
		local destination = seam.seamDestination
		if not destination or name == destination or distance(position, seam) > 2.5 or
			not manifest.tiles[name] or not manifest.tiles[destination] then return nil end
		local x, z = name:match("^(%d+)%-(%d+)$")
		local toX, toZ = destination:match("^(%d+)%-(%d+)$")
		local dx, dz = tonumber(toX)-tonumber(x), tonumber(toZ)-tonumber(z)
		if math.abs(dx)+math.abs(dz) ~= 1 then return nil end
		local index = loadTile(destination)
		local recovered = seam.recoveredSeam
		local preferredY = recovered and recovered.exitY or seam.Y
		local landing = findSurface(index, {X=seam.X+.95*dx,Y=preferredY,Z=seam.Z+.95*dz},
			preferredY, recovered and recovered.destination)
		if not landing or tileName(landing) ~= destination then return nil end
		local axis = dx ~= 0 and "X" or "Z"
		local t = (seam[axis]-position[axis])/(landing[axis]-position[axis])
		if t < 0 or t > 1 then return nil end
		local crossing = {X=position.X+t*(landing.X-position.X),Y=seam.Y,
			Z=position.Z+t*(landing.Z-position.Z)}
		crossing[axis] = seam[axis]
		if recovered then
			local along = axis == "X" and crossing.Z or crossing.X
			if along < recovered.span[3] or along > recovered.span[4] then return nil end
		end
		local from = findSurface(loadTile(name),crossing,seam.Y,recovered and recovered.source)
		local to = findSurface(index,crossing,preferredY,recovered and recovered.destination)
		local tolerance = recovered and recovered.span[5] or .02
		if from and to and math.abs(from.Y-to.Y) <= tolerance and self:canFinishGroundLeg(position,from) and
			findPreparedNavigationPath(index.polys,to,landing,true) then return landing end
	end
	function atlas:waterfallLeg(position, point, nextPoint, alignmentRange)
		local function clear(surface, target)
			local tile = loadTile(surface)
			local projected = findSurface(tile, position, position.Y)
			if not projected and (surface == "waterfallApproach" or centerlines[surface]) then
				projected = nearestSurfaceEdge(tile, position, waterfallEdgeTolerance, waterfallHeightTolerance)
			end
			if not projected then return false end
			if findPreparedNavigationPath(tile.polys, projected, target, true) then return true end
			if not target.waterfallContinuous then return false end
			local stations = centerlines[surface] or {}
			for i, station in ipairs(stations) do
				if station.continuous and distance(station, target) < .001 then
					for offset = -1, 1, 2 do
						local adjacent = stations[i + offset]
						-- A verified run can bend on the staircase while the actor keeps input held.
						if adjacent and adjacent.continuous and distance(projected, adjacent) <= (adjacent.arrivalRange or .95)
							and findPreparedNavigationPath(tile.polys, projected, target) then return true end
					end
					break
				end
			end
			return false
		end
		local horizontal = math.sqrt((point.X-position.X)^2 + (point.Z-position.Z)^2)
		local handoffRange = point.landingRange or
			(point.waterfallDestination == "waterfall" and point.waterfallSurface == "98-85" and 3.25 or 3)
		if point.waterfallDestination and nextPoint and horizontal <= handoffRange and
			clear(point.waterfallDestination, nextPoint) then return true, true end
		local walkable = clear(point.waterfallSurface, point)
		local continuationRange = point.waterfallSurface == "waterfallApproach" and
			not point.waterfallDestination and not point.waterfallVia and 3 or (point.waterfallVia and 2)
		if (point.waterfallSurface == "moongorge" or centerlines[point.waterfallSurface]) and
			not point.waterfallDestination then continuationRange = .95 end
		if continuationRange and nextPoint and nextPoint.waterfallSurface == point.waterfallSurface then
			local offset = point.waterfallArrivalRange and distance(position, point) or horizontal
			if offset <= (alignmentRange or point.waterfallArrivalRange or continuationRange) and
				clear(point.waterfallSurface, nextPoint) then
				return true, true
			end
			return walkable, false
		end
		local arrivalRange = not nextPoint and manifest.waterfallApproach and
			manifest.waterfallApproach.approachPoint and
			(point.waterfallSurface == "waterfall" or point.waterfallSurface == "waterfallApproach") and 1.8 or .8
		if not nextPoint and point.waterfallContinuous and point.waterfallArrivalRange then
			return walkable, walkable and distance(position, point) <= point.waterfallArrivalRange
		end
		return walkable, not point.waterfallDestination and walkable and horizontal <= arrivalRange
	end
	return atlas
end

local function navigationQuery(query, ...)
	local hook, mask, count = debug.gethook()
	local source = type(hook) == "function" and debug.getinfo(hook, "S").source
	if mask ~= "l" or count ~= 20 or not source or not source:match("[/\\]lib%.lua$") then
		return pcall(query, ...)
	end
	-- MicroMacro polls its stop hotkey on every Lua line. Keep that callback
	-- active at instruction intervals during the CPU-bound atlas query.
	debug.sethook(hook, "", 10000)
	local ok, route, reason, identity = pcall(query, ...)
	debug.sethook(hook, mask, count)
	return ok, route, reason, identity
end

local function checkNavigation(query, ...)
	local ok, result, detail = navigationQuery(query, ...)
	if not ok then error(result, 0) end
	return result, detail
end

local function findGapHandoff(atlas, uncovered, toward, accept)
	local height = uncovered.Y or toward.Y
	local nearby = atlas:gapEntry({X=uncovered.X,Y=height,Z=uncovered.Z})
	local accepted = nearby and accept(nearby)
	if accepted then return nearby, accepted end

	local dx, dz = toward.X-uncovered.X, toward.Z-uncovered.Z
	local length = math.sqrt(dx*dx+dz*dz)
	-- Probe for narrow strips of coverage and refine the first usable boundary.
	local stride = math.max(4, length/4096)
	local function sample(offset)
		local fraction = offset/length
		return atlas:surfaceAt({X=uncovered.X+dx*fraction,Z=uncovered.Z+dz*fraction},
			height+((toward.Y or height)-height)*fraction)
	end
	local rejected, previous = {}, 0
	while previous < length do
		local offset = math.min(previous+stride, length)
		local region, anchor = sample(offset)
		if region and not rejected[region] then
			local low, high = previous, offset
			while high-low > .5 do
				local mid = (low+high)/2
				local candidateRegion, candidate = sample(mid)
				if candidateRegion == region then high, anchor = mid, candidate else low = mid end
			end
			local result = accept(anchor)
			if result then return anchor, result end
			if offset > 24 then rejected[region] = true end
		end
		previous = offset
	end
end

local function planGapHandoff(atlas, actor, waypoint, wandering, replanning)
	local function routeBetween(start, target)
		local route, reason = atlas:route(start, target)
		if not route and reason and reason:match("^invalid_") then error(reason, 0) end
		return route
	end
	if not atlas:surfaceAt(actor, actor.Y) then
		local mappedTarget = atlas:surfaceAt(waypoint, waypoint.Y or actor.Y)
		if replanning and not mappedTarget then return end
		local toward = wandering and wanderGapStep(actor, waypoint) or waypoint
		local entry = findGapHandoff(atlas, actor, toward, function(point)
			if replanning and distance(actor, point) > 4 then return end
			if (point.X-actor.X)^2+(point.Z-actor.Z)^2 <= 24^2 and math.abs(point.Y-actor.Y) > 2 then return end
			return not mappedTarget or routeBetween(point, waypoint)
		end)
		return entry
	end
	if not wandering and not replanning then
		local _, route = findGapHandoff(atlas, waypoint, actor, function(point)
			return routeBetween(actor, point)
		end)
		return nil, route
	end
end

-- A full running frame can overshoot the outside of a narrow corner. Walk
-- into sharp turns, but preserve continuous running on surveyed climbs.
local function legGait(actor, point, following)
	if point.waterfallWalking ~= false or point.waterfallContinuous or point.waterfallDestination or
		not following or following.waterfallSurface ~= point.waterfallSurface then return point.waterfallWalking end
	local dx, dz = point.X-actor.X, point.Z-actor.Z
	local nx, nz = following.X-point.X, following.Z-point.Z
	local length = dx*dx+dz*dz
	return length > .95^2 and length <= 4^2 and dx*nx+dz*nz < .7*math.sqrt(length*(nx*nx+nz*nz))
end

local function followNavigationRoute(atlas, actor, waypoint, route, combatRange, canMove, selectGait, exitRoute)
	for index, point in ipairs(route) do
		if canMove and not canMove(index > 1) then return false, WF_TARGET end
		if selectGait and not selectGait(legGait(actor, point, route[index + 1])) then return false, WF_STUCK end
		local waypointType = combatRange and WPT_RUN or waypoint.Type
		local range = not exitRoute and index == #route and combatRange or nil
		if point.waterfallSurface then
			local function moveLeg(target, nextPoint, alignmentRange)
				return actor:moveNavigationHandoff(target, waypointType, function(position)
					local clear, arrived = checkNavigation(atlas.waterfallLeg, atlas, position, target, nextPoint, alignmentRange)
					return clear, arrived or (not alignmentRange and range and clear and distance(position, target) < range)
				end, selectGait, canMove)
			end
			local ok, failure = moveLeg(point, route[index + 1])
			local previous = route[index - 1]
			if not ok and failure == WF_STUCK and previous and selectGait and
				point.waterfallWalking ~= nil and previous.waterfallWalking ~= nil and
				not point.waterfallDestination and not previous.waterfallDestination and
				distance(actor, previous) <= 4 and selectGait(previous.waterfallWalking) then
				-- A stop can occur after advancing early at a bend. Align at the
				-- preceding station and retry only when its next leg is clear.
				ok, failure = moveLeg(previous, point, .65)
				if ok then
					if not selectGait(legGait(actor, point, route[index + 1])) then return false, WF_STUCK end
					ok, failure = moveLeg(point, route[index + 1])
				end
			end
			if not ok then return false, failure end
		else
			if range and distance(actor, point) < range then return true, WF_NONE end
			local step = CWaypoint(point.X, point.Z, point.Y)
			step.Type = waypointType
			local ok, failure = actor:moveTo(step, combatRange and true or nil, nil, range, 1.5, canMove)
			if not ok and failure ~= WF_STUCK then return false, failure end
			if not ok then releaseKeys() end
			yrest(250)
			if canMove and not canMove() then return false, WF_TARGET end
			actor:updateXYZ()
			if range and ok and distance(actor, point) < range then return true, WF_NONE end
			local arrivalTolerance = index == #route and 2 or 2.5
			if point.seamDestination and route[index + 1] and atlas.seamLanding then
				local landing = checkNavigation(atlas.seamLanding, atlas, actor, point)
				if landing then
					ok, failure = actor:moveNavigationHandoff(landing, waypointType, function(position)
						local continued = checkNavigation(atlas.canContinueAcrossSeam, atlas, position, point, route[index + 1])
						return continued or checkNavigation(atlas.seamLanding, atlas, position, point) ~= nil, continued
					end, nil, canMove)
					if not ok then return false, failure end
				end
			end
			-- Momentum can carry a successful seam step into the receiving tile.
			if not ok or (distance(actor, point) > arrivalTolerance and
				not checkNavigation(atlas.canContinueAcrossSeam, atlas, actor, point, route[index + 1])) then
				if (point.seamDestination and index < #route) or
					not checkNavigation(atlas.canFinishGroundLeg, atlas, actor, point) then
					return false, WF_STUCK
				end
				ok, failure = actor:moveNavigationHandoff(point, waypointType, function(position)
					local clear = checkNavigation(atlas.canFinishGroundLeg, atlas, position, point)
					local dx, dz = position.X - point.X, position.Z - point.Z
					local aligned = index < #route and dx*dx + dz*dz <= .75^2 and
						math.abs(position.Y - point.Y) <= 2
					return clear, clear and (distance(position, point) <= 1.5 or aligned)
				end, nil, canMove)
				if not ok then return false, failure end
			end
		end
	end
	return true, WF_NONE
end

local function loadNavigationFloor(path)
	local polys, roots = prepareNavigationMesh(dofile(path), true)
	assert(polys, "Invalid navigation floor " .. path)
	local floor = {polys = polys, roots = roots}

	function floor:surfaceAt(point, preferredY)
		local position, face = findSurface(self, point, preferredY)
		if position then return self.roots[face], position end
	end

	function floor:gapEntry(point)
		return gapLanding(self, point)
	end

	function floor:route(start, target, wandering)
		local a, face = findSurface(self, start, start.Y)
		if not a then return nil, wandering and "unmapped_wander_start" or "unmapped_endpoint" end
		local b = findSurface(self, target, target.Y or a.Y, not target.Y and self.roots[face])
		if not b then
			if not target.Y and findSurface(self, target, a.Y) then return nil, "disconnected" end
			return nil, "unmapped_endpoint"
		end
		return findPreparedNavigationPath(self.polys, a, b)
	end

	function floor:canFinishGroundLeg(position, target)
		if distance(position, target) > 6 then return false end
		local a = findSurface(self, position, position.Y) or
			nearestSurfaceEdge(self, position, groundEdgeTolerance, groundHeightTolerance)
		local b = findSurface(self, target, target.Y)
		return a and b and math.abs(b.Y-target.Y) <= .0001 and findPreparedNavigationPath(self.polys, a, b, true) ~= nil
	end

	function floor:canContinueAcrossSeam(position, target, nextPoint)
		return nextPoint and distance(position, target) <= 4 and self:canFinishGroundLeg(position, nextPoint)
	end

	return floor
end

local function navigationFilePresent(path)
	local file, _, code = io.open(path, "r")
	-- A missing file (ENOENT) is normal on a fresh install. Permission and
	-- other I/O errors should reach the loader and stop the route safely.
	if not file then return code ~= nil and code ~= 2 end
	file:close()
	return true
end

-- A menu index is ambiguous. Use the current style icon from the client's
-- change-house dialog when the house info doesn't identify an asset.
local houseQuery = "(function() local _,_,h=Houses_GetHouseInfo() " ..
	"if not h then return end local n=Houses_GetTypeCount() or 0 " ..
	"if (tonumber(h) or 0)>n then return h end " ..
	"for i=1,n do local _,t,_,c=Houses_GetTypeInfo(i) " ..
	"if c then return t end end return h end)()"

local function residenceStyle(layouts, houseType)
	local id = tonumber(houseType)
	local icon = type(houseType) == "string" and houseType:lower():gsub("\\", "/"):match("([^/]+)$")
	if icon then icon = icon:gsub("%.dds$", "") end
	for style, layout in pairs(layouts) do
		if (id and (style == id or layout.key == id)) or (icon and layout.icon == icon) then return style end
	end
end

function loadNavigationCatalog(directory)
	local path = directory .. "/catalog.lua"
	if not navigationFilePresent(path) then return loadNavigationAtlas(directory) end
	local catalog = dofile(path)
	assert(catalog.version == 1 and type(catalog.maps) == "table", "Invalid navigation catalog")
	local activePath, active, layouts
	function catalog:selectMap(id, zoneID, houseType)
		local entry, identity
		if id and id > 0 then
			entry, identity = self.maps[id], id
		elseif zoneID == 400 and self.maps[400] and self.maps[400].residence then
			entry, identity = self.maps[400], "zone:400"
		elseif self.runtimeZones and self.runtimeZones[zoneID] then
			entry, identity = self.runtimeZones[zoneID], "zone:" .. zoneID
		end
		if not entry then return nil, "unmapped_game_map" end
		assert(type(entry) == "table", "Invalid navigation map entry")
		if entry.residence then
			assert(entry == self.maps[400] and not entry.atlas and not entry.floor, "Invalid Residence entry")
			layouts = layouts or dofile(directory .. "/" .. entry.residence .. "/layouts.lua")
			local style = residenceStyle(layouts, houseType)
			if not style then return nil, "unknown_residence_layout" end
			entry = {floor=entry.residence .. "/" .. style .. ".lua"}
		end
		assert((entry.atlas ~= nil) ~= (entry.floor ~= nil), "Invalid navigation map entry")
		local resource = entry.atlas or entry.floor
		assert(type(resource) == "string" and resource ~= "", "Invalid navigation map path")
		local fullPath = directory .. "/" .. resource
		local key = (entry.atlas and "atlas:" or "floor:") .. fullPath
		if key ~= activePath then
			active = entry.atlas and loadNavigationAtlas(fullPath) or loadNavigationFloor(fullPath)
			activePath = key
		end
		return active, nil, identity
	end
	return catalog
end

local data, atlasDirectory
local defaultAtlasDirectory
function getProfileNavigationData(options)
	if options.NAVIGATION_ENABLED ~= true then return end
	local directory = options.NAVIGATION_DATA
	if type(directory) == "string" and directory ~= "" then
		if navigationFilePresent(directory .. "/catalog.lua") or navigationFilePresent(directory .. "/manifest.lua") then
			return directory
		end
		return nil
	end
	if defaultAtlasDirectory == nil then
		local navmesh = getExecutionPath() .. "/navmesh"
		local allMaps = navmesh .. "/steam-all-maps"
		local regional = navmesh .. "/howling-silverspring-varanas"
		if navigationFilePresent(allMaps .. "/catalog.lua") then
			defaultAtlasDirectory = allMaps
		elseif navigationFilePresent(regional .. "/catalog.lua") or navigationFilePresent(regional .. "/manifest.lua") then
			defaultAtlasDirectory = regional
		else
			defaultAtlasDirectory = false
		end
	end
	return defaultAtlasDirectory or nil
end

local function profileCatalog(directory)
	if directory ~= atlasDirectory then
		local ok, loaded = pcall(loadNavigationCatalog, directory)
		if not ok then return nil, loaded end
		data, atlasDirectory = loaded, directory
	end
	return data
end

function printNavigationStatus(options)
	if options.NAVIGATION_ENABLED ~= true then
		cprintf(cli.white, "\nNavigation: DISABLED - Using ordinary movement.\n\n")
		return
	end
	local directory = getProfileNavigationData(options)
	if not directory then
		cprintf(cli.yellow, "\nNavigation: ENABLED - No map data found. Using ordinary movement.\n\n")
		return
	end
	local catalog, reason = profileCatalog(directory)
	if not catalog then
		cprintf(cli.red, "\nNavigation: ERROR - Unable to load map data. Routing blocked.\n%s\nCheck NAVIGATION_DATA or rebuild the maps.\n\n", tostring(reason))
	elseif catalog.selectMap then
		local count = 0
		for _ in pairs(catalog.maps) do count = count + 1 end
		cprintf(cli.green, "\nNavigation: ENABLED - Loaded catalog with %d map IDs.\nMap data: %s\n\n", count, directory)
	else
		cprintf(cli.green, "\nNavigation: ENABLED - Loaded legacy atlas.\nMap data: %s\n\n", directory)
	end
end

local function moveOnMap(actor, waypoint, atlas, combatRange, wandering, requireMesh, checkMap, uncovered, replanning)
	local canMove = checkMap
	if combatRange then
		canMove = function(force)
			if checkMap and not checkMap(force) then return false end
			actor:updateTargetPtr()
			-- A dead creature can retain a small positive HP reading.
			if actor.TargetPtr ~= waypoint.Address or not waypoint:isAlive() then return false end
			waypoint:updateHP()
			return waypoint.HP > 0
		end
	end
	local function moveAcrossGap(reason)
		if canMove and not canMove() then releaseKeys(); return false, WF_TARGET end
		if combatRange then waypoint:updateXYZ() end
		local destination = waypoint
		if wandering then
			actor:updateXYZ()
			local step = wanderGapStep(actor, waypoint)
			if step ~= waypoint then
				destination = CWaypoint(step.X, step.Z)
				destination.Type = waypoint.Type
			end
		end
		printf("Navigation coverage gap (%s). Moving directly to X=%.2f, Z=%.2f.\n",
			reason, destination.X, destination.Z)
		if combatRange then
			return actor:moveTo(destination, true, false, combatRange, 1.5, canMove)
		end
		if wandering then return actor:moveTo(destination, nil, false, nil, 1.5, canMove) end
		return actor:moveTo(destination, nil, true, nil, nil, canMove)
	end
	if uncovered then return moveAcrossGap(uncovered) end
	local function planRoute()
		local ok, route, reason = navigationQuery(atlas.route, atlas, actor, waypoint, wandering)
		if not ok then return nil, route, false, false end
		return route, reason, not requireMesh and
			(reason == "unmapped_wander_start" or reason == "unmapped_endpoint"), true
	end
	local function followRoute(route, exitRoute)
		if actor.withNavigationGait then
			for _, point in ipairs(route) do
				if point.waterfallWalking ~= nil then
					return actor:withNavigationGait(function(selectGait)
						return followNavigationRoute(atlas, actor, waypoint, route, combatRange, canMove, selectGait, exitRoute)
					end)
				end
			end
		end
		return followNavigationRoute(atlas, actor, waypoint, route, combatRange, canMove, nil, exitRoute)
	end
	for attempt = 1, 2 do
		if canMove and not canMove(attempt > 1) then releaseKeys(); return false, WF_TARGET end
		actor:updateXYZ()
		if combatRange then waypoint:updateXYZ() end
		local route, reason, gap, planned = planRoute()
		local exitRoute
		if not route and gap and atlas.surfaceAt then
			local ok, entry, prefix = navigationQuery(planGapHandoff, atlas, actor, waypoint, wandering, replanning)
			if not ok then releaseKeys(); printf("Navigation handoff failed: %s\n", tostring(entry)); return false, WF_STUCK end
			if entry then
				local stage = CWaypoint(entry.X, entry.Z, entry.Y)
				stage.Type = combatRange and WPT_RUN or waypoint.Type
				printf("Entering mapped ground at X=%.2f, Z=%.2f.\n", stage.X, stage.Z)
				local arrived, failure
				if actor.withNavigationGait and distance(actor,stage) <= 4 then
					-- Running a single frame can carry us straight across a narrow path.
					arrived, failure = actor:withNavigationGait(function(selectGait)
						if not selectGait(true) then return false, WF_STUCK end
						return actor:moveNavigationHandoff(stage, stage.Type, function(position)
							local remaining = distance(position,stage)
							return remaining <= 4, remaining <= 1.5 and
								checkNavigation(atlas.surfaceAt, atlas, position, position.Y) ~= nil
						end, nil, canMove)
					end)
				else
					arrived, failure = actor:moveTo(stage, combatRange and true or nil, false, nil, .25, canMove)
				end
				if not arrived then return false, failure end
				if canMove and not canMove(true) then releaseKeys(); return false, WF_TARGET end
				actor:updateXYZ()
				if not checkNavigation(atlas.surfaceAt, atlas, actor, actor.Y) then return false, WF_STUCK end
				if combatRange then waypoint:updateXYZ() end
				route, reason, gap, planned = planRoute()
				if not route and gap and not replanning then
					ok, entry, prefix = navigationQuery(planGapHandoff, atlas, actor, waypoint, wandering)
					if not ok then releaseKeys(); printf("Navigation handoff failed: %s\n", tostring(entry)); return false, WF_STUCK end
				end
			end
			if prefix then route, exitRoute = prefix, true end
		end
		if not route then
			if gap and not replanning then return moveAcrossGap(reason) end
			releaseKeys()
			if gap and replanning then
				printf("Navigation paused: destination outside coverage on the new map.\n")
				yrest(500)
				return false, WF_NONE
			end
			if wandering and planned and (reason == "disconnected_tiles" or
				reason == "disconnected" or reason == "target_outside_mesh" or
				reason == "invalid_corridor" or reason == "outside_wander_area") then
				-- The next wander iteration samples another destination.
				yrest(100)
				return false, WF_NONE
			end
			printf("Navigation could not route to waypoint: %s\n", tostring(reason))
			return false, WF_STUCK
		end
		if wandering and attempt == 1 then
			local goal = route[#route]
			printf("Wandering to X=%.2f, Z=%.2f.\n", goal.X, goal.Z)
		end
		local arrived, failure = followRoute(route, exitRoute)
		if exitRoute and arrived then
			if canMove and not canMove(true) then releaseKeys(); return false, WF_TARGET end
			if not combatRange then return moveAcrossGap(reason) end
			waypoint:updateXYZ()
			if not checkNavigation(atlas.surfaceAt, atlas, waypoint, waypoint.Y or actor.Y) then
				return moveAcrossGap(reason)
			end
			arrived, failure = false, WF_STUCK
		end
		if combatRange and arrived then
			if not canMove() then releaseKeys(); return false, WF_TARGET end
			actor:updateXYZ()
			waypoint:updateXYZ()
			if distance(actor, waypoint) >= combatRange then
				-- A moving target can outrun both plans without the actor being stuck.
				if attempt == 2 and distance(waypoint, route[#route]) > 2.5 then
					releaseKeys()
					return false, WF_DIST
				end
				arrived, failure = false, WF_STUCK
			end
		end
		if arrived or failure ~= WF_STUCK then
			if combatRange and not arrived then releaseKeys() end
			return arrived, failure
		end
		releaseKeys()
		if attempt == 1 then yrest(250) end
	end
	return false, WF_STUCK
end

local function currentMap()
	local result, err = RoMScript("GetCurrentWorldMapID()", true)
	local id = tonumber(result)
	if err then return nil, nil, err end
	if id and id > 0 then return id end
	-- Mapless instances use the runtime zone. A zero during loading must
	-- never turn an ordinary waypoint into an unguarded direct move.
	if not isInGame() then return nil, nil, "loading" end
	local zone = getZoneId()
	if zone and zone > 0 and (id == -1 or zone == 304 or zone == 400) then
		return nil, zone
	end
	return nil, nil, "map unavailable"
end

local function settledMap()
	local previous, previousZone
	for _ = 1, 24 do
		local id, zone
		if isInGame() then id, zone = currentMap() end
		if (id or zone) and id == previous and zone == previousZone then return id, zone end
		previous, previousZone = id, zone
		yrest(250)
	end
end

function moveNavigationWaypoint(actor, waypoint, directory, combatRange, wandering, requireMesh)
	if type(directory) ~= "string" or directory == "" then
		if requireMesh then releaseKeys(); return false, WF_STUCK end
		return actor:moveTo(waypoint, nil, true)
	end
	local catalog, reason = profileCatalog(directory)
	if not catalog then
		printf("Navigation data could not be loaded: %s\n", tostring(reason))
		releaseKeys()
		return false, WF_STUCK
	end
	if not catalog.selectMap then
		return moveOnMap(actor, waypoint, catalog, combatRange, wandering, requireMesh)
	end

	local displayed, zoneID, lookupError = currentMap()
	-- A winding zone boundary can cross the same path several times.
	-- Bound both total work and repeated changes at the same position.
	local lastChange, stalled = nil, 0
	local maxChanges = 8
	for attempt = 1, maxChanges+1 do
		local houseType
		local residence = (displayed == 400 or zoneID == 400) and catalog.maps and
			catalog.maps[400] and catalog.maps[400].residence
		if residence then
			local ok, result, failure = pcall(RoMScript, houseQuery, true)
			if ok then houseType, lookupError = result, failure else lookupError = result end
		end
		local ok, atlas, reason = navigationQuery(catalog.selectMap, catalog, displayed, zoneID, houseType)
		-- A waypoint from another map may have unrelated coordinates here.
		-- Never fall back to a direct walk while replanning a transition.
		local meshOnly = requireMesh or residence
		local uncovered = ok and not atlas and not meshOnly and attempt == 1 and
			reason == "unmapped_game_map" and reason
		if lookupError or not ok or (not atlas and not uncovered) then
			releaseKeys()
			printf("Navigation could not select the current map: %s\n", tostring(lookupError or (ok and reason or atlas)))
			yrest(1000)
			return false, WF_NONE
		end

		-- Latch a transition until the old route and any gait override unwind.
		-- Poll the client macro between legs and at most once per second within a leg.
		local changed = false
		local lastRead = getTime and getTime()
		local function checkMap(force)
			if changed then return false end
			if not isInGame() then
				changed = true
			elseif force or (lastRead and deltaTime(getTime(), lastRead) >= 1000) then
				local id, zone, err = currentMap()
				changed = err ~= nil or id ~= displayed or zone ~= zoneID
				lastRead = getTime and getTime()
			end
			return not changed
		end
		local arrived, failure = moveOnMap(actor, waypoint, atlas, combatRange, wandering,
			meshOnly, checkMap, uncovered, attempt > 1)
		if checkMap(arrived or failure == WF_STUCK) then return arrived, failure end
		releaseKeys()
		-- Target addresses, wander centers and portal stages belong to the old map.
		if combatRange then return false, WF_TARGET end
		if requireMesh or wandering or residence or attempt > maxChanges then return false, WF_NONE end
		displayed, zoneID = settledMap()
		if not displayed and not zoneID then return false, WF_NONE end
		actor:checkAddress()
		actor:updateXYZ()
		if lastChange and distance(actor,lastChange) < 1 then
			stalled = stalled + 1
			if stalled >= 2 then return false, WF_NONE end
		else
			lastChange, stalled = {X=actor.X,Y=actor.Y,Z=actor.Z}, 0
		end
		printf("Navigation map changed. Replanning on %s.\n", tostring(displayed or zoneID))
	end
end

function moveNavigationPortal(actor, directory, name, waypointType)
	local ok, catalog = pcall(loadNavigationCatalog, directory)
	local portal = ok and catalog.portals and catalog.portals[name]
	if not portal then return false, "unknown_navigation_portal" end
	local source = tonumber((RoMScript("GetCurrentWorldMapID()", true)))
	if not source or source <= 0 then source = settledMap() end
	if source ~= portal.from then
		return false, "wrong_portal_source_map"
	end
	local stage = portal.staging
	local crossing = portal.trigger
	local approach = CWaypoint(stage.X, stage.Z, stage.Y)
	approach.Type = waypointType or WPT_RUN
	actor:updateXYZ()
	if not portal.npc or distance(actor,stage) > 2 or actor:getMovement() ~= 0 then
		local arrived, reason = moveNavigationWaypoint(actor, approach, directory, nil, nil, true)
		if not arrived then return false, reason end
		actor:updateXYZ()
	end
	if distance(actor,stage) > 2 or actor:getMovement() ~= 0 then
		return false, "invalid_portal_approach"
	end
	if portal.npc then
		local npc = actor:findNearestNameOrId(portal.npc.id, nil, function(_, object)
			return object.Type == PT_NPC
		end)
		if not npc or distance(actor,npc) > 35 then return false, "portal_npc_out_of_range" end
		RoMCode("CloseWindows()")
		if not actor:target_NPC(npc.Id) then return false, "portal_npc_unavailable" end
		local count = tonumber((RoMScript("GetNumSpeakOption()", true))) or 0
		local selected
		for i = 1, count do
			local option = RoMScript("GetSpeakOption(" .. i .. ")", true)
			-- The English Gate dialog also uses the shorter Class Hall wording.
			if option == portal.npc.option or (name == "varanas-gates-to-class" and
				portal.npc.id == 110755 and option == "I want transport to Varanas Class Hall") then
				selected = ChoiceOptionByName(option)
				break
			end
		end
		if not selected then
			RoMCode("CloseWindows()")
			return false, "portal_option_unavailable"
		end
	else
		if distance(stage.X,stage.Z,crossing.X,crossing.Z) > 15 then
			return false, "invalid_portal_approach"
		end
		local trigger = CWaypoint(crossing.X, crossing.Z)
		trigger.Type = approach.Type
		local function onApproach()
			return isInGame() and distance(actor,stage) <= 17
		end
		local moved, failure = pcall(actor.moveTo,actor,trigger,true,nil,nil,1,onApproach)
		releaseKeys()
		if not moved and isInGame() then return false, failure end
	end
	local previous, failure, atArrival
	for _ = 1, 24 do
		local mapID
		if isInGame() then mapID = tonumber((RoMScript("GetCurrentWorldMapID()", true))) end
		local arrived = false
		if mapID == portal.to then
			actor:checkAddress()
			actor:updateXYZ()
			if portal.from ~= portal.to or distance(actor,stage) > 50 then
				arrived = distance(actor,portal.arrival) <= 3 and actor:getMovement() == 0
				if arrived and atArrival then return true, WF_NONE end
				failure = "unexpected_portal_arrival"
			end
		elseif mapID and mapID > 0 and mapID ~= portal.from and mapID == previous then
			return false, "wrong_portal_destination_map"
		end
		previous, atArrival = mapID, arrived
		yrest(500)
	end
	return false, failure or "portal_transition_timeout"
end
