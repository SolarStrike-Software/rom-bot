-- Counterclockwise triangles in X/Z, indexed into a shared XYZ vertex
-- array. An entire shared edge connects two floors; a shared point does not.
local epsilon = 1e-7
local cellSize = 16
local maxCell = 2^52
local empty = {}

local function side(a, b, p)
	return (b.X - a.X) * (p.Z - a.Z) - (b.Z - a.Z) * (p.X - a.X)
end

local function point(p)
	if type(p) ~= "table" then return false end
	for _, axis in ipairs({"X", "Y", "Z"}) do
		local value = p[axis]
		if type(value) ~= "number" or not (math.abs(value) < math.huge) then
			return false
		end
	end
	return true
end

local function surfaceY(poly, p)
	local a, b, c = poly[1], poly[2], poly[3]
	local area = side(a, b, c)
	return a.Y + ((b.Y - a.Y) * side(a, p, c) +
		(c.Y - a.Y) * side(a, b, p)) / area
end

local function locate(polys, p)
	local matches = {}
	for _, index in ipairs(navigationMeshCandidates(polys, p)) do
		local poly = polys[index]
		local inside = math.abs(surfaceY(poly, p) - p.Y) <= epsilon
		if side(poly[1], poly[2], p) < -epsilon or side(poly[2], poly[3], p) < -epsilon or
			side(poly[3], poly[1], p) < -epsilon then inside = false end
		if inside then matches[index] = true end
	end
	return matches
end

