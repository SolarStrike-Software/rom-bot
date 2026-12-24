mod all_maps;
mod archive;
mod bridge;
mod floors;
mod geometry;
mod install;
mod mesh;
mod models;
mod obstacles;
mod output;
mod regional;
mod simplify;
mod surveys;
mod tiled;

use archive::{Result, World};
use models::{Fdb, Surface};
use std::{
    env, fs,
    io::BufWriter,
    path::{Path, PathBuf},
    time::Instant,
};

const ASSETS: [(&str, &str); 4] = [
    (
        "wdb/world/world.wdb",
        "a9af61d0982f5fc2d1b86ffffafb4736195ff8e1ecf37a428787dc1a4358808b",
    ),
    (
        "fdb/model.fdb",
        "a98c4edef80bec6227560ee452abdab128b1309794a2c83877a025dbc4ea0611",
    ),
    (
        "wdb/event_dungeon/eventdgn_myconid_farm.wdb",
        "65eb7e37c0b6bd51141209326c1be97a60908fd13bcf600f045a361093bb9946",
    ),
    (
        "wdb/event_dungeon/eventdgn_pet_system.wdb",
        "3a7237e198ad9e84a059fb9e74362cae31b77ab74ccf7e8af931432e03a58f52",
    ),
];

fn bake(
    game: &Path,
    output: &Path,
    include_ravenfell: bool,
    all_maps: bool,
    simplify: bool,
    geometry_map: Option<u32>,
    verified_shared: bool,
) -> Result<()> {
    let [world_map, models_map, fungus_map, ranch_map] = ASSETS.map(|(path, fingerprint)| {
        eprintln!("Checking {path}");
        archive::open(&game.join(path), Some(fingerprint))
    });
    let (world_map, models_map, fungus_map, ranch_map) =
        (world_map?, models_map?, fungus_map?, ranch_map?);
    let world = World::new(&world_map, true)?;
    let fungus = World::new(&fungus_map, false)?;
    let ranch = World::new(&ranch_map, false)?;
    let placed = models::placements(&world_map)?;
    let fdb = Fdb::new(&models_map)?;
    let buildings = models::scenery(
        &fdb,
        &placed,
        "act_varanas",
        "varanas",
        true,
        [-300.0, -5880.0, 10185.0, 1980.0],
    )?;
    let bridge = models::scenery(
        &fdb,
        &placed,
        "bridge_wood",
        "bridge_wood",
        false,
        [650.0, -500.0, 1250.0, 850.0],
    )?;
    let city = Surface::new(buildings.into_iter().chain(bridge));
    let source = geometry_map.map(all_maps::geometry_source).transpose()?;
    let mut world_geometry = if verified_shared {
        let (_, bounds) = all_maps::geometry_source(2)?;
        let mut charts = vec![
            (1, all_maps::geometry_source(1)?.1),
            (10000, all_maps::geometry_source(10000)?.1),
        ];
        if let (Some(id), Some(("wdb/world/world.wdb", bounds))) = (geometry_map, source) {
            if !matches!(id, 1 | 2 | 10000) && tiled::valid_bounds(bounds) {
                charts.push((id, bounds));
            }
        }
        Some(geometry::Geometry::shared(
            2, bounds, charts, true, false, &fdb, &placed,
        ))
    } else {
        match (geometry_map, source) {
            (Some(id), Some(("wdb/world/world.wdb", bounds))) if tiled::valid_bounds(bounds) => {
                Some(geometry::Geometry::new(
                    id, bounds, true, false, &fdb, &placed,
                ))
            }
            (Some(_), Some(("wdb/world/world.wdb", _))) => {
                return Err("shared world map requires chart bounds for the geometry bake".into());
            }
            _ => None,
        }
    };
    let mut drawbridge = bridge::Drawbridge::load(&fdb, &placed)?;
    let obstacles = obstacles::Obstacles::load(&world, &fdb, &placed)?;
    eprintln!("Building Howling Mountains, Silverspring and Varanas");
    regional::write_atlas(
        output,
        &world,
        &city,
        &obstacles,
        simplify,
        world_geometry.as_mut(),
        &mut drawbridge,
    )?;
    surveys::build(&output.join("world/areas"))?;
    floors::build(
        output,
        &world,
        &fdb,
        [(&fungus, &fungus_map), (&ranch, &ranch_map)],
    )?;
    if include_ravenfell {
        tiled::write_ravenfell(output, &world, simplify)?;
    }
    if let Some(mut geometry) = world_geometry {
        let atlas = output.join("world");
        geometry.bake_remaining(&world, &atlas, simplify, true)?;
        geometry.finish(&atlas, output, Some(&world))?;
    }
    drawbridge.write(&output.join("world"))?;
    regional::verify_links(output)?;
    if all_maps || geometry_map == Some(400) {
        all_maps::build(game, output, &fdb, simplify, !all_maps)?;
    }
    if let (Some(id), Some((archive, bounds))) = (geometry_map, source) {
        if archive != "wdb/world/world.wdb" && id != 400 {
            geometry::build_map(game, output, id, archive, bounds, &fdb, simplify)?;
        }
    }
    Ok(())
}

