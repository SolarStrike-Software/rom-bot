# RoMBot navmesh builder

Double-click [bin/rombot-navmesh.exe](../../bin/) on 64-bit Windows. Choose **all available maps** (the default) or the regional build. Allow about 70 GB of free space and 45 minutes for all maps. Time and disk usage vary by system. The game can stay closed. Avoid patching the game during a build.

The builder looks for Steam libraries and Gameforge installations registered with Windows. If several copies are found, choose one by number or paste the path to the folder containing `Client.exe`. If none are found, enter that folder manually. Check the game path, output folder and free space before confirming with `y`.

You can also run the builder from PowerShell in your RoMBot directory. Use `--game-dir` to skip detection and supply the game folder directly.

```powershell
.\bin\rombot-navmesh.exe build
# Or specify the folder yourself
$game = "C:\Program Files (x86)\Steam\steamapps\common\Runes of Magic"
.\bin\rombot-navmesh.exe build --game-dir $game
```

For a quicker build covering the Howling Mountains, Silverspring and Varanas, add `--regional` to the command instead. This took about 20 seconds on our test machine.

```powershell
.\bin\rombot-navmesh.exe build --game-dir $game --regional
```

**Rebuilding existing maps** works from the same menu or command. Starting with builder 0.10.2, check the displayed folder at the replacement prompt `[Y/n]`. **Press Enter to replace it**, or type `n` to cancel. The builder generates a fresh atlas alongside the old one, so you still need the full free space estimate. **After a successful replacement, everything inside the old output folder is deleted**, including any files you added. To keep a backup, choose a different destination with `--output`. Restart RoMBot after the build.

For unattended builds add `--yes`. It requires a new output folder and either one detected installation or an explicit `--game-dir`. It never authorizes deletion. Interactive replacement accepts an empty folder or a recognized RoMBot atlas. Extra maps and full detail can require more space than the initial estimate.

Map extraction is optional. To enable navigation after the build finishes, add or update this line inside `<options>` in your character's XML profile and restart RoMBot.

```xml
<option name="NAVIGATION_ENABLED" value="true" />
```

After the profile loads, check the navigation message in the MicroMacro console.

| Color | Status | Meaning |
| --- | --- | --- |
| White | DISABLED | The profile uses ordinary movement. |
| Green | ENABLED | RoMBot loaded a catalog or legacy atlas and shows its directory. The map ID count describes catalog coverage. Individual routes can still fail. |
| Yellow | ENABLED | RoMBot found no map data and uses ordinary movement. |
| Red | ERROR | RoMBot could not load the data and blocked routing. Check `NAVIGATION_DATA` or rebuild the maps. |

RoMBot uses ordinary movement by default. When enabled, it prefers `navmesh/steam-all-maps/` and otherwise uses the regional output at `navmesh/howling-silverspring-varanas/`. RoMBot selects the current map from the catalog.

Set `NAVIGATION_DATA` only to select a custom output directory. Remove the setting to restore automatic selection. If the selected directory has neither a catalog nor a legacy manifest, ordinary waypoint, wander and combat movement remain available. A missing custom directory does not select a different installation. A damaged catalog or a route that explicitly requires a mesh stops movement on failure. A failed build leaves an existing atlas available.

The builder checks the supported client archives by SHA-256. If an update changes one, the tool reports which archive differs. The regional build produces 1,204 outdoor tiles with 3,990 crossings. Allow at least 600 MiB for the full-detail regional files.

Every build of the shared world includes the northern drawbridge at Dorian's Farm. The builder extracts the connected deck from the installed collision model and checks both landings against the final bank meshes. Both heights must agree within 0.02 units at each contact. A missing or ambiguous crossing fails the build before publication.

## Known limits

When a waypoint crosses a zone boundary, RoMBot checks the displayed map again and recalculates the route from the character's new position. A waypoint still supplies coordinates only. Keep scripted portal and NPC transport actions in your route. RoMBot does not automatically choose a portal or a destination map. The named portal helper waits for two consecutive readings at the expected destination with the character stopped.

Map-based routing is experimental. At the western edge of the Varanas bridge gate a route can intersect the stonework. If a route repeatedly gets stuck, add an intermediate waypoint on the open road through the middle of the gate. You can disable `NAVIGATION_ENABLED` and restart to use your original waypoint movement.

