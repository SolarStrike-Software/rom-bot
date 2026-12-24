use crate::{
    archive::{open, open_supported, Result, World},
    geometry::{residence, Geometry},
    models::{self, Fdb},
    tiled::{self, Tiled},
    write_mesh,
};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Component, Path},
};

const INVENTORY: &str = include_str!("../data/steam-maps.tsv");
// Both Steam builds have identical map and zone records after the DB headers.
const MAP_TABLE_FDB: &[&str] = &[
    "33fd53523b97889fa45788d2cb9bee81affa7fe14c6c7d377eb5c2991c3a25a6",
    "697438fea29b660e53aab3b7b78e984aaefbd3ae0f9d50fc93e99deeafb3e49a",
];

#[derive(Clone, Copy)]
struct Map<'a> {
    id: u32,
    name: &'a str,
    bounds: [i32; 4],
}

struct Coverage {
    status: &'static str,
    path: String,
    tiles: usize,
    detail: String,
}
impl Coverage {
    fn unavailable(status: &'static str, detail: impl Into<String>) -> Self {
        Self {
            status,
            path: String::new(),
            tiles: 0,
            detail: detail.into(),
        }
    }
    fn available(
        status: &'static str,
        path: String,
        tiles: usize,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            status,
            path,
            tiles,
            detail: detail.into(),
        }
    }
}

type Inventory<'a> = BTreeMap<&'a str, Vec<Map<'a>>>;

fn inventory() -> Result<Inventory<'static>> {
    let mut inventory = Inventory::new();
    for line in INVENTORY.lines().skip(1) {
        let fields: Vec<_> = line.split('\t').collect();
        let [id, name, archive, x0, z0, x1, z1] = fields.as_slice() else {
            return Err("invalid Steam map inventory row".into());
        };
        // The displayed map has no chart. Zone 400 identifies its instance
        // container, checked against the local zone table during generation.
        let archive = if *id == "400" {
            residence::ARCHIVE
        } else {
            *archive
        };
        let maps = inventory.entry(archive).or_default();
        if *id != "-" {
            maps.push(Map {
                id: id.parse()?,
                name,
                bounds: [x0.parse()?, z0.parse()?, x1.parse()?, z1.parse()?],
            });
        }
    }
    Ok(inventory)
}

pub fn geometry_source(id: u32) -> Result<(&'static str, [i32; 4])> {
    for (archive, maps) in inventory()? {
        if let Some(map) = maps.iter().find(|map| map.id == id) {
            if archive != "0" && id != 9999 {
                return Ok((archive, map.bounds));
            }
            break;
        }
    }
    Err(format!("map {id} has no buildable source archive").into())
}

fn verified(id: u32) -> Option<&'static str> {
    match id {
        1 | 2 | 10000 => Some("world"),
        301 => Some("terrain-refined/fungus-garden.lua"),
        _ => None,
    }
}

fn terrain_source(archive: &str) -> bool {
    archive.starts_with("wdb/world/")
        || archive.starts_with("wdb/tutorial/")
        || archive.starts_with("wdb/house/")
        || archive == "wdb/event_dungeon/eventdgn_racetrack_01.wdb"
        || archive == "wdb/dungeon/dgn_mysterial_room.wdb"
}