-- Clip the projected segment against each polygon and follow only shared edges
-- crossed by the segment. Heights are checked at the endpoints, and the route
-- follows the continuous walkable surface between them.
local function clear(polys, a, b, starts, goals)
	local intervals = {}
	local function interval(index)
		local known = intervals[index]
		if known ~= nil then return known end
		local poly = polys[index]
		local first, last = 0, 1
		for i = 1, 3 do
			local v, w = poly[i], poly[i % 3 + 1]
			local from, to = side(v, w, a), side(v, w, b)
			if from < -epsilon and to < -epsilon then
				first, last = 1, 0
				break
			elseif from < -epsilon then
				first = math.max(first, from / (from - to))
			elseif to < -epsilon then
				last = math.min(last, from / (from - to))
			end
		end
		local result = first <= last and {first, last} or false
		intervals[index] = result
		return result
	end
	local queue, entry = {}, {}
	for i in pairs(starts) do
		queue[#queue + 1], entry[i] = i, 0
	end
	local head = 1
	while queue[head] do
		local i = queue[head]
		head = head + 1
		local here = interval(i)
		if goals[i] and here and here[2] >= 1 - epsilon then return true end
		local poly = polys[i]
		for edge = 7, #poly, 3 do
			local j = poly[edge]
			local there = here and interval(j)
			if here and there then
				local crossing = math.max(entry[i], there[1])
				local limit = math.min(here[2], there[2])
				local v, w = poly[edge + 1], poly[edge + 2]
				local from, to = side(v, w, a), side(v, w, b)
				if math.abs(from - to) > epsilon then
					local t = from / (from - to)
					if t >= crossing - epsilon then crossing = math.max(t, crossing)
					else limit = -1 end
				elseif math.abs(from) > epsilon then
					limit = -1
				end
				local x, z = a.X + crossing * (b.X - a.X), a.Z + crossing * (b.Z - a.Z)
				if crossing <= limit + epsilon and
					x >= math.min(v.X, w.X) - epsilon and x <= math.max(v.X, w.X) + epsilon and
					z >= math.min(v.Z, w.Z) - epsilon and z <= math.max(v.Z, w.Z) + epsilon and
					(not entry[j] or crossing < entry[j] - epsilon) then
					queue[#queue + 1], entry[j] = j, crossing
				end
			end
		end
	end
	return false
end

local function centerDistance(poly, x, y, z)
	local dx, dy, dz = poly[4] - x, poly[5] - y, poly[6] - z
	return math.sqrt(dx*dx + dy*dy + dz*dz)
end

local function corridor(polys, start, target, starts, goals, weight)
	local costs, scores, parentFaces, parentEdges = {}, {}, {}, {}
	local heap, positions, size = {}, {}, 0
	local closed = weight > 1 and {}
	local expanded = 0
	local function before(a, b)
		return scores[a] < scores[b] or (scores[a] == scores[b] and a < b)
	end
	local function push(face, cost)
		costs[face] = cost
		scores[face] = cost + weight * centerDistance(polys[face], target.X, target.Y, target.Z)
		local index = positions[face]
		if not index then
			size = size + 1
			index = size
		end
		while index > 1 do
			local parent = math.floor(index / 2)
			local above = heap[parent]
			if not before(face, above) then break end
			heap[index], positions[above] = above, index
			index = parent
		end
		heap[index], positions[face] = face, index
	end
	local function pop()
		local face, tail = heap[1], heap[size]
		heap[size], positions[face] = nil, nil
		size = size - 1
		if size == 0 then return face end
		local index = 1
		while 2 * index <= size do
			local child = 2 * index
			if child < size and before(heap[child + 1], heap[child]) then child = child + 1 end
			local below = heap[child]
			if not before(below, tail) then break end
			heap[index], positions[below] = below, index
			index = child
		end
		heap[index], positions[tail] = tail, index
		return face
	end
	for i in pairs(starts) do
		push(i, centerDistance(polys[i], start.X, start.Y, start.Z))
	end
	while size > 0 do
		local face = pop()
		if goals[face] then
			local portals = {}
			while parentFaces[face] do
				local edge = parentEdges[face]
				face = parentFaces[face]
				local poly = polys[face]
				portals[#portals + 1] = {left=poly[edge + 1], right=poly[edge + 2]}
			end
			for i = 1, math.floor(#portals / 2) do
				local j = #portals - i + 1
				portals[i], portals[j] = portals[j], portals[i]
			end
			return portals
		end
		if closed then
			-- Bound the speculative search before retrying with ordinary A*.
			expanded = expanded + 1
			if expanded >= 4096 then return nil end
			closed[face] = true
		end
		local poly = polys[face]
		for edge = 7, #poly, 3 do
			local nextFace = poly[edge]
			if not closed or not closed[nextFace] then
				local cost = costs[face] + centerDistance(polys[nextFace], poly[4], poly[5], poly[6])
				if not costs[nextFace] or cost < costs[nextFace] then
					parentFaces[nextFace], parentEdges[nextFace] = face, edge
					push(nextFace, cost)
				end
			end
		end
	end
end

local function funnel(portals, start, target)
	portals[#portals + 1] = {left = target, right = target}
	local result = {}
	local apex, left, right = start, start, start
	local leftIndex, rightIndex, i = 0, 0, 1
	while i <= #portals do
		local edge = portals[i]
		local turn, turnIndex
		if side(apex, right, edge.right) >= 0 then
			if apex == right or side(apex, left, edge.right) < 0 then
				right, rightIndex = edge.right, i
			else
				turn, turnIndex = left, leftIndex
			end
		end
		if not turn and side(apex, left, edge.left) <= 0 then
			if apex == left or side(apex, right, edge.left) > 0 then
				left, leftIndex = edge.left, i
			else
				turn, turnIndex = right, rightIndex
			end
		end
		if turn then
			result[#result + 1] = turn
			apex, left, right = turn, turn, turn
			leftIndex, rightIndex = turnIndex, turnIndex
			i = turnIndex
		end
		i = i + 1
	end
	if result[#result] ~= target then result[#result + 1] = target end
	return result
end

function navigationMeshCandidates(polys, point, radius)
	radius = radius or 0
	local left = math.floor((point.X - radius) / cellSize)
	local right = math.floor((point.X + radius) / cellSize)
	local bottom = math.floor((point.Z - radius) / cellSize)
	local top = math.floor((point.Z + radius) / cellSize)
	if math.max(math.abs(left), math.abs(right), math.abs(bottom), math.abs(top)) >= maxCell then
		return polys.wide
	end
	if left == right and bottom == top and #polys.wide == 0 then
		local row = polys.cells[left]
		return row and row[bottom] or empty
	end
	local candidates, seen = {}, {}
	for _, index in ipairs(polys.wide) do
		candidates[#candidates + 1] = index
	end
	for x = left, right do
		local row = polys.cells[x]
		if row then
			for z = bottom, top do
				for _, index in ipairs(row[z] or empty) do
					if not seen[index] then
						seen[index] = true
						candidates[#candidates + 1] = index
					end
				end
			end
		end
	end
	return candidates
end

local function indexFace(polys, index, a, b, c, area)
	local minX, maxX = math.min(a.X, b.X, c.X), math.max(a.X, b.X, c.X)
	local minZ, maxZ = math.min(a.Z, b.Z, c.Z), math.max(a.Z, b.Z, c.Z)
	-- A side test admits barycentric weights down to -epsilon / area.
	-- Expand the box enough to keep those tolerated hits across cell boundaries.
	local scale = 2 * epsilon / area
	local padX, padZ = (maxX - minX) * scale + epsilon, (maxZ - minZ) * scale + epsilon
	local left, right = math.floor((minX - padX) / cellSize), math.floor((maxX + padX) / cellSize)
	local bottom, top = math.floor((minZ - padZ) / cellSize), math.floor((maxZ + padZ) / cellSize)
	if math.max(math.abs(left), math.abs(right), math.abs(bottom), math.abs(top)) >= maxCell or
		(right - left + 1) * (top - bottom + 1) > 256 then
		polys.wide[#polys.wide + 1] = index
		return
	end
	for x = left, right do
		local row = polys.cells[x]
		if not row then row = {}; polys.cells[x] = row end
		for z = bottom, top do
			local cell = row[z]
			if not cell then cell = {}; row[z] = cell end
			cell[#cell + 1] = index
		end
	end
end

function prepareNavigationMesh(mesh, includeRoots)
	local polys, edges, validVertices = {cells = {}, wide = {}}, {}, {}
	if type(mesh) ~= "table" or type(mesh.vertices) ~= "table" or
		type(mesh.triangles) ~= "table" then return nil end
	local function vertex(id)
		if type(id) ~= "number" then return nil end
		local v = mesh.vertices[id]
		if validVertices[id] then return v end
		if not point(v) then return nil end
		validVertices[id] = true
		return v
	end
	local roots = includeRoots and {}
	local function root(index)
		while roots[index] ~= index do
			roots[index] = roots[roots[index]]
			index = roots[index]
		end
		return index
	end
	for index, triangle in ipairs(mesh.triangles) do
		if type(triangle) ~= "table" or #triangle ~= 3 then return nil end
		local a, b, c = vertex(triangle[1]), vertex(triangle[2]), vertex(triangle[3])
		if not a or not b or not c then return nil end
		local area = side(a, b, c)
		if not (area > epsilon and area < math.huge) then return nil end
		-- Vertices, center coordinates, then triples of neighboring face and
		-- oriented edge endpoints. A flat array keeps cached tiles compact.
		local poly = {a, b, c, (a.X + b.X + c.X) / 3, (a.Y + b.Y + c.Y) / 3,
			(a.Z + b.Z + c.Z) / 3}
		polys[index] = poly
		if roots then roots[index] = index end
		indexFace(polys, index, a, b, c, area)
		for i, u in ipairs(triangle) do
			local v = triangle[i % 3 + 1]
			local lo, hi = math.min(u, v), math.max(u, v)
			local row = edges[lo]
			if not row then row = {}; edges[lo] = row end
			local other = row[hi]
			if other then
				if other.paired or other.from ~= v then return nil end
				other.paired = true
				-- Keep the baker's union order and zero-based component IDs.
				if roots then roots[root(index)] = root(other.index) end
				local left, right = mesh.vertices[v], mesh.vertices[u]
				local neighbor = polys[other.index]
				local currentEdge, otherEdge = #poly, #neighbor
				poly[currentEdge + 1], poly[currentEdge + 2], poly[currentEdge + 3] = other.index, left, right
				neighbor[otherEdge + 1], neighbor[otherEdge + 2], neighbor[otherEdge + 3] = index, right, left
			else
				row[hi] = {from = u, index = index}
			end
		end
	end
	if roots then
		-- Resolve all parents before converting to zero-based IDs.
		for index in ipairs(roots) do roots[index] = root(index) end
		for index, parent in ipairs(roots) do roots[index] = parent - 1 end
	end
	return polys, roots
end

local function corridorRoute(polys, start, target, starts, goals, weight)
	local portals = corridor(polys, start, target, starts, goals, weight)
	if not portals then return nil, "disconnected" end

	local candidates = funnel(portals, start, target)
	local route, current, from, index = {}, start, starts, 1
	while index <= #candidates do
		local found = false
		for i = #candidates, index, -1 do
			local landing = locate(polys, candidates[i])
			if clear(polys, current, candidates[i], from, landing) then
				current, from, index = candidates[i], landing, i + 1
				route[#route + 1], found = current, true
				break
			end
		end
		if not found then return nil, "invalid_corridor" end
	end
	return route
end

function findPreparedNavigationPath(polys, start, target, directOnly, weight)
	if not point(start) or not point(target) then return nil, "invalid_point" end
	if not polys then return nil, "invalid_mesh" end
	local starts, goals = locate(polys, start), locate(polys, target)
	if not next(starts) then return nil, "start_outside_mesh" end
	if not next(goals) then return nil, "target_outside_mesh" end
	if clear(polys, start, target, starts, goals) then return {target} end
	if directOnly then return nil, "blocked_segment" end
	if type(weight) ~= "number" or not (weight > 1 and weight <= 2) then weight = 1 end
	local route, reason = corridorRoute(polys, start, target, starts, goals, weight)
	if not route and weight > 1 then
		return corridorRoute(polys, start, target, starts, goals, 1)
	end
	return route, reason
end

-- Callers that supply mutable, standalone meshes get a fresh preparation.
function findNavigationPath(mesh, start, target, directOnly)
	if not point(start) or not point(target) then return nil, "invalid_point" end
	return findPreparedNavigationPath(prepareNavigationMesh(mesh), start, target, directOnly)
end

-- Return the two routes on either side of a surveyed, colocated transfer.
function findNavigationTransferPath(source, destination, start, target, entry, exit)
	if not point(entry) or not point(exit) or entry.X ~= exit.X or entry.Z ~= exit.Z or
		math.abs(entry.Y - exit.Y) > .02 then
		return nil, "invalid_transfer"
	end
	local first, reason = findNavigationPath(source, start, entry)
	if not first then return nil, reason end
	local second, failure = findNavigationPath(destination, exit, target)
	if not second then return nil, failure end
	return {{mesh = source, waypoints = first}, {mesh = destination, waypoints = second}}
end
