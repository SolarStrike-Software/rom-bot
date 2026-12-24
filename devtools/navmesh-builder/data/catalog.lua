return {
	version = 1,
	maps = {
		[1] = {atlas="world"},
		[2] = {atlas="world"},
		[10000] = {atlas="world"},
		[301] = {floor="terrain-refined/fungus-garden.lua"},
	},
	runtimeZones = {
		[304] = {floor="terrain-refined/millers-ranch-integrated.lua"},
	},
	portals = {
		["varanas-gates-to-class"] = {
			from=2, to=10000,
			staging={X=2757.9885,Y=54.2282,Z=956.0162},
			arrival={X=5267,Y=60.1262,Z=-3901},
			npc={id=110755,option="Please transport me to the Class Hall"},
		},
		["varanas-class-to-gates"] = {
			from=10000, to=2,
			staging={X=5267,Y=60.1262,Z=-3901},
			arrival={X=2757.9885,Y=54.2282,Z=956.0162},
			npc={id=110922,option="I want to transport to Varanas Gates"},
		},
		["varanas-plaza-to-east"] = {
			from=10000, to=10000,
			staging={X=4745,Y=115.73,Z=-1968},
			arrival={X=4472,Y=52.6105,Z=-35},
			npc={id=110726,option="I want transport to Lower City East of Varanas"},
		},
		["varanas-east-to-guild"] = {
			from=10000, to=10000,
			staging={X=4472,Y=52.6105,Z=-35},
			arrival={X=6372,Y=60.118,Z=-3106},
			npc={id=110727,option="I want to be transported to the Varanas Guild Hall"},
		},
		["varanas-guild-to-plaza"] = {
			from=10000, to=10000,
			staging={X=6372,Y=60.118,Z=-3106},
			arrival={X=4745,Y=115.73,Z=-1968},
			npc={id=110561,option="I want transport to Varanas Central Plaza"},
		},
		["varanas-class-to-guild"] = {
			from=10000, to=10000,
			staging={X=5267,Y=60.1262,Z=-3901},
			arrival={X=6372,Y=60.118,Z=-3106},
			npc={id=110922,option="I want to be transported to the Varanas Guild Hall"},
		},
		["varanas-guild-to-class"] = {
			from=10000, to=10000,
			staging={X=6372,Y=60.118,Z=-3106},
			arrival={X=5267,Y=60.1262,Z=-3901},
			npc={id=110561,option="I want transport to Varanas Class Hall"},
		},
		["varanas-guild-to-wisdom"] = {
			from=10000, to=10000,
			staging={X=6372,Y=60.118,Z=-3106},
			arrival={X=6922,Y=58.543,Z=-2496},
			npc={id=110561,option="I want to transport to the Hall of the Eye of Wisdom"},
		},
		["varanas-wisdom-to-guild"] = {
			from=10000, to=10000,
			staging={X=6922,Y=58.543,Z=-2496},
			arrival={X=6372,Y=60.118,Z=-3106},
			npc={id=111339,option="I want to be transported to the Varanas Guild Hall"},
		},
		["varanas-class-to-west"] = {
			from=10000, to=10000,
			staging={X=5267,Y=60.1262,Z=-3901},
			arrival={X=2908,Y=56.9637,Z=-798},
			npc={id=110922,option="I want transport to Lower City West of Varanas"},
		},
		["varanas-west-to-plaza"] = {
			from=10000, to=10000,
			staging={X=2908,Y=56.9637,Z=-798},
			arrival={X=4745,Y=115.73,Z=-1968},
			npc={id=110728,option="I want transport to Varanas Central Plaza"},
		},
		["fungus-enter"] = {
			from=1, to=301,
			staging={X=-2110.0947,Y=145.5260,Z=-7227.1318},
			trigger={X=-2117.6,Z=-7228.8},
			arrival={X=1114,Y=-1.0266,Z=1075},
		},
		["fungus-exit"] = {
			from=301, to=1,
			staging={X=1050,Y=-.01112,Z=1022},
			trigger={X=1040,Z=1018},
			arrival={X=-1953.0001,Y=191.4655,Z=-7700},
		},
	},
}