fn map_coverage(
    map: Map,
    output: &Path,
    archive: &str,
    relative: &str,
    baked: &ArcBake,
    chart_paths: &mut BTreeMap<[i32; 4], String>,
    world: &World,
    simplify: bool,
) -> Result<Coverage> {
    if let Some(path) = verified(map.id) {
        return Ok(Coverage::available(
            "verified",
            path.to_owned(),
            0,
            if path == "world" {
                "reviewed shared atlas; chart geometry counts in geometry/shared-charts.tsv"
            } else {
                "existing staged catalog"
            },
        ));
    }
    let outdoor = archive.starts_with("wdb/world/");
    let chart = tiled::valid_bounds(map.bounds);
    let charted = outdoor || (terrain_source(archive) && baked.tiles.native_tiles == 0);
    if charted && chart && baked.tiles.chart_count(map.bounds) > 0 {
        let n = baked.tiles.chart_count(map.bounds);
        let target = if let Some(path) = chart_paths.get(&map.bounds) {
            path.clone()
        } else {
            let path = format!("candidates/maps/{}", map.id);
            baked
                .tiles
                .chart(&output.join(relative), &output.join(&path), map.bounds)?;
            chart_paths.insert(map.bounds, path.clone());
            path
        };
        let extended = baked.tiles.extended_count(Some(map.bounds));
        return Ok(Coverage::available(
            if extended > 0 {
                "geometry_candidate"
            } else {
                "native_candidate"
            },
            target,
            n,
            if extended > 0 {
                format!(
                    "{extended} augmented tiles intersecting chart; see {relative}/geometry.tsv"
                )
            } else {
                format!("native tiles intersecting chart; {}", baked.detail)
            },
        ));
    }
    if baked.tiles.count() > 0
        && ((!outdoor && baked.tiles.native_tiles > 0)
            || (!chart && baked.tiles.extended_count(None) == 0))
        && map.id != 9999
    {
        let extended = baked.tiles.extended_count(None);
        return Ok(Coverage::available(
            if extended > 0 {
                "geometry_candidate"
            } else {
                "native_candidate"
            },
            relative.to_owned(),
            baked.tiles.count(),
            if extended > 0 {
                format!("shared archive atlas with {extended} augmented tiles; see {relative}/geometry.tsv")
            } else {
                format!("shared archive atlas; {}", baked.detail)
            },
        ));
    }
    if baked.floor {
        return Ok(Coverage::available(
            "structure_candidate",
            format!("{relative}/floor.lua"),
            0,
            format!("decoded structural floors; {}", baked.detail),
        ));
    }
    if !charted && baked.tiles.extended_count(None) > 0 {
        return Ok(Coverage::available(
            "geometry_candidate",
            relative.to_owned(),
            baked.tiles.count(),
            format!("offline collision floors; see {relative}/geometry.tsv"),
        ));
    }
    if terrain_source(archive) && chart && !baked.tiles.examined_chart(map.bounds) {
        let target = format!("candidates/maps/{}", map.id);
        let preview = tiled::bake(
            &output.join(&target),
            world,
            Some(map.bounds),
            true,
            simplify,
        )?;
        if preview.count() > 0 {
            return Ok(Coverage::available(
                "terrain_preview",
                target,
                preview.count(),
                format!(
                    "up to four dry chart-center tiles; no native path support; {}",
                    baked.detail
                ),
            ));
        }
    }
    if map.id == 9999 {
        return Ok(Coverage::unavailable(
            "overview",
            "Taborea is a world overview; no standalone map chart",
        ));
    }
    let explanation = if charted && !chart {
        "no usable chart bounds"
    } else if charted && baked.tiles.examined_chart(map.bounds) {
        "no walkable surface passed detailed terrain and collision checks in this chart"
    } else {
        "no supported walkable terrain or structural floors intersecting this map"
    };
    Ok(Coverage::unavailable(
        "no_candidate",
        format!("{explanation}; {}", baked.detail),
    ))
}

struct ArcBake {
    tiles: Tiled,
    floor: bool,
    floor_faces: usize,
    issues: usize,
    detail: String,
}

fn bake_archive(
    output: &Path,
    archive: &str,
    maps: &[Map],
    world: &World,
    fdb: &Fdb,
    simplify: bool,
) -> Result<ArcBake> {
    let charted = terrain_source(archive);
    let charts: Vec<_> = maps
        .iter()
        .filter(|map| map.id != 9999 && tiled::valid_bounds(map.bounds))
        .map(|map| map.bounds)
        .collect();
    let geometry = if maps.is_empty() {
        Err("archive has no displayed map".into())
    } else if charted && charts.is_empty() {
        Err("no usable chart bounds for the archive".into())
    } else {
        archive_geometry(world, archive, maps[0].id, charted, &charts, fdb)
    };
    let (tiles, detail) = match geometry {
        Ok(mut geometry) => {
            let selection = if charted { charts.as_slice() } else { &[] };
            let tiles = tiled::bake_with_geometry(
                output,
                world,
                None,
                false,
                simplify,
                Some((&mut geometry, selection)),
            )?;
            geometry.bulk_report(output)?;
            let extended = tiles.extended_count(None);
            (
                tiles,
                format!(
                    "{extended} archive tiles augmented; see geometry.tsv in the archive candidate"
                ),
            )
        }
        Err(error) => {
            eprintln!("{archive}: detailed candidate unavailable: {error}");
            (
                tiled::bake(output, world, None, false, simplify)?,
                format!("detailed candidate unavailable: {error}"),
            )
        }
    };
    let mut result = ArcBake {
        tiles,
        floor: false,
        floor_faces: 0,
        issues: 0,
        detail,
    };
    if result.tiles.native_tiles == 0 && !archive.starts_with("wdb/world/") {
        match models::structural_floor(world, fdb, archive.starts_with("wdb/tile_dungeon/")) {
            Ok((mesh, issues)) => {
                result.issues = issues;
                if !mesh.faces.is_empty() {
                    fs::create_dir_all(output)?;
                    write_mesh(&output.join("floor.lua"), &mesh)?;
                    result.floor_faces = mesh.faces.len();
                    result.floor = true;
                }
            }
            Err(e) => {
                result.issues = 1;
                eprintln!("{archive}: structural candidate unavailable: {e}");
            }
        }
    }
    Ok(result)
}

