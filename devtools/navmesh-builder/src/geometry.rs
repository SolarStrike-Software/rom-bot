mod collision;
pub mod residence;

use crate::{
    archive::{Key, Point, Result, Terrain, World},
    mesh::{self, Mesh},
    models::{self, Fdb, Transform, Triangle},
    regional, simplify,
    tiled::{self, Border},
    write_mesh,
};
use collision::Collision;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    io::{BufWriter, Write},
    path::Path,
};

const SIDE: usize = 121;
const STEP: f64 = 4.0;
const GRADE: f64 = 0.65;
const FLOOR_TOLERANCE: f64 = 0.2;
const SURVEY_AREA: f64 = 1600.0;
const REGION_SURVEY_LIMIT: usize = 12;
const SURVEY_SECTOR: f64 = 1920.0;

#[derive(Default)]
struct Counts {
    dry_terrain: usize,
    collision_floor: usize,
    water: usize,
    slope: usize,
    blocked: usize,
    layers: Option<Point>,
    conflicts: usize,
}

#[derive(Default)]
struct Component {
    added_area: f64,
    area: f64,
    anchor: Point,
    supported: bool,
    tiles: BTreeSet<Key>,
}

struct Tile {
    border: Border,
    components: BTreeMap<usize, Component>,
    changed: bool,
}

struct Survey {
    priority: u8,
    reason: &'static str,
    from: Point,
    to: Point,
    detail: String,
}

pub struct Geometry {
    id: u32,
    bounds: [i32; 4],
    charts: Vec<(u32, [i32; 4])>,
    outdoor: bool,
    collision: Collision,
    tiles: BTreeMap<Key, Tile>,
    listed: BTreeSet<Key>,
    surveys: Vec<Survey>,
    report: Vec<(Key, &'static str, bool, Counts)>,
    new_tiles: BTreeSet<Key>,
    chart_sample: Option<(f64, Point)>,
}

pub fn build_map(
    game: &Path,
    output: &Path,
    id: u32,
    archive: &str,
    mut bounds: [i32; 4],
    fdb: &Fdb,
    simplify: bool,
) -> Result<()> {
    let data = crate::archive::open(&game.join(archive), None)?;
    let world = World::new(&data, true).or_else(|error| {
        if error.to_string() == "missing WDB table pathds_graphs" {
            World::new(&data, false)
        } else {
            Err(error)
        }
    })?;
    let outdoor = archive.starts_with("wdb/world/");
    if !outdoor || !tiled::valid_bounds(bounds) {
        bounds = world.tile_extent()?.map(|value| value as i32);
    }
    let placements = models::placements(&data)?;
    let mut geometry = Geometry::new(
        id,
        bounds,
        outdoor,
        archive.starts_with("wdb/tile_dungeon/"),
        fdb,
        &placements,
    );
    let relative = format!("geometry/{id}/atlas");
    let atlas = output.join(&relative);
    geometry.bake_remaining(&world, &atlas, simplify, false)?;
    geometry.finish(&atlas, output, None)
}

fn select_candidate(output: &Path, id: u32, relative: &str, tiles: usize) -> Result<()> {
    let catalog = output.join("catalog.lua");
    let text = fs::read_to_string(&catalog)?;
    let prefix = format!("[{id}] = ");
    let retained: String = text
        .split_inclusive('\n')
        .filter(|row| !row.trim_start().starts_with(&prefix))
        .collect();
    fs::write(catalog, retained)?;
    tiled::add_catalog(output, &format!("\t\t[{id}] = {{atlas=\"{relative}\"}},\n"))?;
    let report = output.join("candidates/maps.tsv");
    if report.is_file() {
        let text = fs::read_to_string(&report)?;
        let mut updated = String::new();
        for row in text.lines() {
            if row
                .split('\t')
                .next()
                .and_then(|key| key.parse::<u32>().ok())
                == Some(id)
            {
                let prefix = row.splitn(4, '\t').take(3).collect::<Vec<_>>().join("\t");
                updated.push_str(&format!("{prefix}\tgeometry_candidate\t{tiles}\t{relative}\toffline terrain and collision candidate"));
            } else {
                updated.push_str(row);
            }
            updated.push('\n');
        }
        fs::write(report, updated)?;
    }
    Ok(())
}

impl Geometry {
    pub fn new(
        id: u32,
        bounds: [i32; 4],
        outdoor: bool,
        tiled: bool,
        fdb: &Fdb,
        placements: &[(Vec<u8>, Transform)],
    ) -> Self {
        Self::shared(id, bounds, Vec::new(), outdoor, tiled, fdb, placements)
    }

    pub fn shared(
        id: u32,
        bounds: [i32; 4],
        charts: Vec<(u32, [i32; 4])>,
        outdoor: bool,
        tiled: bool,
        fdb: &Fdb,
        placements: &[(Vec<u8>, Transform)],
    ) -> Self {
        eprintln!("Reading terrain and authored collision for map {id}");
        let extent = charts
            .iter()
            .fold(bounds, |[x0, z0, x1, z1], &(_, [a, b, c, d])| {
                [x0.min(a), z0.min(b), x1.max(c), z1.max(d)]
            });
        Self {
            id,
            bounds,
            charts,
            outdoor,
            collision: Collision::load(fdb, placements, extent, tiled),
            tiles: BTreeMap::new(),
            listed: BTreeSet::new(),
            surveys: Vec::new(),
            report: Vec::new(),
            new_tiles: BTreeSet::new(),
            chart_sample: None,
        }
    }

    pub fn intersects(&self, key: Key) -> bool {
        self.chart_for(key, 0).is_some()
    }

    fn chart_for(&self, key: Key, margin: i32) -> Option<[i32; 4]> {
        let (x, z) = tiled::origin(key);
        std::iter::once(self.bounds)
            .chain(self.charts.iter().map(|&(_, bounds)| bounds))
            .find(|&[x0, z0, x1, z1]| {
                tiled::meets(x, z, [x0 - margin, z0 - margin, x1 + margin, z1 + margin])
            })
    }

    // Preserve the original face prefix and its vertex IDs. Regional seams
    // can then be remapped by looking up the same faces in the expanded mesh.
    pub fn augment(&mut self, world: &World, key: Key, source: Key, mesh: &mut Mesh) {
        self.augment_guarded(world, key, source, mesh, None);
    }

    pub fn augment_guarded(
        &mut self,
        world: &World,
        key: Key,
        source: Key,
        mesh: &mut Mesh,
        guard: Option<&dyn Fn(Triangle) -> bool>,
    ) {
        let (x, z) = tiled::origin(key);
        let (x, z) = (f64::from(x), f64::from(z));
        let native = match world.nodes(source) {
            Ok(nodes) => nodes.is_some_and(|n| !n.is_empty()),
            Err(err) => {
                self.survey(
                    3,
                    "native_decode",
                    [x + 240.0, 0.0, z + 240.0],
                    [x + 240.0, 0.0, z + 240.0],
                    err.to_string(),
                );
                false
            }
        };
        let terrain = match world.terrain(source) {
            Ok(tile) if (tile.x, tile.z) == (x, z) => tile,
            Ok(_) => {
                self.unresolved(
                    key,
                    "terrain_decode",
                    "Terrain grid does not match its tile",
                    native,
                );
                return;
            }
            Err(err) => {
                self.unresolved(key, "terrain_decode", &err.to_string(), native);
                return;
            }
        };
        if terrain.water.is_none() {
            self.unresolved(
                key,
                "water_decode",
                "Water bounds or transform could not be verified",
                native,
            );
            return;
        }
        self.augment_decoded(key, &terrain, native, mesh, guard, true);
    }