fn default_output(all_maps: bool, geometry_map: Option<u32>) -> Result<PathBuf> {
    let path = env::current_exe()?;
    let bin = path.parent().ok_or("executable has no directory")?;
    let root = if bin.ends_with("bin") {
        bin.parent()
            .ok_or("executable has no RoMBot directory")?
            .to_owned()
    } else {
        env::current_dir()?
    };
    let folder = if all_maps {
        "steam-all-maps".to_owned()
    } else if let Some(id) = geometry_map {
        format!("geometry-map-{id}")
    } else {
        "howling-silverspring-varanas".to_owned()
    };
    Ok(root.join("navmesh").join(folder))
}

#[derive(Debug, PartialEq)]
struct BuildOptions {
    game: Option<PathBuf>,
    yes: bool,
    output: PathBuf,
    include_ravenfell: bool,
    all_maps: bool,
    simplify: bool,
    geometry_map: Option<u32>,
}

fn parse_build(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<BuildOptions> {
    let (mut game, mut output) = (None, None);
    let mut include_ravenfell = false;
    let mut yes = false;
    let mut requested_all_maps = None;
    let mut simplify = true;
    let mut geometry_map = None;
    while let Some(arg) = args.next() {
        let slot = match arg.to_str() {
            Some("--game-dir") => &mut game,
            Some("--output") => &mut output,
            Some("--yes") if !yes => {
                yes = true;
                continue;
            }
            Some("--include-ravenfell") if !include_ravenfell => {
                include_ravenfell = true;
                continue;
            }
            Some(flag @ ("--all-maps" | "--regional")) => {
                if requested_all_maps.is_some() {
                    return Err("specify only one of --all-maps or --regional".into());
                }
                requested_all_maps = Some(flag == "--all-maps");
                continue;
            }
            Some("--full-detail") if simplify => {
                simplify = false;
                continue;
            }
            Some("--geometry-map") if geometry_map.is_none() => {
                geometry_map = Some(
                    args.next()
                        .and_then(|s| s.to_str()?.parse().ok())
                        .ok_or("--geometry-map requires a displayed map ID")?,
                );
                continue;
            }
            _ => return Err(format!("unknown option {}", arg.to_string_lossy()).into()),
        };
        if slot.is_some() {
            return Err(format!("duplicate option {}", arg.to_string_lossy()).into());
        }
        *slot = Some(PathBuf::from(args.next().ok_or("missing option value")?));
    }
    // Keep targeted commands small unless they explicitly requested all maps.
    let all_maps = requested_all_maps.unwrap_or(!include_ravenfell && geometry_map.is_none());
    if include_ravenfell && all_maps {
        return Err("--all-maps already includes Ravenfell".into());
    }
    Ok(BuildOptions {
        game,
        yes,
        output: match output {
            Some(path) => path,
            None => default_output(all_maps, geometry_map)?,
        },
        include_ravenfell,
        all_maps,
        simplify,
        geometry_map,
    })
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1).peekable();
    let command = args.next();
    let help = matches!(args.peek().and_then(|a| a.to_str()), Some("--help" | "-h"));
    match command.as_deref().and_then(|c| c.to_str()) {
        Some("--version" | "-V") => {
            println!("rombot-navmesh {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("build") if !help => {}
        None => {}
        Some("--help" | "-h" | "build") => {
            println!("rombot-navmesh build [--game-dir <game directory>] [--output <atlas directory>] [--all-maps | --regional] [--include-ravenfell] [--full-detail] [--geometry-map <displayed map ID>] [--yes]");
            println!("Detects Steam and Gameforge on Windows. --game-dir overrides detection.");
            println!("Replacing an existing atlas requires interactive confirmation. --yes requires a new output folder and one unambiguous installation.");
            println!(
                "Default: build all available maps in navmesh/steam-all-maps (allow about 70 GB)."
            );
            println!(
                "Use --regional for a quick Howling Mountains, Silverspring and Varanas build."
            );
            println!("--include-ravenfell and --geometry-map select smaller builds on their own.");
            return Ok(());
        }
        _ => return Err("expected 'build' (see --help)".into()),
    }
    let options = if command.is_none() {
        eprintln!("RoMBot navigation builder {}\n1. All available maps (default, about 45 minutes, allow 70 GB)\n2. Regional (about 20 seconds, allow 600 MB)",env!("CARGO_PKG_VERSION"));
        match install::prompt("Choose 1 or 2 [1]: ")?.as_str() {
            "" | "1" => parse_build(args)?,
            "2" => parse_build(std::iter::once("--regional".into()))?,
            _ => return Err("invalid build selection".into()),
        }
    } else {
        parse_build(args)?
    };
    let BuildOptions {
        game,
        yes,
        output,
        include_ravenfell,
        all_maps,
        simplify,
        geometry_map,
    } = options;
    let game = install::select(game, all_maps || geometry_map == Some(400), yes)?;
    let output = env::current_dir()?.join(output);
    let name = output
        .file_name()
        .ok_or("output must name an atlas directory")?;
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    eprintln!(
        "Game: {}\nOutput: {}",
        profile_path(&game),
        profile_path(&output)
    );
    let existing = output::inspect(&output)?;
    if yes && existing.is_some() {
        return Err("Output already exists. Run without --yes to confirm replacement or choose a new folder with --output.".into());
    }
    if all_maps {
        eprintln!("All available maps (about 45 minutes, allow 70 GB). Use --regional for a smaller build.");
    } else {
        eprintln!("Regional base (about 20 seconds, allow 600 MB).");
    }
    if include_ravenfell || geometry_map.is_some() || !simplify {
        eprintln!("Extra maps or full detail can require additional time and space.");
    }
    install::check_space(parent, all_maps)?;
    if !yes {
        let question = if let Some(old) = &existing {
            eprintln!("Output folder already exists: {}", profile_path(&old.path));
            eprintln!("After a successful build, the entire old folder and all its contents will be deleted.");
            "Replace this folder with freshly generated maps? [Y/n] "
        } else {
            "Start build? [y/N] "
        };
        let answer = install::prompt(question)?;
        let confirmed = (answer.is_empty() && existing.is_some())
            || matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes");
        if !confirmed {
            println!("Cancelled. No files changed.");
            return Ok(());
        }
    }
    fs::create_dir_all(parent).map_err(|e| {
        format!("Cannot create output folder ({e}). Select a writable folder with --output.")
    })?;
    let parent = fs::canonicalize(parent)?;
    let output = parent.join(name);
    let scratch = parent.join(format!(".rombot-navmesh-build-{}", std::process::id()));
    // create_dir also prevents two invocations from sharing a staging directory.
    fs::create_dir(&scratch).map_err(|e| {
        format!(
            "Cannot start build in {} ({e}). Choose a writable folder with --output.",
            profile_path(&parent)
        )
    })?;
    let start = Instant::now();
    if let Err(error) = bake(
        &game,
        &scratch,
        include_ravenfell,
        all_maps,
        simplify,
        geometry_map,
        all_maps,
    )
    .and_then(|()| output::publish(&scratch, &output, existing))
    {
        if let Err(cleanup) = fs::remove_dir_all(&scratch) {
            eprintln!(
                "Could not clear staging directory {}: {cleanup}",
                scratch.display()
            );
        }
        return Err(error);
    }
    println!(
        "Built {} in {:.1}s",
        profile_path(&output),
        start.elapsed().as_secs_f64()
    );
    println!(
        "For a custom folder, set NAVIGATION_DATA = {}",
        profile_path(&output)
    );
    println!("Enable NAVIGATION_ENABLED in your profile and restart RoMBot.");
    Ok(())
}

fn profile_path(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    if let Some(unc) = normalized.strip_prefix("//?/UNC/") {
        format!("//{unc}")
    } else {
        normalized
            .strip_prefix("//?/")
            .unwrap_or(&normalized)
            .to_owned()
    }
}

fn main() {
    use std::io::IsTerminal;
    let result = run();
    if let Err(error) = &result {
        eprintln!("rombot-navmesh: {error}");
    }
    if env::args_os().len() == 1 && std::io::stdin().is_terminal() {
        let _ = install::prompt("Press Enter to close.");
    }
    if result.is_err() {
        std::process::exit(1);
    }
}

fn write_mesh(output: &Path, mesh: &mesh::Mesh) -> Result<()> {
    mesh::write(BufWriter::new(fs::File::create_new(output)?), mesh)?;
    Ok(())
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    fn parse(options: &[&str]) -> Result<BuildOptions> {
        parse_build(
            ["--game-dir", "Steam game"]
                .iter()
                .chain(options)
                .map(std::ffi::OsString::from),
        )
    }

    #[test]
    fn unattended_build() -> Result<()> {
        let opts = parse_build(std::iter::once("--yes".into()))?;
        assert!(opts.game.is_none() && opts.yes && opts.all_maps);
        assert!(!parse(&[])?.yes);
        assert!(parse(&["--yes", "--yes"]).is_err());
        Ok(())
    }

    #[test]
    fn default_matches_explicit_all_maps() -> Result<()> {
        let default = parse(&[])?;
        assert_eq!(default, parse(&["--all-maps"])?);
        assert!(default.all_maps && default.simplify);
        assert!(default.output.ends_with("navmesh/steam-all-maps"));
        let custom = parse(&["--full-detail", "--output", "custom path"])?;
        assert!(custom.all_maps && !custom.simplify);
        assert_eq!(custom.output, Path::new("custom path"));
        Ok(())
    }

    #[test]
    fn regional_and_targeted_builds_stay_small() -> Result<()> {
        let regional = parse(&["--regional"])?;
        assert!(!regional.all_maps);
        assert!(regional
            .output
            .ends_with("navmesh/howling-silverspring-varanas"));
        let ravenfell = parse(&["--include-ravenfell"])?;
        assert!(ravenfell.include_ravenfell && !ravenfell.all_maps);
        assert_eq!(ravenfell.output, regional.output);
        let house = parse(&["--geometry-map", "400"])?;
        assert!(!house.all_maps && house.output.ends_with("navmesh/geometry-map-400"));
        let combined = parse(&["--geometry-map", "2", "--all-maps"])?;
        assert!(combined.all_maps && combined.geometry_map == Some(2));
        Ok(())
    }

    #[test]
    fn reject_conflicting_or_repeated_scope() {
        assert!(parse(&["--regional", "--all-maps"]).is_err());
        assert!(parse(&["--all-maps", "--regional"]).is_err());
        assert!(parse(&["--regional", "--regional"]).is_err());
        assert!(parse(&["--all-maps", "--all-maps"]).is_err());
        assert!(parse(&["--all-maps", "--include-ravenfell"]).is_err());
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires the supported Steam client and a new atlas output directory"]
fn bake_verified_shared_world() -> Result<()> {
    let game =
        PathBuf::from(env::var_os("ROMBOT_TEST_GAME").ok_or("ROMBOT_TEST_GAME is required")?);
    let output =
        PathBuf::from(env::var_os("ROMBOT_TEST_ATLAS").ok_or("ROMBOT_TEST_ATLAS is required")?);
    fs::create_dir(&output)?;
    bake(&game, &output, false, false, true, None, true)
}