## Open-ground simplification

The builder simplifies nearly planar, single-layer ground by default in the verified world atlas and in terrain candidates. It tries patches up to 128 units wide, keeps their original perimeter vertices, and bounds the surface height change to 0.5 units. It retains at least 12 units of detailed mesh beside every existing hole or edge, including obstacle outlines and tile seams. Howling survey tiles, tiles used by measured transfers, and authored floors retain their original geometry. The builder updates component IDs while retaining the world seam coordinates.

Use `--full-detail` to reproduce the original triangle density or compare the two bakes. It works with any build mode.

## Geometry-first builds

Use `--geometry-map` to target one displayed map ID alongside the regional atlas. This skips the full build unless you explicitly add `--all-maps`. For Silverspring:

```powershell
.\bin\rombot-navmesh.exe build --game-dir $game --geometry-map 2 --output navmesh/silverspring-geometry
```

The geometry pass samples original terrain slopes, uses a conservative local bound from the decoded water grids, and checks the character's footprint and headroom against authored collision. It samples floors in structural collision at their own elevations. Vegetation and ordinary props contribute blockers. Native path records are reported as corroboration. On the shared world, the pass fills missing terrain tiles and gaps in eligible native tiles while preserving survey exclusions, surveyed transfers, and existing faces. Dedicated outdoor archives use terrain and collision. Dedicated indoor archives use collision floors. Adjacent regions connect through shared edges with compatible heights, including across runs of newly built tiles.

The slope check uses each candidate triangle's footprint. The pass tries two-unit triangles in gaps, then one-unit triangles where the two-unit faces still leave gaps. It stitches those faces into compatible ground while preserving existing faces and published tile edges. Surveyed tiles can receive fill outside retained surfaces, survey removals and their buffer, and enclosed holes. Transfer tiles with verified local protection bounds can receive terrain fill outside the protected crossing and approaches.

Seam recovery uses the shared interval of partially overlapping tile edges. A shared-world join with a small height difference also needs dry, clear, gently sloped terrain on both sides and a match to the original surface. Recovered joins record the exact span and elevations for RoMBot to check at runtime.

The staged catalog can be opened by pointing `NAVIGATION_DATA` at the output. For shared-world maps, the candidate adds coverage to the shared atlas. A dedicated geometry atlas is stored at `geometry/<id>/atlas`. An existing verified floor remains the catalog entry when one is available.

The reports under `geometry/<id>/` describe the offline result.

- `coverage.tsv` totals decoded chunks, added projected area, area attached to baseline routes, recovered seams, and area verified live.
- `tiles.tsv` records terrain and collision contributions, native bounds availability, and rejection counts.
- `regions.tsv` groups added faces by connectivity across tiles, with a sample location per region.
- `surveys.tsv` records locations and reasons for unresolved collision or terrain, overlapping floors, incompatible edge heights, large unattached regions, and gameplay boundary validation. Neighboring issues share a representative survey location. The largest 12 unattached regions enter the queue and all regions remain in the region report. Resolve decoder issues offline where possible. A chart edge is a location to investigate when local conditions permit.

The standard regional build includes both surveyed crossings and the model-derived drawbridge. Use `--geometry-map` for a targeted expansion. The all-maps build also runs the detailed pass. The water bound can conservatively exclude dry shoreline cells where the layer's presence mask is unknown. Unresolved model placements reserve a local clearance margin, and complex stairs and tight passages can still need validation at the four-unit sampling resolution.

On the supported Steam client, the 0.8.0 Silverspring bake matches 95.4567% of the sampled dry, gentle outdoor terrain with character clearance, the same result as 0.7.0. The staggered four-unit samples must match the source elevation within 0.25 units. Sampling the drawbridge separately on a half-unit grid gives 43,021 of 43,021 deck positions within that tolerance, up from 21,601. The foothill road now routes across the deck to the northern road in both directions.

## Ravenfell candidate

Use `--include-ravenfell` to add Ravenfell to a regional build. The default all-maps build already includes Ravenfell.

```powershell
.\bin\rombot-navmesh.exe build --game-dir $game --include-ravenfell --output navmesh/with-ravenfell
```

