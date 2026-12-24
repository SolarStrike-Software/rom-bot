-- Verify the staged world catalog and sampled routes in its new map areas.
dofile("navigation.lua")
dofile("navigation_routes.lua")

function distance(a,b)
	return math.sqrt((a.X-b.X)^2+(a.Y-b.Y)^2+(a.Z-b.Z)^2)
end

local function p(x,y,z) return {X=x,Y=y,Z=z} end
local folder = assert(arg[1], "Expected the world catalog directory")
local catalog = loadNavigationCatalog(folder)
local worldDirectory = folder .. "/" .. assert(catalog.maps[2].atlas)
local releaseDirectory = worldDirectory:match("^(.*)/[^/]+$")
local world = assert(catalog:selectMap(1))
assert(catalog:selectMap(2) == world and catalog:selectMap(10000) == world)
assert(catalog:selectMap(301) ~= world)
assert(catalog:selectMap(-1,304) ~= world)

local function roundTrip(label, a, b)
	local out, back = assert(world:route(a,b)), assert(world:route(b,a))
	assert(distance(out[#out],b) < 2 and distance(back[#back],a) < 2)
	print(label, #out, #back)
	return out, back
end

local function crossing(label, area, a, b)
	local out, back = roundTrip(label,a,b)
	for _, route in ipairs({out,back}) do
		local used = false
		for _, point in ipairs(route) do
			used = used or point.waterfallDestination == area
		end
		assert(used, "Expected the measured bridge handoff for " .. label)
	end
end

roundTrip("Silverspring boundary road", p(-619.622498,-57.707237,-1727.896484), p(697,23.6,-361))
local fenceWest, fenceEast = p(-542.1926,-58.0547,-1479.5876), p(-466.7896,-46.5325,-1463.5282)
local aroundFence, backAroundFence = roundTrip("Silverspring fence south bypass",fenceWest,fenceEast)
for _, route in ipairs({aroundFence,backAroundFence}) do
	local passedSouth = false
	for _, step in ipairs(route) do
		if step.X >= -505 and step.X <= -484 and step.Z < -1479 then passedSouth = true end
	end
	assert(passedSouth, "Expected the measured south side of the Silverspring fence")
end
assert(not world:route(fenceWest,p(-495.2461,-52.6473,-1457.3636)))
crossing("Silverspring wooden bridge", "silverspring-wooden-bridge", p(697,23.6,-361), p(1079,35.92,637))
assert(not world:route(p(697,23.6,-361),p(856,-14,96)))
local ridge = p(-6241.33333,536.76408,4094.66667)
roundTrip("Aslan Valley chart ridge above translated water", ridge, p(-6238.66667,535.4027,4093.33333))
assert(not world:route(ridge,p(-6238.66667,523,4093.33333)))
roundTrip("Silverspring Varanas foothill road", p(1079,35.92,637), p(2578,41.73,1011))
crossing("Varanas gate bridge", "varanas-gate-bridge",p(2303,1.28,1134),p(3397.33333,44.89302,-146.66667))
roundTrip("Varanas bridge to gates transporter",p(2739.9962,53.1902,955.9379),p(2757.9885,54.2282,956.0162))
roundTrip("Varanas bridge deck sample",p(3373,44.89,-47),p(3397.33333,44.89302,-146.66667))
local deck = p(3381.1731,44.893,-59.4166)
local lowerCity = p(3364.9875,53.3875,-515.4817)
roundTrip("Varanas Lower City West entrance terrace",lowerCity,p(3361.33333,53.38741,-514.66667))
roundTrip("Varanas Lower City West transporter to street",p(2908,56.9637,-798),p(3039.6973,53.4033,-834.9788))
local westRoad = p(3699.801,44.1335,-659.8256)
roundTrip("Varanas Lower City West street level",lowerCity,westRoad)
local groundChoice = assert(world:route(lowerCity,{X=westRoad.X,Z=westRoad.Z}))
assert(math.abs(groundChoice[#groundChoice].Y-westRoad.Y) < .25)
assert(not world:route(lowerCity,p(westRoad.X,53.3874,westRoad.Z)))
roundTrip("Varanas Lower City West and the Wishing Well",westRoad,p(4020.23,47.6,-955.25))
local westStairFoot = p(3663.5447,53.3873,-1043.389)
local westStairTop
for _, station in ipairs(dofile(worldDirectory .. "/areas/varanas-west-main-stairs-stations.lua")) do
	if station.continuous then westStairTop = station end
end
assert(westStairTop)
local westUp, westDown = roundTrip("Varanas Lower City West main staircase",westStairFoot,westStairTop)
for _, leg in ipairs({{westStairFoot,westUp},{westStairTop,westDown}}) do
	local landing = leg[2][#leg[2]]
	assert(landing.waterfallContinuous and landing.waterfallWalking == false)
	local clear, arrived = world:waterfallLeg(leg[1],landing)
	assert(clear and not arrived, "Expected the verified continuous stair flight")
end
roundTrip("Varanas bridge to lower city",deck,lowerCity)
roundTrip("Silverspring foothill to lower city",p(2578,41.73,1011),lowerCity)
assert(world:route(deck,p(3395,44.9432,-164.5163)))
assert(not world:route(deck,p(3395,0,-164.5163)))
roundTrip("Varanas upper city floor",p(4480,103.1,-2059),p(4718.66667,102.07729,-2285.33333))
local plaza = p(4745,115.73,-1968)
roundTrip("Varanas Central Plaza to Auction House",plaza,p(4993.2964,103.0557,-1811.9674))
roundTrip("Varanas Central Plaza to bank",plaza,p(4562.499,103.0557,-2201.969))
assert(not world:route(plaza,p(4745,102.077,-1968)))
local manifest = dofile(worldDirectory .. "/manifest.lua")
local drawbridge = "silverspring-north-drawbridge"
assert(manifest.areas[drawbridge], "Missing Dorian's Farm northern drawbridge")
local function drawbridgeTrip(label, start, destination)
	local out, back = roundTrip(label,start,destination)
	for _, route in ipairs({out,back}) do
		local used = false
		for _, step in ipairs(route) do
			used = used or step.groundSurface == drawbridge
		end
		assert(used, "Expected the northern drawbridge deck")
	end
end
local farmRoad = p(2552,-12.341,5961)
drawbridgeTrip("Dorian's Farm northern drawbridge",farmRoad,p(3715,28.544,6908))
local belowDeck, why = world:route(farmRoad,p(3600.23,-20,6760.96))
assert(not belowDeck and why == "unmapped_endpoint", "Expected the point below the drawbridge to be unmapped")
local silverspringCoverage = io.open(releaseDirectory .. "/geometry/2/coverage.tsv", "r")
if silverspringCoverage then
	silverspringCoverage:close()
	drawbridgeTrip("Silverspring foothill road to the far north road",p(2303,1.312,1134),p(3908,-21.072,7612))
end
if manifest.areas["varanas-west-upper-entry"] then
	local toPlaza, toWest = roundTrip("Varanas Lower City West and Central Plaza",p(3662.95,53.3874,-1037),plaza)
	for _, route in ipairs({toPlaza,toWest}) do
		local ranStairs = {}
		for _, step in ipairs(route) do
			if step.waterfallContinuous and step.waterfallWalking == false then ranStairs[step.waterfallSurface] = true end
		end
		assert(ranStairs["varanas-west-main-stairs"] and ranStairs["varanas-west-plaza-first-flight"] and
			ranStairs["varanas-west-plaza-crest"] and ranStairs["varanas-plaza-west-flight"])
	end
	if manifest.areas["varanas-west-upper-walkway-bend"].centerline then
		local bendStop = p(3580.5171,102.0778,-1617.7513)
		local resumed = assert(world:route(bendStop,plaza))
		assert(resumed[1].waterfallSurface == "varanas-west-upper-walkway-bend")
		assert(world:waterfallLeg(bendStop,resumed[1],resumed[2]), "Expected measured approach from the live bend stop")
	end
end
if manifest.areas["varanas-west-stair-apron-link"] then
	roundTrip("Varanas Lower City West road and staircase apron",westRoad,p(3662.9307,53.3873,-1036.3313))
	roundTrip("Varanas bridge and Central Plaza",deck,plaza)
end
if manifest.areas["varanas-west-bareve-link"] then
	roundTrip("Varanas Lower City West transporter and entrance terrace",p(2908,56.9637,-798),lowerCity)
end
if manifest.areas["varanas-admin-plaza-walk"] then
	local classArrival = p(5267,60.1262,-3901)
	local toAdmin, toPlaza = roundTrip("Varanas Central Plaza and Administration",plaza,classArrival)
	for _, route in ipairs({toAdmin,toPlaza}) do
		local ranStairs = {}
		for _, step in ipairs(route) do
			if step.waterfallContinuous and step.waterfallWalking == false then ranStairs[step.waterfallSurface] = true end
		end
		assert(ranStairs["varanas-admin-opening-step"] and ranStairs["varanas-admin-plaza-flight"])
	end
end
roundTrip("Lower City East arrival and courtyard",p(4472,52.6105,-35),p(4502.9785,52.3790,33.9823))
roundTrip("Lower City East streets",p(4472,52.6105,-35),p(4517,53.3873,270.94))
if manifest.areas["varanas-east-tailoring"] then
	local tailor = p(4539.6108,61.5044,220.1034)
	roundTrip("Lower City East Tailoring Shop",p(4472,52.6105,-35),tailor)
	assert(not world:route(tailor,p(tailor.X,39,tailor.Z)))
end
if manifest.areas["varanas-east-cooking"] then
	local cooking = p(4764.6392,58.6536,-40.5419)
	roundTrip("Lower City East Cooking Shop",p(4472,52.6105,-35),cooking)
	assert(not world:route(cooking,p(cooking.X,39,cooking.Z)))
end
roundTrip("Varanas Guild Hall entrance",p(6372,60.118,-3106),p(6364.0093,60.118,-3050.0676))
assert(not world:route(p(6372,60.118,-3106),p(6359.3027,60.1142,-3043.3113)))
if manifest.areas["varanas-guild-public-hall"] then
	local arrival = p(6372.0923,60.118,-3106.644)
	roundTrip("Varanas Guild Hall sign approach",arrival,p(6341.1694,60.1100,-2934.7229))
	assert(not world:route(arrival,p(6349.1118,60.1087,-2930.4351)))
end
roundTrip("Varanas Eye of Wisdom landing and desk",p(6922,58.543,-2496),p(6720.85,50.6704,-2512))
roundTrip("Varanas Class Hall arrival",p(5267,60.1262,-3901),p(5198.9995,60.1282,-3763.0259))
local airship = p(4425.45,102.0543,-3695.42)
local classHall = p(5266.5,60.1262,-3900.17)
local toAirship, toClassHall = roundTrip("Varanas Class Hall and Airship Landing",classHall,airship)
for _, route in ipairs({toAirship,toClassHall}) do
	local ranStairs = {}
	for _, step in ipairs(route) do
		if step.waterfallContinuous and step.waterfallWalking == false then
			ranStairs[step.waterfallSurface] = true
		end
	end
	assert(ranStairs["varanas-admin-airship-approach"] and ranStairs["varanas-airship-main-stairs"])
end
assert(not world:route(classHall,p(airship.X,49.51,airship.Z)))
assert(not world:route(p(3373,44.89,-47),p(3373,-45,-47)))
print("Map selection, connected samples and submerged target rejection passed")