    pub(crate) fn augment_decoded(
        &mut self,
        key: Key,
        terrain: &Terrain,
        native: bool,
        mesh: &mut Mesh,
        guard: Option<&dyn Fn(Triangle) -> bool>,
        allow_ground: bool,
    ) {
        let (x, z) = (terrain.x, terrain.z);
        let bounds = self.chart_for(key, 0).unwrap_or(self.bounds);
        let counts = generate(
            terrain,
            bounds,
            self.outdoor,
            allow_ground,
            &self.collision,
            mesh,
            guard,
        );
        if let Some(point) = counts.layers {
            self.survey(
                3,
                "overlapping_floors",
                point,
                point,
                format!(
                    "{} has separated authored elevations. Check entrances and floor choice.",
                    tiled::name(key)
                ),
            );
        }
        if counts.conflicts > 0 {
            let p = [
                x + 240.0,
                mesh::height_at(terrain, x + 240.0, z + 240.0),
                z + 240.0,
            ];
            self.survey(
                2,
                "surface_conflict",
                p,
                p,
                format!(
                    "{}: {} colliding surface edges excluded",
                    tiled::name(key),
                    counts.conflicts
                ),
            );
        }
        let status = if counts.dry_terrain + counts.collision_floor > 0 {
            "extended"
        } else if self.outdoor && !allow_ground {
            "no_ground_evidence"
        } else {
            "no_addition"
        };
        self.report.push((key, status, native, counts));
    }

    pub(crate) fn bulk_report(&self, atlas: &Path) -> Result<()> {
        fs::create_dir_all(atlas)?;
        let mut report = BufWriter::new(fs::File::create_new(atlas.join("geometry.tsv"))?);
        writeln!(report, "tile\tstatus\tnative_nodes\tterrain_faces_added\tcollision_faces_added\twater_rejections\tslope_rejections\tclearance_rejections\tsurface_conflicts")?;
        self.write_tile_rows(&mut report)?;
        report.flush()?;
        if !self.collision.issues.is_empty() {
            let mut issues =
                BufWriter::new(fs::File::create_new(atlas.join("collision-issues.tsv"))?);
            writeln!(issues, "asset\tplacements\tx\ty\tz")?;
            for (asset, (count, [x, y, z])) in &self.collision.issues {
                let asset = asset.replace(['\t', '\r', '\n'], " ");
                writeln!(issues, "{asset}\t{count}\t{x:.2}\t{y:.2}\t{z:.2}")?;
            }
            issues.flush()?;
        }
        Ok(())
    }

    pub(crate) fn can_simplify(&self, terrain: &Terrain) -> bool {
        terrain.water == Some(f64::NEG_INFINITY) && !self.collision.has_tile(terrain.x, terrain.z)
    }

    pub(crate) fn unresolved(
        &mut self,
        key: Key,
        reason: &'static str,
        detail: &str,
        native: bool,
    ) {
        let (x, z) = tiled::origin(key);
        let p = [f64::from(x) + 240.0, 0.0, f64::from(z) + 240.0];
        self.report.push((key, reason, native, Counts::default()));
        self.survey(2, reason, p, p, format!("{}: {detail}", tiled::name(key)));
    }

    pub fn observe(&mut self, key: Key, mesh: &Mesh, existing: usize, supported: bool) {
        self.listed.insert(key);
        if self.chart_for(key, 480).is_none() {
            return;
        }
        let (roots, edges) = tiled::topology(mesh);
        let border = tiled::border_from(mesh, tiled::origin(key), &roots, &edges);
        let mut components = BTreeMap::<_, Component>::new();
        for (i, (face, root)) in mesh.faces.iter().zip(roots).enumerate() {
            let tri = face.map(|v| mesh.vertices[v]);
            let area = models::cross(tri[0], tri[1], tri[2]) * 0.5;
            let anchor =
                std::array::from_fn(|axis| (tri[0][axis] + tri[1][axis] + tri[2][axis]) / 3.0);
            let c = components.entry(root).or_default();
            if c.area == 0.0 {
                c.anchor = anchor;
            }
            c.area += area;
            if i >= existing {
                c.added_area += area;
                let [x, _, z] = anchor;
                let [x0, z0, x1, z1] = self.bounds.map(f64::from);
                if x >= x0 && x <= x1 && z >= z0 && z <= z1 {
                    let edge = (x - x0).min(x1 - x).min(z - z0).min(z1 - z);
                    if self
                        .chart_sample
                        .map_or(true, |(distance, _)| edge < distance)
                    {
                        self.chart_sample = Some((edge, anchor));
                    }
                }
            } else {
                c.supported |= supported;
            }
        }
        self.tiles.insert(
            key,
            Tile {
                border,
                components,
                changed: mesh.faces.len() > existing,
            },
        );
    }

    fn survey(
        &mut self,
        priority: u8,
        reason: &'static str,
        from: Point,
        to: Point,
        detail: String,
    ) {
        self.surveys.push(Survey {
            priority,
            reason,
            from,
            to,
            detail,
        });
    }

    pub fn bake_remaining(
        &mut self,
        world: &World,
        atlas: &Path,
        simplify: bool,
        shared: bool,
    ) -> Result<()> {
        fs::create_dir_all(atlas.join("tiles"))?;
        let total = world.keys().count();
        for (index, source) in world.keys().enumerate() {
            if total > 500 && index % 500 == 0 {
                eprintln!("Map {}: {index}/{total} terrain chunks checked", self.id);
            }
            let key = if shared {
                source
            } else {
                let tile = match world.terrain(source) {
                    Ok(tile) => tile,
                    Err(err) => {
                        self.unresolved(source, "terrain_decode", &err.to_string(), false);
                        continue;
                    }
                };
                let Some(key) = key_at(tile.x, tile.z) else {
                    self.unresolved(
                        source,
                        "terrain_decode",
                        "Tile origin outside the runtime grid",
                        false,
                    );
                    continue;
                };
                key
            };
            if !self.intersects(key) || self.listed.contains(&key) {
                continue;
            }
            let mut mesh = Mesh::default();
            self.augment(world, key, source, &mut mesh);
            if mesh.faces.is_empty() {
                continue;
            }
            let (x, z) = tiled::origin(key);
            let mesh = if simplify {
                simplify::open_ground(&mesh, x, z).unwrap_or(mesh)
            } else {
                mesh
            };
            self.new_tiles.insert(key);
            self.observe(key, &mesh, 0, false);
            write_mesh(
                &atlas.join(format!("tiles/{}.lua", tiled::name(key))),
                &mesh,
            )?;
        }
        Ok(())
    }