RoMBot selects the candidate on displayed map ID 3. The builder uses terrain and native path bounds from the tiles overlapping the Steam world map chart and joins matching dry edges. Chart bounds select tiles and may extend beyond the gameplay boundary. The candidate has no survey corrections for terrain gaps, object collision, or map entrances. Offline checks cover representative seams in both directions. Live traversal and cross-map joins still need field verification.

Run `lua devtools/navmesh-builder/verify_ravenfell.lua navmesh/with-ravenfell` from the checkout to repeat the sampled route checks.

## All Steam maps

Builder 0.10.1 fixes routes through wooden fences outside Logar. When adding terrain in the Howling Mountains, the builder checks the fence models from the game installation, including rails that have no separate collision record. If you generated all maps with an older builder, rebuild all maps and restart RoMBot. Regional builds already account for these fences.

The original `--all-maps` flag remains available. The following command is equivalent to the default build.

```powershell
.\bin\rombot-navmesh.exe build --game-dir $game --all-maps
```

This writes the standard atlas and the new candidates under `navmesh/steam-all-maps/`. Use `--output` to select a different directory. The builder uses the bundled `data/steam-maps.tsv` inventory, taken from `data/worldmaptable.db` in the supported Steam `fdb/data.fdb`, together with the installed archives lacking a displayed map ID. Shared dungeon variants reuse the same archive candidate. Outdoor chart atlases use hard links for shared tiles where the filesystem supports them. On filesystems without hard links the builder copies the shared tiles and uses more space.

The all-maps build and targeted Residence builds verify the SHA-256 digest of `fdb/data.fdb`. The builder accepts the original supported archive and the archive from Steam build 27109288 (client 7.4.0.3029). If a later patch changes the digest, the builder stops until the new archive has been verified.

Read `candidates/maps.tsv` for each displayed map's status and `candidates/archives.tsv` for the archive results. The builder augments native tiles and fills missing geometry across the usable charts of each supported outdoor archive, and checks authored collision floors in indoor archives. A candidate archive is written once. Identical charts reuse their atlas. A map with an existing reviewed standalone floor keeps that floor. Missing archives, unavailable geometry and legacy fallbacks appear in the reports. Each detailed archive's `geometry.tsv` lists its tile results.

In the archive pass, a flat heightfield with no native walking faces needs independent support from collision geometry. This keeps blank map chunks out of routes while preserving authored floors. A chart where detailed checks rejected the ground stays unavailable.

Howling Mountains, Silverspring and Varanas retain their reviewed shared-world routes and survey exclusions. The protected pass also adds geometry across these three charts. `geometry/shared-charts.tsv` counts chunks intersecting each chart, including overlaps. In a combined build `geometry/2/coverage.tsv` describes the entire protected pass. Use a targeted `--geometry-map 2` build for Silverspring-only totals. Outdoor chart coverage measures terrain at its recorded elevation. Bridges, caves and other stacked floors need their own route checks.

The supported Steam installation lists 209 displayed map IDs. With the Residence files present, 206 have a navigation candidate or a reviewed route. Oneiros and Arcane Arena 02 lack their referenced archives, and Taborea is the world overview. The release verifier checks the catalog against the map report and exercises each distinct candidate. Use the world route verifier for the reviewed crossings, including the Dorian's Farm drawbridge and both roads it connects.

Run `lua devtools/navmesh-builder/verify_all_maps.lua navmesh/steam-all-maps` to compare the report with the catalog and load each distinct candidate.

### Residence (map and zone 400)

Builder 0.10.0 includes seven static house layouts in `--all-maps`. For a smaller test build that includes the regional atlas and Residence, use a fresh output directory and run the following from the RoMBot checkout.

```powershell
.\bin\rombot-navmesh.exe build --game-dir $game --geometry-map 400 --output navmesh/house-test
lua devtools/navmesh-builder/verify_residence.lua navmesh/house-test
```

The map table has no chart for Residence. The builder checks zone 400 in `zoneobject.db` against `wdb/house/house_player.wdb` and reads the style, key, icon and model associations from `syskeyvalue.db` and `imageobject.db` in the installed `data.fdb`. It extracts building geometry from `model.fdb`. Five styles use collision models and two use render geometry. The instance terrain below the building is excluded. Each style has its own floor file under `candidates/archives/house/house_player/`. The generated `layouts.lua` records the source and face count for each style.

