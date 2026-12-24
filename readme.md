# RoM-Bot

RoM-Bot is a C++ and Lua-powered simplistic bot for Runes of Magic.
This project is intended for learning and research; you should expect to
dig into the code and configure things rather than simply click some buttons.

# Setup

1. Download and extract [MicroMacro](https://solarstrike.net/project/micromacro)
2. Download and extract the [RoM-bot scripts](https://github.com/SolarStrike-Software/rom-bot/archive/refs/heads/master.zip) to `micromacro/scripts`
    - If you did this correctly, you should see this file as `micromacro/scripts/rom-bot/readme.md`
3. Create a copy of `profiles/Default.xml`. Name it after your character instead of 'Default'
    - Example: If your character is named "Bob", name this file `Bob.xml` and place it in the `profiles` folder.
4. Modify your character profile -- modify the options to your liking, add skills, etc.
5. Copy `ingamefunctions`, `#d303Fix`, `TooltipIds`, and `UltimateMailMod` from `micromacro/scripts/rom-bot/devtools/` to `.../RunesOfMagic/interface/addons/`
    - If the `interface` or `addons` directories don't exist, you may have to create them.
    - Use whichever folder you installed ROM to. Example: `C:\Program Files (x86)\GameforgeClient\Games\RunesOfMagic\interface\addons`
6. Open `micromacro.exe` and try entering this command: `rom-bot/bot`
    - If all is set up correctly, the bot should start up and prompt you for more details

# Local navmesh builder

Map extraction is optional. Existing profiles, ordinary waypoints, wander and
combat work without running the builder. Navigation is off by default.

To try map-based routing, double-click [bin/rombot-navmesh.exe](devtools/navmesh-builder/README.md).
It looks for Steam and Gameforge installations. Choose your game folder and
confirm the build. Allow about 70 GB and 45 minutes for all available maps
(the default), or choose the smaller regional build covering the Howling
Mountains, Silverspring and Varanas. Set `NAVIGATION_ENABLED` to `true` in your
profile and restart the bot after installing or changing map data. Check the
startup message for the selected maps or a fallback to ordinary movement.

# Unit tests

At the MicroMacro prompt, run `rom-bot/test`. You can also run `lua test.lua`
from the RoM-Bot directory with standalone Lua 5.1. The suite runs without
a Runes of Magic client or a character profile.

Each suite in `tests/` registers named cases with `test(name, function)`.
Add new suite names to the list in `test.lua`. Use `loadProject(stubs, ...)`
to load the project files under test in a fresh Lua environment and supply
stubs for host calls. The runner prints a pass/fail summary and raises an
error if a test fails.

# Updating

## Use the updater tool
The easiest approach is to simply run the `rombot_updater.exe`. This will
automatically update all of your RoM-Bot files.
Back up edits to bundled files such as `profiles/Default.xml` first. The
updater replaces files with matching names. Keep your own profiles and
waypoints under unique filenames. Generated map folders are separate from
the update.

## Do it manually
Alternatively, you can always download a fresh copy of the latest RoM-Bot scripts
[as a .zip package](https://github.com/SolarStrike-Software/rom-bot/archive/refs/heads/master.zip).
Extract, then copy and paste these files over top of your existing RoM-Bot
scripts; **Overwrite all files**.

## Update over Git
If you have `git` installed, you may use the command `rom-bot/gitupdate` to attempt to merge local changes with upstream.