    pub fn finish(
        mut self,
        atlas: &Path,
        output: &Path,
        shared_world: Option<&World>,
    ) -> Result<()> {
        let shared = shared_world.is_some();
        let manifest_path = atlas.join("manifest.lua");
        let previous = shared
            .then(|| fs::read_to_string(&manifest_path))
            .transpose()?;
        let old_seams = previous
            .as_deref()
            .map(regional::manifest_parts)
            .transpose()?;
        let existing: HashSet<_> = old_seams
            .map(|(_, seams, _)| {
                seams
                    .lines()
                    .filter_map(seam_endpoints)
                    .map(ordered_link)
                    .collect()
            })
            .unwrap_or_default();
        let mut terrain = HashMap::new();
        let mut seam_rows = Vec::new();
        let mut recovered = Vec::new();
        let mut links = Vec::new();
        let mut mismatches = Vec::new();
        for (&a, tile) in &self.tiles {
            for b in [(a.0 + 1, a.1), (a.0, a.1 + 1)] {
                let Some(other) = self.tiles.get(&b) else {
                    continue;
                };
                if !tile.changed && !other.changed {
                    continue;
                }
                let mut paired = HashSet::new();
                for (ra, rb, edge) in tiled::matching_edges(&tile.border, &other.border) {
                    paired.insert((ra, rb));
                    let endpoints = ((a, ra), (b, rb));
                    if shared && !existing.contains(&ordered_link(endpoints)) {
                        seam_rows.push(tiled::seam_row(a, b, ra, rb, edge));
                    }
                    links.push(endpoints);
                }
                for candidate in tiled::nearby_edges(&tile.border, &other.border) {
                    let (ra, rb) = candidate.roots;
                    let endpoints = ((a, ra), (b, rb));
                    if candidate.span[3] - candidate.span[2] < 2
                        || paired.contains(&(ra, rb))
                        || existing.contains(&ordered_link(endpoints))
                    {
                        continue;
                    }
                    if candidate.delta() > 0.02 {
                        let Some(world) = shared_world else { continue };
                        for key in [a, b] {
                            terrain.entry(key).or_insert_with(|| {
                                world.terrain(key).ok().filter(|tile| {
                                    (tile.x as i32, tile.z as i32) == tiled::origin(key)
                                })
                            });
                        }
                        let (Some(left), Some(right)) = (&terrain[&a], &terrain[&b]) else {
                            continue;
                        };
                        if !verified_seam(left, right, &candidate, &self.collision) {
                            continue;
                        }
                    }
                    paired.insert((ra, rb));
                    recovered.push(tiled::recovered_seam_row(a, b, &candidate));
                    links.push(endpoints);
                }
                if paired.is_empty() {
                    if let Some(mismatch) = height_mismatch(&tile.border, &other.border) {
                        mismatches.push((a, b, mismatch));
                    }
                }
            }
        }
        for (a, b, (from, to)) in mismatches {
            self.survey(
                2,
                "border_height",
                from,
                to,
                format!(
                    "{} to {}: overlapping edge spans at different elevations",
                    tiled::name(a),
                    tiled::name(b)
                ),
            );
        }
        if let Some((tiles, seams, transfers)) = old_seams {
            let mut merged = String::from(tiles);
            for key in &self.new_tiles {
                merged.push_str(&format!("[\"{}\"]=true,\n", tiled::name(*key)));
            }
            merged.push_str("},seams={");
            merged.push_str(seams);
            for row in seam_rows.iter().chain(&recovered) {
                merged.push('\n');
                merged.push_str(row);
            }
            merged.push_str("\n},");
            merged.push_str(transfers);
            for row in seams.lines() {
                if let Some((a, b)) = seam_endpoints(row) {
                    links.push((a, b));
                }
            }
            fs::write(manifest_path, merged)?;
        } else {
            if self.tiles.is_empty() {
                self.survey(
                    1,
                    "empty_geometry",
                    [0.0; 3],
                    [0.0; 3],
                    "No walkable geometry decoded for this map".to_owned(),
                );
            } else {
                tiled::write_manifest_with_extra(
                    atlas,
                    &self.tiles.iter().map(|(&k, t)| (k, &t.border)).collect(),
                    &recovered,
                )?;
            }
        }
        if self.tiles.values().any(|tile| tile.changed) && !matches!(self.id, 1 | 2 | 301 | 10000) {
            let relative = if shared {
                "world".to_owned()
            } else {
                format!("geometry/{}/atlas", self.id)
            };
            select_candidate(output, self.id, &relative, self.listed.len())?;
        }
        self.write_report(output, &links, recovered.len())
    }