fn archive_geometry(
    world: &World,
    archive: &str,
    representative: u32,
    charted: bool,
    charts: &[[i32; 4]],
    fdb: &Fdb,
) -> Result<Geometry> {
    let mut bounds = if charted {
        let [first, rest @ ..] = charts else {
            return Err("missing geometry charts".into());
        };
        rest.iter().fold(*first, |[x0, z0, x1, z1], &[a, b, c, d]| {
            [x0.min(a), z0.min(b), x1.max(c), z1.max(d)]
        })
    } else {
        world.tile_extent()?.map(|value| value as i32)
    };
    if !tiled::valid_bounds(bounds) {
        return Err("invalid geometry extent".into());
    }
    // The runtime chooses whole tiles intersecting a chart. Include their full
    // borders so an adjacent chart can reuse the same tile and seam endpoints.
    if charted {
        for (index, coordinate) in bounds.iter_mut().enumerate() {
            let start = coordinate.div_euclid(480) * 480;
            *coordinate = if index < 2 || *coordinate == start {
                start
            } else {
                start + 480
            };
        }
    }
    let placements = models::placements(world.data)?;
    Ok(Geometry::new(
        representative,
        bounds,
        charted,
        archive.starts_with("wdb/tile_dungeon/"),
        fdb,
        &placements,
    ))
}

fn report_map(
    report: &mut impl Write,
    key: impl std::fmt::Display,
    map: &str,
    archive: &str,
    row: &Coverage,
) -> Result<()> {
    writeln!(
        report,
        "{key}\t{map}\t{archive}\t{}\t{}\t{}\t{}",
        row.status,
        row.tiles,
        row.path,
        row.detail.replace(['\r', '\n', '\t'], " ")
    )?;
    Ok(())
}