Use the matching RoMBot scripts with this catalog. When the displayed map is 400, or the client reports no displayed map and the runtime zone is 400, RoMBot looks up the active style for each movement request. It accepts a style ID, key ID or current house icon. An unknown layout or a gap in the selected floor stops the request. Old catalogs need a rebuild to gain Residence support.

These are offline candidates. The verifier checks routes from the model origin and on a separate surface in both directions, along with wrong-height and disconnected targets. Live placement, stair traversal and visits to other players' houses still need in-game checks. Player-placed furniture is absent from the static models and can obstruct a route.

## Build from source

From the RoMBot directory with Rust 1.78 or newer and the Windows MSVC targets installed:

```powershell
$cargoHome = if ($env:CARGO_HOME) { (Resolve-Path $env:CARGO_HOME).Path } else { Join-Path $HOME '.cargo' }
$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
try {
    $env:CARGO_ENCODED_RUSTFLAGS = @(
        '-Ctarget-feature=+crt-static'
        "--remap-path-prefix=$cargoHome=/cargo"
        "--remap-path-prefix=$($PWD.Path)=/rom-bot"
    ) -join [char]31
    cargo build --release --locked --manifest-path devtools/navmesh-builder/Cargo.toml
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
}
```

The result is `devtools/navmesh-builder/target/release/rombot-navmesh.exe`. The flags replace local Cargo and checkout paths in compiled diagnostics, including paths with spaces. Check the binary for local paths before updating the checked-in executable and source together. `--version` reports the builder version. Rust and Python are only needed by maintainers.

## Regional inputs and validation

Every run reads the installed world, model archive and both side maps. The builder derives ground elevations, path bounds, raised streets, prop clearance, tile components and shared borders locally. The expanded pass keeps the original crossings even when new ground merges previously separate components. A failed archive or coverage check stops publication.

Some passages have no usable floor in the native walking graph. For those passages the builder generates a walking strip from the project's dry traversal surveys. The executable includes the following readable inputs from `data/`.

- `walks.txt` groups measurements by route and half-width. Each row gives X, Y, Z, a gait and an optional arrival distance. A `sample` supports the floor between steering targets. A `-through` suffix keeps movement continuous over a flight of stairs.
- `logar.txt`, `windmill-wall.txt`, `south-gate.txt`, `trunk.txt` and `west-road.txt` describe measured horizontal paths. Their terrain and obstacle heights come from the installation. `ranch.txt` records the arrival walk. The builder checks the connecting edge on the generated floor.
- `transfers.txt` identifies named landings and approach files. `catalog.lua` defines map selection, portals and transport options. `steam-maps.tsv` lists the supported charts.
- The Rust code contains local safety rules for the surveyed cabin, pool, fences, slopes, turns and other obstacles. Keep the protection bounds in `src/geometry/protected.rs` in sync when editing a crossing.

A regional output contains only the active area files. Run the following from the repository root using fresh directories, the supported Steam installation in `$game` and a previous regional build in `$previous`.

```powershell
$first = '.tmp/regional-first'
$repeat = '.tmp/regional-repeat'
.\bin\rombot-navmesh.exe build --game-dir $game --regional --output $first --full-detail
.\bin\rombot-navmesh.exe build --game-dir $game --regional --output $repeat --full-detail
python -B devtools/navmesh-builder/verify_atlas.py $first $repeat --repeat $first
lua devtools/navmesh-builder/verify_survey_routes.lua $previous $first
lua devtools/verify_world_expansion.lua $first
lua devtools/verify_navigation_routes.lua "$first/world"
lua devtools/verify_fungus_catalog.lua $first
lua devtools/verify_millers_ranch.lua $first
lua devtools/verify_moongorge_extension.lua "$first/world"
```

The Python check compares two same-version builds for exact metadata, mesh indices, coordinates and file digests. The Lua comparison checks movement flags, arrival distances, surveyed stations and direct legs in both directions against the prior release. Repeat the route checks with the default simplification enabled. These are offline checks. They do not establish live playability of unsurveyed areas.