    fn write_report(
        mut self,
        output: &Path,
        links: &[(RegionEnd, RegionEnd)],
        recovered: usize,
    ) -> Result<()> {
        let folder = output.join("geometry").join(self.id.to_string());
        fs::create_dir_all(&folder)?;
        let mut coverage = BufWriter::new(fs::File::create_new(folder.join("tiles.tsv"))?);
        writeln!(coverage,"tile\tstatus\tnative_nodes\tterrain_faces_added\tcollision_faces_added\twater_rejections\tslope_rejections\tclearance_rejections\tsurface_conflicts")?;
        self.report.sort_by_key(|r| r.0);
        self.write_tile_rows(&mut coverage)?;
        coverage.flush()?;
        if !self.charts.is_empty() {
            let mut charts = BufWriter::new(fs::File::create_new(
                output.join("geometry/shared-charts.tsv"),
            )?);
            writeln!(
                charts,
                "map_id\tintersecting_chunks_examined\tintersecting_chunks_extended"
            )?;
            for (id, bounds) in
                std::iter::once((self.id, self.bounds)).chain(self.charts.iter().copied())
            {
                let (mut examined, mut extended) = (0, 0);
                for &(key, status, _, _) in &self.report {
                    let (x, z) = tiled::origin(key);
                    if tiled::meets(x, z, bounds) {
                        examined += 1;
                        extended += usize::from(status == "extended");
                    }
                }
                writeln!(charts, "{id}\t{examined}\t{extended}")?;
            }
            charts.flush()?;
        }
        for (asset, (count, p)) in std::mem::take(&mut self.collision.issues) {
            self.survey(
                1,
                "collision_decode",
                p,
                p,
                format!("{asset}: {count} placements. Confirm collision or add decoder support."),
            );
        }

        let mut index = BTreeMap::<RegionEnd, usize>::new();
        for (&key, tile) in &self.tiles {
            for root in tile.components.keys() {
                index.insert((key, *root), index.len());
            }
        }
        let mut parents: Vec<_> = (0..index.len()).collect();
        for (a, b) in links {
            if let (Some(&a), Some(&b)) = (index.get(a), index.get(b)) {
                let a = tiled::root(&mut parents, a);
                let b = tiled::root(&mut parents, b);
                parents[a] = b;
            }
        }
        let mut regions = BTreeMap::<_, Component>::new();
        for (&(key, root), &id) in &index {
            let source = &self.tiles[&key].components[&root];
            let dest = regions.entry(tiled::root(&mut parents, id)).or_default();
            if dest.added_area == 0.0 && source.added_area > 0.0 {
                dest.anchor = source.anchor;
            }
            dest.added_area += source.added_area;
            dest.supported |= source.supported;
            dest.tiles.insert(key);
        }
        let mut region_report = BufWriter::new(fs::File::create_new(folder.join("regions.tsv"))?);
        writeln!(
            region_report,
            "region\ttiles\tadded_xz_area\tconnected_to_baseline\tx\ty\tz"
        )?;
        let (mut total, mut connected, mut fragments) = (0.0, 0.0, 0);
        let mut unattached = Vec::new();
        for (id, region) in regions {
            if region.added_area <= 0.0 {
                continue;
            }
            let [x, y, z] = region.anchor;
            writeln!(
                region_report,
                "{id}\t{}\t{:.1}\t{}\t{x:.2}\t{y:.2}\t{z:.2}",
                region.tiles.len(),
                region.added_area,
                region.supported
            )?;
            total += region.added_area;
            if region.supported {
                connected += region.added_area;
            } else if region.added_area >= SURVEY_AREA {
                unattached.push((id, region));
            } else {
                fragments += 1;
            }
        }
        unattached.sort_by(|(_, a), (_, b)| b.added_area.total_cmp(&a.added_area));
        let deferred = unattached.len().saturating_sub(REGION_SURVEY_LIMIT);
        for (id, region) in unattached.into_iter().take(REGION_SURVEY_LIMIT) {
            self.survey(2,"unattached_region",region.anchor,region.anchor,
                format!("Region {id}, {} tiles and {:.0} square units of added floor. Check one entrance or representative route.",region.tiles.len(),region.added_area));
        }
        region_report.flush()?;
        if let Some((_, from)) = self.chart_sample {
            let [x0, z0, x1, z1] = self.bounds.map(f64::from);
            let [x, y, z] = from;
            let (_, to) = [
                (x - x0, [x0 - 4.0, y, z]),
                (x1 - x, [x1 + 4.0, y, z]),
                (z - z0, [x, y, z0 - 4.0]),
                (z1 - z, [x, y, z1 + 4.0]),
            ]
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
            self.survey(
                3,
                "gameplay_boundary",
                from,
                to,
                "The chart is a bake extent. Compare displayed map names along a safe approach."
                    .to_owned(),
            );
        }
        // Keep representative locations for repetitive neighboring issues.
        // The tile and region reports retain the complete diagnostic counts.
        let mut sectors = HashSet::new();
        self.surveys.retain(|survey| {
            !matches!(
                survey.reason,
                "border_height" | "overlapping_floors" | "surface_conflict"
            ) || sectors.insert((
                survey.reason,
                (survey.from[0] / SURVEY_SECTOR).floor() as i32,
                (survey.from[2] / SURVEY_SECTOR).floor() as i32,
            ))
        });
        self.surveys
            .sort_by(|a, b| (a.priority, a.reason).cmp(&(b.priority, b.reason)));
        let mut queue = BufWriter::new(fs::File::create_new(folder.join("surveys.tsv"))?);
        writeln!(
            queue,
            "priority\treason\tstart_x\tstart_y\tstart_z\tend_x\tend_y\tend_z\tdetail"
        )?;
        for survey in &self.surveys {
            let [x, y, z] = survey.from;
            let [ex, ey, ez] = survey.to;
            let detail = survey.detail.replace(['\t', '\r', '\n'], " ");
            writeln!(
                queue,
                "{}\t{}\t{x:.2}\t{y:.2}\t{z:.2}\t{ex:.2}\t{ey:.2}\t{ez:.2}\t{detail}",
                survey.priority, survey.reason
            )?;
        }
        queue.flush()?;
        let processed = self.report.len();
        let decoded = self
            .report
            .iter()
            .filter(|(_, status, _, _)| *status == "extended" || *status == "no_addition")
            .count();
        let terrain: usize = self.report.iter().map(|r| r.3.dry_terrain).sum();
        let collision: usize = self.report.iter().map(|r| r.3.collision_floor).sum();
        fs::write(folder.join("coverage.tsv"),format!(
            "map\tchunks_examined\tchunks_decoded\tnew_tiles\tterrain_faces_before_simplification\tcollision_faces_before_simplification\tcollision_placements\tadded_xz_area\tconnected_xz_area\tsmall_unattached_regions\tother_unattached_regions\tsurvey_items\tlive_verified_added_area\trecovered_seams\n{}\t{processed}\t{decoded}\t{}\t{terrain}\t{collision}\t{}\t{total:.1}\t{connected:.1}\t{fragments}\t{deferred}\t{}\t0\t{recovered}\n",
            self.id,self.new_tiles.len(),self.collision.placements,self.surveys.len()
        ))?;
        eprintln!("Geometry map {}: {decoded}/{processed} decoded chunks, {} new tiles, {terrain} terrain and {collision} collision faces before simplification, {connected:.0} connected of {total:.0} added square units, {recovered} recovered seams, {} survey items",self.id,self.new_tiles.len(),self.surveys.len());
        Ok(())
    }
    fn write_tile_rows(&self, output: &mut impl Write) -> Result<()> {
        for (key, status, native, c) in &self.report {
            writeln!(
                output,
                "{}\t{status}\t{native}\t{}\t{}\t{}\t{}\t{}\t{}",
                tiled::name(*key),
                c.dry_terrain,
                c.collision_floor,
                c.water,
                c.slope,
                c.blocked,
                c.conflicts
            )?;
        }
        Ok(())
    }
}

fn key_at(x: f64, z: f64) -> Option<Key> {
    let a = x / 480.0 + 96.0;
    let b = z / 480.0 + 96.0;
    (a.fract() == 0.0 && b.fract() == 0.0 && a >= 0.0 && b >= 0.0 && a < 65535.0 && b < 65535.0)
        .then_some((a as u16, b as u16))
}

type RegionEnd = (Key, usize);

fn ordered_link((a, b): (RegionEnd, RegionEnd)) -> (RegionEnd, RegionEnd) {
    (a.min(b), a.max(b))
}

fn verified_seam(
    left: &Terrain,
    right: &Terrain,
    candidate: &tiled::SeamCandidate,
    scene: &Collision,
) -> bool {
    let [axis, line, lo, hi] = candidate.span;
    if hi - lo > 4 || !matches!(axis, 0 | 2) {
        return false;
    }
    let (line, lo, hi) = (f64::from(line), f64::from(lo), f64::from(hi));
    let left_along = if axis == 0 { left.z } else { left.x };
    let right_along = if axis == 0 { right.z } else { right.x };
    let (left_across, right_across) = if axis == 0 {
        (left.x, right.x)
    } else {
        (left.z, right.z)
    };
    if left_along != right_along
        || left_across + 480.0 != line
        || right_across != line
        || lo < left_along
        || hi > left_along + 480.0
        || left.water.is_none()
        || right.water.is_none()
    {
        return false;
    }
    let span_point = |along| {
        if axis == 0 {
            (line, along)
        } else {
            (along, line)
        }
    };
    // The source height is piecewise linear on the border. Check endpoints
    // and any source-grid break inside the span against both baked edges.
    let first_break = left_along + ((lo - left_along) / 7.5).ceil() * 7.5;
    for along in [lo, hi, first_break.clamp(lo, hi)] {
        let (x, z) = span_point(along);
        let expected = [mesh::height_at(left, x, z), mesh::height_at(right, x, z)];
        let t = (along - lo) / (hi - lo);
        if (expected[0] - expected[1]).abs() > 0.06
            || candidate
                .heights
                .iter()
                .zip(expected)
                .any(|(baked, ground)| (baked[0] + (baked[1] - baked[0]) * t - ground).abs() > 0.04)
        {
            return false;
        }
    }
    let along = lo.min(left_along + 476.0);
    for (tile, across) in [(left, line - 4.0), (right, line)] {
        let (x, z) = if axis == 0 {
            (across, along)
        } else {
            (along, across)
        };
        if !clear_seam_strip(tile, scene, x, z) {
            return false;
        }
    }
    true
}

#[cfg(test)]
#[test]
fn recovered_seam_requires_both_edges_to_match_nearby_raw_ground() {
    let tile = |x, y| Terrain {
        x,
        z: 0.0,
        height: vec![y; 65 * 65],
        water: Some(f64::NEG_INFINITY),
        water_layers: Vec::new(),
    };
    let a = tile(0.0, 5.0);
    let b = tile(480.0, 5.05);
    let mut seam = tiled::SeamCandidate {
        roots: (0, 0),
        span: [0, 480, 200, 204],
        heights: [[5.0; 2], [5.05; 2]],
    };
    let scene = Collision::default();
    assert!(verified_seam(&a, &b, &seam, &scene));
    assert!(!verified_seam(&a, &tile(480.0, 5.25), &seam, &scene));
    seam.heights[1] = [5.14; 2];
    assert!(!verified_seam(&a, &b, &seam, &scene));
}

fn clear_seam_strip(tile: &Terrain, scene: &Collision, x: f64, z: f64) -> bool {
    let source_span =
        |p: f64, o: f64| ((p - o) / 7.5).floor() as usize..((p + 4.0 - o) / 7.5).ceil() as usize;
    for row in source_span(z, tile.z) {
        for col in source_span(x, tile.x) {
            let k = row * 65 + col;
            let [a, b, c, d] = [k, k + 1, k + 65, k + 66].map(|i| tile.height[i]);
            if (b - a).hypot(c - a).max((d - b).hypot(d - c)) > GRADE * 7.5 {
                return false;
            }
        }
    }
    let vertex = |x, z| [x, mesh::height_at(tile, x, z), z];
    let [a, b, c, d] = [
        vertex(x, z),
        vertex(x + 4.0, z),
        vertex(x, z + 4.0),
        vertex(x + 4.0, z + 4.0),
    ];
    let water = tile.water_over(x, z, x + 4.0, z + 4.0) + 0.25;
    [a, b, c, d].iter().all(|p| p[1] > water)
        && scene.clear(x, z, [a, b, c])
        && scene.clear(x, z, [b, d, c])
}

fn seam_endpoints(row: &str) -> Option<(RegionEnd, RegionEnd)> {
    let mut parts = row.split('"').skip(1).step_by(2);
    let parse = |s: &str| {
        let (tile, root) = s.split_once('/')?;
        let (x, z) = tile.split_once('-')?;
        Some(((x.parse().ok()?, z.parse().ok()?), root.parse().ok()?))
    };
    Some((parse(parts.next()?)?, parse(parts.next()?)?))
}

fn height_mismatch(a: &Border, b: &Border) -> Option<(Point, Point)> {
    let mut best: Option<(f64, Point, Point)> = None;
    for (&[axis, line, lo, hi], spans) in a {
        for (_, ya) in spans {
            for (_, yb) in b.get(&[axis, line, lo, hi]).into_iter().flatten() {
                let diff = (ya[0] - yb[0]).abs().max((ya[1] - yb[1]).abs());
                if diff <= 0.02 || diff > 8.0 || best.is_some_and(|(old, _, _)| old <= diff) {
                    continue;
                }
                let along = (f64::from(lo) + f64::from(hi)) * 0.5;
                let point = |y: &[f64; 2], offset: f64| {
                    let (x, z) = if axis == 0 {
                        (f64::from(line) + offset, along)
                    } else {
                        (along, f64::from(line) + offset)
                    };
                    [x, (y[0] + y[1]) * 0.5, z]
                };
                best = Some((diff, point(ya, -2.0), point(yb, 2.0)));
            }
        }
    }
    best.map(|(_, a, b)| (a, b))
}

fn generate(
    terrain: &Terrain,
    bounds: [i32; 4],
    outdoor: bool,
    allow_ground: bool,
    collision: &Collision,
    mesh: &mut Mesh,
    guard: Option<&dyn Fn(Triangle) -> bool>,
) -> Counts {
    let mut counts = Counts::default();
    let mut gaps = Vec::new();
    let mut generated = HashSet::new();
    let scene = collision.has_tile(terrain.x, terrain.z);
    let ground = outdoor && allow_ground;
    if !ground && !scene {
        return counts;
    }
    let [x0, z0, x1, z1] = bounds.map(f64::from);
    let mut points = Vec::with_capacity(SIDE * SIDE);
    let authored_floors = scene && guard.is_none();
    let mut surfaces = Vec::with_capacity(if authored_floors { SIDE * SIDE } else { 0 });
    for i in 0..SIDE {
        for j in 0..SIDE {
            let x = terrain.x + STEP * i as f64;
            let z = terrain.z + STEP * j as f64;
            let y = mesh::height_at(terrain, x, z);
            points.push([x, mesh::rounded(y), z]);
            if authored_floors {
                let mut heights = collision.heights(x, z);
                heights.sort_by(f64::total_cmp);
                heights.dedup_by(|a, b| (*a - *b).abs() < FLOOR_TOLERANCE);
                surfaces.push(heights);
            }
        }
    }
    let grades = if ground {
        source_grades(terrain)
    } else {
        Vec::new()
    };
    let key = |p: Point| p.map(|v| (v * 100000.0).round_ties_even() as i64);
    let mut vertices: HashMap<_, _> = mesh
        .vertices
        .iter()
        .enumerate()
        .map(|(i, &p)| (key(p), i))
        .collect();
    let mut previous_faces: HashSet<_> = mesh
        .faces
        .iter()
        .map(|&f| f.map(|i| key(mesh.vertices[i])))
        .collect();
    let mut edges = HashMap::<_, (bool, u8)>::new();
    let edge = |a: usize, b: usize| ((a.min(b), a.max(b)), a < b);
    let face_edges = |[a, b, c]: mesh::Face| [edge(a, b), edge(b, c), edge(c, a)];
    for &face in &mesh.faces {
        for (edge, forward) in face_edges(face) {
            edges
                .entry(edge)
                .and_modify(|use_| use_.1 += 1)
                .or_insert((forward, 1));
        }
    }
    for i in 0..SIDE - 1 {
        for j in 0..SIDE - 1 {
            let k = i * SIDE + j;
            let [x, _, z] = points[k];
            if x < x0 || x + STEP > x1 || z < z0 || z + STEP > z1 {
                continue;
            }
            let water = terrain.water_over(x, z, x + STEP, z + STEP) + 0.25;
            for (half, ids) in [[k, k + SIDE, k + 1], [k + SIDE, k + SIDE + 1, k + 1]]
                .into_iter()
                .enumerate()
            {
                let terrain_face = ids.map(|k| points[k]);
                let first_face = mesh.faces.len();
                let mut add = |tri: Triangle, add_counter: &mut usize, counts: &mut Counts| {
                    if guard.is_some_and(|accept| !accept(tri)) {
                        return;
                    }
                    let keys = tri.map(key);
                    if previous_faces.contains(&keys) {
                        return;
                    }
                    if tri.iter().any(|p| p[1] <= water) {
                        counts.water += 1;
                        return;
                    }
                    if !models::walkable([tri[2], tri[1], tri[0]], GRADE) {
                        counts.slope += 1;
                        return;
                    }
                    if scene && !collision.clear(x, z, tri) {
                        counts.blocked += 1;
                        return;
                    }
                    let face = std::array::from_fn(|j| {
                        *vertices.entry(keys[j]).or_insert_with(|| {
                            mesh.vertices.push(tri[j]);
                            mesh.vertices.len() - 1
                        })
                    });
                    let added_edges = face_edges(face);
                    if added_edges.iter().any(|(edge, forward)| {
                        edges
                            .get(edge)
                            .is_some_and(|&(used, count)| count >= 2 || used == *forward)
                    }) {
                        counts.conflicts += 1;
                        return;
                    }
                    for (edge, forward) in added_edges {
                        edges
                            .entry(edge)
                            .and_modify(|use_| use_.1 += 1)
                            .or_insert((forward, 1));
                    }
                    previous_faces.insert(keys);
                    mesh.faces.push(face);
                    *add_counter += 1;
                };
                let mut terrain_added = 0;
                let mut floor_added = 0;
                if ground {
                    if safe_source(&grades, i, j, half, STEP) {
                        add(terrain_face, &mut terrain_added, &mut counts);
                    } else {
                        counts.slope += 1;
                    }
                }
                let mut floor_min = f64::INFINITY;
                let mut floor_max = f64::NEG_INFINITY;
                if authored_floors {
                    for &first in &surfaces[ids[0]] {
                        let Some(b) = closest(&surfaces[ids[1]], first) else {
                            continue;
                        };
                        let Some(c) = closest(&surfaces[ids[2]], first) else {
                            continue;
                        };
                        let mut tri = terrain_face;
                        for (p, y) in tri.iter_mut().zip([first, b, c]) {
                            p[1] = if outdoor && (p[1] - y).abs() <= FLOOR_TOLERANCE {
                                p[1]
                            } else {
                                mesh::rounded(y)
                            };
                        }
                        if outdoor
                            && terrain_face.iter().zip(tri).any(|(p, q)| {
                                let below = p[1] - q[1];
                                below > FLOOR_TOLERANCE && below < 8.0
                            })
                        {
                            continue;
                        }
                        if ![(0, 1), (1, 2), (2, 0)].into_iter().all(|(a, b)| {
                            let p: Point = std::array::from_fn(|i| (tri[a][i] + tri[b][i]) * 0.5);
                            supports(collision, p)
                        }) {
                            continue;
                        }
                        let midpoint: Point =
                            std::array::from_fn(|i| (tri[0][i] + tri[1][i] + tri[2][i]) / 3.0);
                        if !supports(collision, midpoint) {
                            continue;
                        }
                        let previous = floor_added;
                        add(tri, &mut floor_added, &mut counts);
                        if floor_added > previous {
                            floor_min = floor_min.min(midpoint[1]);
                            floor_max = floor_max.max(midpoint[1]);
                            if floor_max - floor_min >= 8.0
                                || (outdoor
                                    && (midpoint[1] - collision::plane(terrain_face, midpoint))
                                        .abs()
                                        >= 8.0)
                            {
                                counts.layers.get_or_insert(midpoint);
                            }
                        }
                    }
                }
                if terrain_added != 0 {
                    generated.insert(first_face);
                }
                if ground && terrain_added == 0 && !previous_faces.contains(&terrain_face.map(key))
                {
                    gaps.push((i, j, half));
                }
                counts.dry_terrain += terrain_added;
                counts.collision_floor += floor_added;
            }
        }
    }
    if ground {
        counts.dry_terrain += refine_ground(
            terrain, collision, scene, &grades, &gaps, &generated, mesh, guard,
        );
    }
    counts
}

fn supports(collision: &Collision, p: Point) -> bool {
    collision.supports(p, FLOOR_TOLERANCE)
}

fn closest(heights: &[f64], anchor: f64) -> Option<f64> {
    heights
        .iter()
        .copied()
        .filter(|y| (y - anchor).abs() <= GRADE * STEP * 2f64.sqrt())
        .min_by(|a, b| (a - anchor).abs().total_cmp(&(b - anchor).abs()))
}

fn source_grades(terrain: &Terrain) -> Vec<[bool; 2]> {
    (0..64)
        .flat_map(|row| {
            (0..64).map(move |col| {
                let k = row * 65 + col;
                let [a, b, c, d] = [k, k + 1, k + 65, k + 66].map(|i| terrain.height[i]);
                [
                    (b - a).hypot(c - a) <= GRADE * 7.5,
                    (d - c).hypot(d - b) <= GRADE * 7.5,
                ]
            })
        })
        .collect()
}

fn safe_source(grades: &[[bool; 2]], i: usize, j: usize, half: usize, step: f64) -> bool {
    let first = |k: usize| (step * k as f64 / 7.5).floor() as usize;
    let last = |k: usize| (step * (k + 1) as f64 / 7.5).ceil() as usize;
    let sum = step * (i + j + half) as f64;
    for row in first(j)..last(j) {
        for col in first(i)..last(i) {
            // The row/column ranges already require positive overlap on X
            // and Z. These parallel diagonal projections complete the test.
            for (side, gentle) in grades[row * 64 + col].into_iter().enumerate() {
                let native_sum = 7.5 * (row + col + side) as f64;
                if !gentle && sum < native_sum + 7.5 && native_sum < sum + step {
                    return false;
                }
            }
        }
    }
    true
}

#[cfg(test)]
#[test]
fn precise_slope_excludes_the_steep_half() {
    let mut grades = vec![[true, true]; 64 * 64];
    grades[0] = [true, false];
    assert!(safe_source(&grades, 0, 0, 0, STEP));
    assert!(!safe_source(&grades, 0, 0, 1, STEP));
}

fn refine_ground(
    terrain: &Terrain,
    collision: &Collision,
    scene: bool,
    grades: &[[bool; 2]],
    gaps: &[(usize, usize, usize)],
    generated: &HashSet<usize>,
    mesh: &mut Mesh,
    guard: Option<&dyn Fn(Triangle) -> bool>,
) -> usize {
    let (coarse, fine, remaining) = refine_level(
        terrain, collision, scene, grades, gaps, generated, mesh, guard, STEP,
    );
    coarse
        + refine_level(
            terrain,
            collision,
            scene,
            grades,
            &remaining,
            &fine,
            mesh,
            guard,
            STEP * 0.5,
        )
        .0
}

fn refine_level(
    terrain: &Terrain,
    collision: &Collision,
    scene: bool,
    grades: &[[bool; 2]],
    gaps: &[(usize, usize, usize)],
    generated: &HashSet<usize>,
    mesh: &mut Mesh,
    guard: Option<&dyn Fn(Triangle) -> bool>,
    step: f64,
) -> (usize, HashSet<usize>, Vec<(usize, usize, usize)>) {
    if gaps.is_empty() {
        return Default::default();
    }
    let key = |p: Point| p.map(|v| (v * 100000.0).round_ties_even() as i64);
    let xz = |p: Point| [p[0] as i32, p[2] as i32];
    let edge = |a: Point, b: Point| {
        let mut e = [xz(a), xz(b)];
        e.sort_unstable();
        e
    };
    let sorted = |t: Triangle| {
        let mut p = t.map(xz);
        p.sort_unstable();
        p
    };
    let mut existing = HashSet::new();
    let mut neighbors = HashMap::<_, Vec<(usize, usize)>>::new();
    let mut long_edge_parts = HashSet::new();
    for (f, face) in mesh.faces.iter().enumerate() {
        let tri = face.map(|v| mesh.vertices[v]);
        existing.insert(sorted(tri));
        for i in 0..3 {
            let (a, b) = (tri[i], tri[(i + 1) % 3]);
            let span = (a[0] - b[0]).abs().max((a[2] - b[2]).abs());
            if step < STEP && span == STEP {
                let mid = std::array::from_fn(|axis| (a[axis] + b[axis]) * 0.5);
                long_edge_parts.extend([edge(a, mid), edge(mid, b)]);
            }
            neighbors
                .entry(edge(tri[i], tri[(i + 1) % 3]))
                .or_default()
                .push((f, i));
        }
    }
    let point = |x, z| [x, mesh::rounded(mesh::height_at(terrain, x, z)), z];
    let start = mesh.faces.len();
    let mut pending = Vec::new();
    let mut remaining = Vec::new();
    for &(i, j, half) in gaps {
        let x = terrain.x + i as f64 * step;
        let z = terrain.z + j as f64 * step;
        let b = point(x + step, z);
        let c = point(x, z + step);
        let coarse = if half == 0 {
            [point(x, z), b, c]
        } else {
            [b, point(x + step, z + step), c]
        };
        if existing.contains(&sorted(coarse)) {
            continue;
        }
        if step == STEP {
            let (i, j) = (i * 2, j * 2);
            remaining.extend(if half == 0 {
                [(i, j, 0), (i + 1, j, 0), (i, j + 1, 0), (i, j, 1)]
            } else {
                [
                    (i + 1, j, 1),
                    (i + 1, j + 1, 1),
                    (i, j + 1, 1),
                    (i + 1, j + 1, 0),
                ]
            });
        }
        let mut mids: Triangle = std::array::from_fn(|i| {
            let (a, b) = (coarse[i], coarse[(i + 1) % 3]);
            point((a[0] + b[0]) * 0.5, (a[2] + b[2]) * 0.5)
        });
        let mut boundary = [None; 3];
        let mut locked = [false; 3];
        for i in 0..3 {
            let (a, b) = (coarse[i], coarse[(i + 1) % 3]);
            let at_border = |axis: usize, origin: f64| {
                a[axis] == b[axis] && (a[axis] == origin || a[axis] == origin + 480.0)
            };
            if long_edge_parts.contains(&edge(a, b))
                || (step < STEP && (at_border(0, terrain.x) || at_border(2, terrain.z)))
            {
                locked[i] = true;
                continue;
            }
            if let Some(adj) = neighbors.get(&edge(a, b)) {
                if let [(f, k)] = adj.as_slice() {
                    let other = mesh.faces[*f];
                    let midpoint_y = (a[1] + b[1]) * 0.5;
                    // Height-preserving split of geometry from this pass only.
                    if generated.contains(f)
                        && key(a) == key(mesh.vertices[other[(*k + 1) % 3]])
                        && key(b) == key(mesh.vertices[other[*k]])
                        && (midpoint_y - mids[i][1]).abs() <= 0.15
                    {
                        mids[i][1] = midpoint_y;
                        boundary[i] = Some((*f, *k));
                        continue;
                    }
                }
                locked[i] = true;
            }
        }
        let [a, b, c] = coarse;
        let [ab, bc, ca] = mids;
        for (tri, contacts) in [
            ([a, ab, ca], [true, false, true]),
            ([ab, b, bc], [true, true, false]),
            ([ca, bc, c], [false, true, true]),
            ([ab, bc, ca], [false; 3]),
        ] {
            if (0..3).any(|i| contacts[i] && locked[i]) || guard.is_some_and(|accept| !accept(tri))
            {
                continue;
            }
            let left = tri.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
            let bottom = tri.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
            let width = step * 0.5;
            let col = ((left - terrain.x) / width) as usize;
            let row = ((bottom - terrain.z) / width) as usize;
            let upper = usize::from(tri.iter().any(|p| p[0] + p[2] > left + bottom + width));
            if !safe_source(grades, col, row, upper, width)
                || tri.iter().any(|p| {
                    p[1] <= terrain.water_over(left, bottom, left + width, bottom + width) + 0.25
                })
                || !models::walkable([tri[2], tri[1], tri[0]], GRADE)
                || (scene && !collision.clear_square(left, bottom, width, tri))
            {
                continue;
            }
            let joins: [Option<_>; 3] = std::array::from_fn(|i| {
                boundary[i]
                    .filter(|_| contacts[i])
                    .map(|(f, k)| (f, k, mids[i]))
            });
            pending.push((tri, joins));
        }
    }
    // Admit only fine components attached to a coarse stitch by complete 3D edges.
    let mut parents: Vec<_> = (0..pending.len()).collect();
    let mut fine_edges = HashMap::new();
    for (i, (tri, _)) in pending.iter().enumerate() {
        for k in 0..3 {
            let mut edge = [key(tri[k]), key(tri[(k + 1) % 3])];
            edge.sort_unstable();
            if let Some(neighbor) = fine_edges.insert(edge, i) {
                let a = tiled::root(&mut parents, i);
                let b = tiled::root(&mut parents, neighbor);
                parents[a] = b;
            }
        }
    }
    let attached: HashSet<_> = pending
        .iter()
        .enumerate()
        .filter(|(_, (_, joins))| joins.iter().any(Option::is_some))
        .map(|(i, _)| tiled::root(&mut parents, i))
        .collect();
    if attached.is_empty() {
        return (0, HashSet::new(), remaining);
    }
    let mut vertices: HashMap<_, _> = mesh
        .vertices
        .iter()
        .enumerate()
        .map(|(i, &p)| (key(p), i))
        .collect();
    let mut index = |p: Point| {
        *vertices.entry(key(p)).or_insert_with(|| {
            mesh.vertices.push(p);
            mesh.vertices.len() - 1
        })
    };
    let mut additions = Vec::new();
    let mut splits = std::collections::BTreeMap::<_, [Option<usize>; 3]>::new();
    for (i, (tri, joins)) in pending.into_iter().enumerate() {
        if !attached.contains(&tiled::root(&mut parents, i)) {
            continue;
        }
        for (face, side, midpoint) in joins.into_iter().flatten() {
            splits.entry(face).or_default()[side] = Some(index(midpoint));
        }
        additions.push(tri.map(&mut index));
    }
    let fine = (start..start + additions.len()).collect();
    // A stitched fan preserves each untouched edge exactly.
    for (f, mids) in splits {
        let face = mesh.faces[f];
        let (a, b, c) = (
            mesh.vertices[face[0]],
            mesh.vertices[face[1]],
            mesh.vertices[face[2]],
        );
        let center = std::array::from_fn(|i| (a[i] + b[i] + c[i]) / 3.0);
        let id = mesh.vertices.len();
        mesh.vertices.push(center);
        let mut ring = Vec::with_capacity(6);
        for i in 0..3 {
            ring.push(face[i]);
            ring.extend(mids[i]);
        }
        let mut fan = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .map(|(&a, &b)| [id, a, b]);
        mesh.faces[f] = fan.next().expect("nonempty terrain fan");
        additions.extend(fan);
    }
    mesh.faces.extend(additions);
    (mesh.faces.len() - start, fine, remaining)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_unit_faces_join_generated_two_unit_ground() {
        let terrain = Terrain {
            x: 0.0,
            z: 0.0,
            height: vec![0.0; 65 * 65],
            water: Some(f64::NEG_INFINITY),
            water_layers: Vec::new(),
        };
        let mut mesh = Mesh {
            vertices: vec![[6.0, 0.0, 4.0], [6.0, 0.0, 6.0], [4.0, 0.0, 6.0]],
            faces: vec![[0, 1, 2]],
        };
        let (_, fine, _) = refine_level(
            &terrain,
            &Collision::default(),
            false,
            &source_grades(&terrain),
            &[(2, 2, 0)],
            &HashSet::from([0]),
            &mut mesh,
            None,
            2.0,
        );
        assert_eq!(fine.len(), 4);
        let (roots, _) = tiled::topology(&mesh);
        assert!(roots.iter().all(|root| *root == roots[0]));
    }

    #[test]
    fn fine_ground_stitches_to_generated_neighbor_without_splitting_old_faces() {
        let terrain = Terrain {
            x: 0.0,
            z: 0.0,
            height: vec![0.0; 65 * 65],
            water: Some(f64::NEG_INFINITY),
            water_layers: Vec::new(),
        };
        let mut mesh = Mesh {
            vertices: vec![
                [20.0, 0.0, 20.0],
                [24.0, 0.0, 20.0],
                [20.0, 0.0, 24.0],
                [8.0, 0.0, 4.0],
                [8.0, 0.0, 8.0],
                [4.0, 0.0, 8.0],
            ],
            faces: vec![[0, 1, 2], [3, 4, 5]],
        };
        refine_ground(
            &terrain,
            &Collision::default(),
            false,
            &source_grades(&terrain),
            &[(1, 1, 0)],
            &HashSet::from([1]),
            &mut mesh,
            None,
        );
        assert_eq!(mesh.faces[0], [0, 1, 2]);
        assert_eq!(mesh.faces.len(), 9);
        let (roots, _) = tiled::topology(&mesh);
        assert_ne!(roots[0], roots[1]);
        assert!(roots[1..].iter().all(|root| *root == roots[1]));
        let mut isolated = Mesh::default();
        assert_eq!(
            refine_ground(
                &terrain,
                &Collision::default(),
                false,
                &source_grades(&terrain),
                &[(0, 0, 0)],
                &HashSet::new(),
                &mut isolated,
                None,
            ),
            0
        );
        assert!(isolated.vertices.is_empty());
    }

    #[test]
    fn blank_outdoor_tile_needs_evidence_but_keeps_authored_floors() {
        let terrain = Terrain {
            x: 0.0,
            z: 0.0,
            height: vec![0.0; 65 * 65],
            water: Some(f64::NEG_INFINITY),
            water_layers: Vec::new(),
        };
        let bounds = [0, 0, 48, 48];
        let mut collision = Collision::default();
        let mut mesh = Mesh::default();
        let counts = generate(&terrain, bounds, true, false, &collision, &mut mesh, None);
        assert_eq!(counts.dry_terrain, 0);
        assert!(mesh.faces.is_empty());

        let clip = bounds.map(f64::from);
        collision.insert(
            [[8.0, 12.0, 8.0], [8.0, 12.0, 32.0], [32.0, 12.0, 8.0]],
            clip,
            true,
        );
        collision.insert(
            [[32.0, 12.0, 8.0], [8.0, 12.0, 32.0], [32.0, 12.0, 32.0]],
            clip,
            true,
        );
        collision.prepare();
        let counts = generate(&terrain, bounds, true, false, &collision, &mut mesh, None);
        assert_eq!(counts.dry_terrain, 0);
        assert!(counts.collision_floor > 0);
        assert!(mesh.vertices.iter().all(|p| p[1] == 12.0));
    }

    #[test]
    fn geometry_keeps_wall_clearance_and_separate_floors_across_tiles() {
        let mut collision = Collision::default();
        let bounds = [0, 0, 1440, 48];
        let clip = bounds.map(f64::from);
        collision.insert(
            [[48.0, 0.0, 0.0], [48.0, 20.0, 0.0], [48.0, 20.0, 48.0]],
            clip,
            false,
        );
        collision.insert(
            [[48.0, 0.0, 0.0], [48.0, 20.0, 48.0], [48.0, 0.0, 48.0]],
            clip,
            false,
        );
        collision.insert(
            [[128.0, 12.0, 8.0], [128.0, 12.0, 36.0], [152.0, 12.0, 8.0]],
            clip,
            true,
        );
        collision.insert(
            [[152.0, 12.0, 8.0], [128.0, 12.0, 36.0], [152.0, 12.0, 36.0]],
            clip,
            true,
        );
        collision.prepare();
        let mut borders = Vec::new();
        for col in 0..3 {
            let x = f64::from(col) * 480.0;
            let terrain = Terrain {
                x,
                z: 0.0,
                height: vec![0.0; 65 * 65],
                water: Some(f64::NEG_INFINITY),
                water_layers: Vec::new(),
            };
            let mut mesh = Mesh::default();
            let counts = generate(&terrain, bounds, true, true, &collision, &mut mesh, None);
            assert!(counts.dry_terrain > 0);
            let (roots, edges) = tiled::topology(&mesh);
            borders.push(tiled::border_from(&mesh, (x as i32, 0), &roots, &edges));
            if col != 0 {
                continue;
            }
            assert!(counts.blocked > 0 && counts.collision_floor > 0 && counts.layers.is_some());
            let mut ground = None;
            let mut upper = None;
            for (face, root) in mesh.faces.iter().zip(roots) {
                let tri = face.map(|i| mesh.vertices[i]);
                assert!(tri.iter().all(|p| p[0] < 48.0) || tri.iter().all(|p| p[0] > 48.0));
                if tri
                    .iter()
                    .all(|p| (132.0..=144.0).contains(&p[0]) && (12.0..=28.0).contains(&p[2]))
                {
                    if tri[0][1] == 0.0 {
                        ground = Some(root);
                    } else {
                        upper = Some(root);
                    }
                }
            }
            assert_ne!(ground.unwrap(), upper.unwrap());
        }
        let first = tiled::matching_edges(&borders[0], &borders[1]);
        let second = tiled::matching_edges(&borders[1], &borders[2]);
        assert_eq!(first[0].1, second[0].0);
    }
}