pub fn build(
    game: &Path,
    output: &Path,
    fdb: &Fdb,
    simplify: bool,
    residence_only: bool,
) -> Result<()> {
    // Restrict the bundled paths and chart extents to verified Steam revisions.
    let tables = open_supported(&game.join("fdb/data.fdb"), MAP_TABLE_FDB)?;
    fs::create_dir_all(output.join("candidates"))?;
    let mut map_report = BufWriter::new(File::create_new(output.join("candidates/maps.tsv"))?);
    let mut archive_report =
        BufWriter::new(File::create_new(output.join("candidates/archives.tsv"))?);
    writeln!(
        map_report,
        "map_id\tname\tarchive\tstatus\ttiles\toutput\tdetail"
    )?;
    writeln!(
        archive_report,
        "archive\tstatus\tnative_tiles\tfaces\tseams\tskipped_or_decode_issues\toutput\tdetail"
    )?;

    let mut rows = String::new();
    let mut reports = BTreeMap::new();
    let mut inventory = inventory()?;
    if residence_only {
        inventory.retain(|&archive, _| archive == residence::ARCHIVE);
    }
    let total = inventory.len();
    for (index, (archive, maps)) in inventory.into_iter().enumerate() {
        let ids = maps
            .iter()
            .map(|map| map.id.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        eprintln!("[{}/{}] Map IDs {ids} - {archive}", index + 1, total);
        if archive == "0" {
            for map in maps {
                reports.insert(
                    map.id,
                    (
                        map.name,
                        archive,
                        Coverage::unavailable(
                            "no_archive",
                            "the client map table supplies no archive",
                        ),
                    ),
                );
            }
            continue;
        }
        let relative = archive
            .strip_prefix("wdb/")
            .and_then(|s| s.strip_suffix(".wdb"))
            .ok_or("unexpected archive path in Steam inventory")?;
        if !Path::new(relative)
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
        {
            return Err("invalid archive path in Steam inventory".into());
        }
        let relative = format!("candidates/archives/{relative}");
        let source = game.join(archive);
        let status = if !source.is_file() {
            "missing_archive"
        } else {
            "unreadable_archive"
        };
        let data = open(&source, None);
        let world = data.as_ref().map_err(|e| e.to_string()).and_then(|data| {
            World::new(data, true)
                .or_else(|error| {
                    if error.to_string() == "missing WDB table pathds_graphs" {
                        World::new(data, false)
                    } else {
                        Err(error)
                    }
                })
                .map_err(|e| e.to_string())
        });
        let Ok(world) = world else {
            let error = world.err().unwrap_or_default();
            if residence_only {
                return Err(error.into());
            }
            writeln!(
                archive_report,
                "{archive}\t{status}\t0\t0\t0\t0\t\t{}",
                error.replace(['\r', '\n', '\t'], " ")
            )?;
            for map in maps {
                reports.insert(
                    map.id,
                    (
                        map.name,
                        archive,
                        Coverage::unavailable(status, error.clone()),
                    ),
                );
            }
            continue;
        };
        if archive == residence::ARCHIVE {
            let faces =
                residence::build(&output.join(&relative), &world, &Fdb::new(&tables)?, fdb)?;
            let detail = "style-specific house floors; see layouts.lua";
            writeln!(
                archive_report,
                "{archive}\tresidence_candidate\t0\t{faces}\t0\t0\t{relative}\t{detail}"
            )?;
            reports.insert(
                400,
                (
                    "Residence",
                    archive,
                    Coverage::available("residence_candidate", relative, 0, detail.to_owned()),
                ),
            );
            continue;
        }
        let baked = bake_archive(
            &output.join(&relative),
            archive,
            &maps,
            &world,
            fdb,
            simplify,
        )?;
        let (kind, destination) = if baked.tiles.count() > 0 {
            (
                if baked.tiles.extended_count(None) > 0 {
                    "geometry_candidate"
                } else {
                    "native_candidate"
                },
                relative.clone(),
            )
        } else if baked.floor {
            ("structure_candidate", format!("{relative}/floor.lua"))
        } else {
            ("no_candidate", String::new())
        };
        writeln!(
            archive_report,
            "{archive}\t{kind}\t{}\t{}\t{}\t{}\t{destination}\t{}",
            baked.tiles.native_tiles,
            baked.tiles.faces + baked.floor_faces,
            baked.tiles.seams,
            baked.tiles.skipped + baked.issues,
            baked.detail.replace(['\r', '\n', '\t'], " "),
        )?;
        let mut chart_paths = BTreeMap::new();
        for map in maps {
            let row = map_coverage(
                map,
                output,
                archive,
                &relative,
                &baked,
                &mut chart_paths,
                &world,
                simplify,
            )?;
            reports.insert(map.id, (map.name, archive, row));
        }
        eprintln!(
            "{archive}: {kind} ({} native tiles, {} structural faces)",
            baked.tiles.native_tiles, baked.floor_faces
        );
    }

    let mut available = 0;
    for (&id, (name, archive, row)) in &reports {
        if !row.path.is_empty() {
            available += 1;
            if row.status != "verified" {
                let key = if row.status == "residence_candidate" {
                    "residence"
                } else if row.path.ends_with(".lua") {
                    "floor"
                } else {
                    "atlas"
                };
                let required = match key {
                    "floor" => output.join(&row.path),
                    "residence" => output.join(&row.path).join("layouts.lua"),
                    _ => output.join(&row.path).join("manifest.lua"),
                };
                if !required.is_file() {
                    return Err(format!("missing map {id} output").into());
                }
                rows.push_str(&format!("\t\t[{id}] = {{{key}=\"{}\"}},\n", row.path));
            }
        }
        report_map(&mut map_report, id, name, archive, row)?;
    }
    report_map(
        &mut map_report,
        "zone:304",
        "Miller's Ranch",
        "wdb/event_dungeon/eventdgn_pet_system.wdb",
        &Coverage::available(
            "verified",
            "terrain-refined/millers-ranch-integrated.lua".to_owned(),
            0,
            "existing runtime-zone catalog",
        ),
    )?;
    map_report.flush()?;
    archive_report.flush()?;
    tiled::add_catalog(output, &rows)?;
    eprintln!("Map coverage: {available}/{} displayed maps have an atlas or candidate. See candidates/maps.tsv for details.",reports.len());
    Ok(())
}
