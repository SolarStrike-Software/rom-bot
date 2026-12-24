use crate::{
    archive::{Key, Result, UnsupportedGraph, World},
    geometry::Geometry,
    mesh, simplify, write_mesh,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::{self, BufWriter, Write},
    path::Path,
};

// Steam worldmaptable.db chart rectangle for displayed map 3. The game's
// displayed map ID selects this atlas; the chart is only a tile selection limit.
const RAVENFELL: [i32; 4] = [3195, -1275, 26445, 16170];
pub type Edge = [i32; 4]; // axis, border coordinate, oriented span endpoints
pub type Border = BTreeMap<Edge, Vec<(usize, [f64; 2])>>;

pub fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        parents[i] = parents[parents[i]];
        i = parents[i];
    }
    i
}

type OpenEdges = HashMap<(usize, usize), usize>;

pub fn topology(mesh: &mesh::Mesh) -> (Vec<usize>, OpenEdges) {
    let mut parents: Vec<_> = (0..mesh.faces.len()).collect();
    let mut edges = HashMap::new();
    for (i, &[a, b, c]) in mesh.faces.iter().enumerate() {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let key = (u.min(v), u.max(v));
            if let Some(neighbor) = edges.remove(&key) {
                let a = root(&mut parents, i);
                parents[a] = root(&mut parents, neighbor);
            } else {
                edges.insert(key, i);
            }
        }
    }
    for i in 0..parents.len() {
        parents[i] = root(&mut parents, i);
    }
    (parents, edges)
}

fn border(mesh: &mesh::Mesh, x: i32, z: i32) -> Border {
    let (roots, edges) = topology(mesh);
    border_from(mesh, (x, z), &roots, &edges)
}

pub fn border_from(
    mesh: &mesh::Mesh,
    (x, z): (i32, i32),
    roots: &[usize],
    edges: &OpenEdges,
) -> Border {
    scaled_border(mesh, (x, z), roots, edges, 1.0)
}

// The surveyed region contains half-unit edge spans. Keep both endpoints
// distinct when matching them in the integer edge index.
pub fn regional_border(mesh: &mesh::Mesh, origin: (i32, i32)) -> Border {
    let (roots, edges) = topology(mesh);
    scaled_border(mesh, origin, &roots, &edges, 2.0)
}

fn scaled_border(
    mesh: &mesh::Mesh,
    (x, z): (i32, i32),
    roots: &[usize],
    edges: &OpenEdges,
    scale: f64,
) -> Border {
    let mut result = Border::new();
    // Iterate in face order, like RoMBot's component builder. The chosen
    // representative seam stays stable even when a component has several spans.
    for (i, &[a, b, c]) in mesh.faces.iter().enumerate() {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if edges.get(&(u.min(v), u.max(v))) != Some(&i) {
                continue;
            }
            let [mut a, mut b] = [mesh.vertices[u], mesh.vertices[v]];
            for (axis, low) in [(0, x), (2, z)] {
                if a[axis] != b[axis]
                    || (a[axis] != f64::from(low) && a[axis] != f64::from(low + 480))
                {
                    continue;
                }
                let along = 2 - axis;
                if a[along] > b[along] {
                    std::mem::swap(&mut a, &mut b);
                }
                if a[along] == b[along] {
                    continue;
                }
                let key = [
                    axis as i32,
                    a[axis] as i32,
                    (a[along] * scale) as i32,
                    (b[along] * scale) as i32,
                ];
                result
                    .entry(key)
                    .or_default()
                    .push((roots[i], [a[1], b[1]]));
            }
        }
    }
    result
}

pub fn seam_remap(
    before: &mesh::Mesh,
    after: &mesh::Mesh,
    key: Key,
) -> Result<HashMap<usize, usize>> {
    let (x, z) = origin(key);
    let before = border(before, x, z);
    let after = border(after, x, z);
    let mut remap = HashMap::new();
    let mut reverse = HashMap::new();
    if before.len() != after.len() {
        return Err("simplification changed tile border".into());
    }
    for (edge, old) in before {
        let new = after
            .get(&edge)
            .ok_or("simplification removed a border edge")?;
        // The simplifier accepts only single-sheet terrain on a regular grid.
        let ([(old, old_heights)], [(new, new_heights)]) = (old.as_slice(), new.as_slice()) else {
            return Err("unexpected layers on simplified tile border".into());
        };
        if old_heights != new_heights
            || remap.insert(*old, *new).is_some_and(|id| id != *new)
            || reverse.insert(*new, *old).is_some_and(|id| id != *old)
        {
            return Err("simplification changed tile border elevations or connectivity".into());
        }
    }
    Ok(remap)
}

#[derive(Default)]
pub struct Tiled {
    tiles: BTreeMap<Key, Border>,
    extended: BTreeSet<Key>,
    examined: BTreeSet<Key>,
    pub native_tiles: usize,
    pub faces: usize,
    pub seams: usize,
    pub skipped: usize,
}

pub fn valid_bounds([x0, z0, x1, z1]: [i32; 4]) -> bool {
    x0 < x1 && z0 < z1
}

pub fn meets(x: i32, z: i32, [x0, z0, x1, z1]: [i32; 4]) -> bool {
    x < x1 && x + 480 > x0 && z < z1 && z + 480 > z0
}
pub fn origin(key: Key) -> (i32, i32) {
    ((i32::from(key.0) - 96) * 480, (i32::from(key.1) - 96) * 480)
}

impl Tiled {
    pub fn count(&self) -> usize {
        self.tiles.len()
    }

    pub fn chart_count(&self, bounds: [i32; 4]) -> usize {
        self.tiles
            .keys()
            .filter(|&&key| {
                let (x, z) = origin(key);
                meets(x, z, bounds)
            })
            .count()
    }

    pub fn extended_count(&self, bounds: Option<[i32; 4]>) -> usize {
        self.extended
            .iter()
            .filter(|&&key| {
                let (x, z) = origin(key);
                bounds.map_or(true, |bounds| meets(x, z, bounds))
            })
            .count()
    }

    pub fn examined_chart(&self, bounds: [i32; 4]) -> bool {
        self.examined.iter().any(|&key| {
            let (x, z) = origin(key);
            meets(x, z, bounds)
        })
    }

    pub fn chart(&self, source: &Path, target: &Path, bounds: [i32; 4]) -> Result<usize> {
        fs::create_dir_all(target.join("tiles"))?;
        let mut chart = BTreeMap::new();
        for (&key, edges) in &self.tiles {
            let (x, z) = origin(key);
            if !meets(x, z, bounds) {
                continue;
            }
            let path = format!("tiles/{}.lua", name(key));
            let from = source.join(&path);
            let to = target.join(&path);
            if fs::hard_link(&from, &to).is_err() {
                io::copy(&mut fs::File::open(from)?, &mut fs::File::create_new(to)?)?;
            }
            chart.insert(key, edges);
        }
        self.write_candidate_manifest(target, &chart)?;
        Ok(chart.len())
    }

    fn write_candidate_manifest(
        &self,
        atlas: &Path,
        tiles: &BTreeMap<Key, &Border>,
    ) -> Result<usize> {
        if self.extended.is_empty() {
            return write_manifest(atlas, tiles);
        }
        let mut extra = Vec::new();
        for (&a, &left) in tiles {
            for b in [(a.0 + 1, a.1), (a.0, a.1 + 1)] {
                let Some(&right) = tiles.get(&b) else {
                    continue;
                };
                if !self.extended.contains(&a) && !self.extended.contains(&b) {
                    continue;
                }
                let mut paired: BTreeSet<_> = matching_edges(left, right)
                    .into_iter()
                    .map(|(ra, rb, _)| (ra, rb))
                    .collect();
                for candidate in nearby_edges(left, right) {
                    if candidate.span[3] - candidate.span[2] >= 2
                        && candidate.delta() <= 0.02
                        && paired.insert(candidate.roots)
                    {
                        extra.push(recovered_seam_row(a, b, &candidate));
                    }
                }
            }
        }
        write_manifest_with_extra(atlas, tiles, &extra)
    }
}

pub fn bake(
    atlas: &Path,
    world: &World,
    bounds: Option<[i32; 4]>,
    terrain_preview: bool,
    simplify_ground: bool,
) -> Result<Tiled> {
    bake_with_geometry(atlas, world, bounds, terrain_preview, simplify_ground, None)
}

pub fn bake_with_geometry(
    atlas: &Path,
    world: &World,
    bounds: Option<[i32; 4]>,
    terrain_preview: bool,
    simplify_ground: bool,
    mut detail: Option<(&mut Geometry, &[[i32; 4]])>,
) -> Result<Tiled> {
    let mut result = Tiled::default();
    let mut keys: Vec<_> = world.keys().collect();
    // Only the outdoor chart previews lack native support. Limit them to four
    // usable tiles near the chart center, which are reviewable survey starts.
    if terrain_preview {
        let [x0, z0, x1, z1] = bounds.ok_or("terrain preview needs chart bounds")?;
        let Some(((a, b), tile)) = keys
            .iter()
            .find_map(|&key| world.terrain(key).ok().map(|tile| (key, tile)))
        else {
            return Ok(result);
        };
        let shifts = [
            tile.x as i32 - i32::from(a) * 480,
            tile.z as i32 - i32::from(b) * 480,
        ];
        keys.retain(|&(x, z)| {
            meets(
                i32::from(x) * 480 + shifts[0],
                i32::from(z) * 480 + shifts[1],
                [x0, z0, x1, z1],
            )
        });
        keys.sort_by_key(|&(x, z)| {
            let dx = i64::from(i32::from(x) * 480 + shifts[0] + 240 - (x0 + x1) / 2);
            let dz = i64::from(i32::from(z) * 480 + shifts[1] + 240 - (z0 + z1) / 2);
            dx * dx + dz * dz
        });
    }
    let total = keys.len();
    for (index, source) in keys.into_iter().enumerate() {
        if total > 500 && index % 500 == 0 {
            eprintln!("Archive progress: {index}/{total} chunks checked");
        }
        // The optional native chart filter is used with the main world archive,
        // whose stored chunk keys already use the runtime grid origin.
        if !terrain_preview
            && bounds.is_some_and(|bounds| {
                let (x, z) = origin(source);
                !meets(x, z, bounds)
            })
        {
            continue;
        }
        let nodes = if terrain_preview {
            Vec::new()
        } else {
            match world.nodes(source) {
                Ok(Some(nodes)) if !nodes.is_empty() => nodes,
                Ok(_) if detail.is_none() => continue,
                Ok(_) => Vec::new(),
                Err(e) if e.is::<UnsupportedGraph>() => {
                    result.skipped += 1;
                    if detail.is_none() {
                        continue;
                    }
                    Vec::new()
                }
                Err(_) => {
                    result.skipped += 1;
                    if detail.is_none() {
                        continue;
                    }
                    Vec::new()
                }
            }
        };
        let terrain = match world.terrain(source) {
            Ok(terrain) if terrain.water.is_some() => terrain,
            _ => {
                result.skipped += 1;
                if let Some((geometry, _)) = &mut detail {
                    geometry.unresolved(
                        source,
                        "terrain_or_water_decode",
                        "Unsupported terrain or water transform",
                        !nodes.is_empty(),
                    );
                }
                continue;
            }
        };
        let (x, z) = (terrain.x as i32, terrain.z as i32);
        if terrain.x != f64::from(x) || terrain.z != f64::from(z) || x % 480 != 0 || z % 480 != 0 {
            result.skipped += 1;
            if let Some((geometry, _)) = &mut detail {
                geometry.unresolved(
                    source,
                    "terrain_decode",
                    "Tile origin outside the runtime grid",
                    !nodes.is_empty(),
                );
            }
            continue;
        }
        if bounds.is_some_and(|bounds| !meets(x, z, bounds)) {
            continue;
        }
        let key = match (u16::try_from(x / 480 + 96), u16::try_from(z / 480 + 96)) {
            (Ok(x), Ok(z)) => (x, z),
            _ => {
                result.skipped += 1;
                continue;
            }
        };
        let mut mesh = if terrain_preview {
            let (min, max) = terrain.height_range();
            if max - min <= 0.1 {
                continue;
            }
            let [x0, z0, x1, z1] = bounds.expect("preview chart was checked").map(f64::from);
            mesh::terrain(&terrain, &[[x0, min, z0, x1, max, z1]], None)
        } else if !nodes.is_empty() {
            mesh::terrain(&terrain, &nodes, None)
        } else {
            mesh::Mesh::default()
        };
        let existing = mesh.faces.len();
        let mut can_simplify = simplify_ground;
        if !terrain_preview && existing > 0 {
            result.native_tiles += 1;
        }
        if let Some((geometry, charts)) = &mut detail {
            if charts.is_empty() || charts.iter().any(|&chart| meets(x, z, chart)) {
                result.examined.insert(key);
                // The client pads some charts with featureless heightfields.
                // Native-supported ground and authored floors remain usable.
                let allow_ground = existing > 0 || {
                    let (min, max) = terrain.height_range();
                    max - min > 0.1
                };
                geometry.augment_decoded(
                    key,
                    &terrain,
                    !nodes.is_empty(),
                    &mut mesh,
                    None,
                    allow_ground,
                );
                if mesh.faces.len() > existing {
                    result.extended.insert(key);
                    can_simplify &= geometry.can_simplify(&terrain);
                }
            }
        }
        if mesh.faces.is_empty() {
            result.skipped += usize::from(!nodes.is_empty() || terrain_preview);
            continue;
        }
        let mesh = if can_simplify {
            simplify::open_ground(&mesh, x, z).unwrap_or(mesh)
        } else {
            mesh
        };
        if result.tiles.insert(key, border(&mesh, x, z)).is_some() {
            return Err(format!("duplicate candidate tile {}", name(key)).into());
        }
        fs::create_dir_all(atlas.join("tiles"))?;
        write_mesh(&atlas.join(format!("tiles/{}.lua", name(key))), &mesh)?;
        result.faces += mesh.faces.len();
        if terrain_preview && result.tiles.len() == 4 {
            break;
        }
    }
    if !result.tiles.is_empty() {
        result.seams = result.write_candidate_manifest(
            atlas,
            &result
                .tiles
                .iter()
                .map(|(key, edges)| (*key, edges))
                .collect(),
        )?;
    }
    Ok(result)
}

pub fn write_manifest(atlas: &Path, tiles: &BTreeMap<Key, &Border>) -> Result<usize> {
    write_manifest_with_extra(atlas, tiles, &[])
}

pub fn write_manifest_with_extra(
    atlas: &Path,
    tiles: &BTreeMap<Key, &Border>,
    extra: &[String],
) -> Result<usize> {
    let mut manifest = BufWriter::new(fs::File::create_new(atlas.join("manifest.lua"))?);
    writeln!(manifest, "return {{tiles={{")?;
    for &key in tiles.keys() {
        writeln!(manifest, "[\"{}\"]=true,", name(key))?;
    }
    writeln!(manifest, "}},seams={{")?;
    let mut seams = 0;
    for (&a, &edges) in tiles {
        for b in [(a.0 + 1, a.1), (a.0, a.1 + 1)] {
            let Some(other) = tiles.get(&b) else {
                continue;
            };
            for (ra, rb, edge) in matching_edges(edges, other) {
                writeln!(manifest, "{}", seam_row(a, b, ra, rb, edge))?;
                seams += 1;
            }
        }
    }
    for row in extra {
        writeln!(manifest, "{row}")?;
    }
    seams += extra.len();
    writeln!(manifest, "}}}}")?;
    manifest.flush()?;

    Ok(seams)
}

pub fn matching_edges(a: &Border, b: &Border) -> Vec<(usize, usize, Edge)> {
    let mut connected = BTreeSet::new();
    let mut matches = Vec::new();
    for (edge, spans) in a {
        let Some(others) = b.get(edge) else { continue };
        for &(ra, ya) in spans {
            for &(rb, yb) in others {
                if (ya[0] - yb[0]).abs() <= 0.02
                    && (ya[1] - yb[1]).abs() <= 0.02
                    && connected.insert((ra, rb))
                {
                    matches.push((ra, rb, *edge));
                }
            }
        }
    }
    matches
}

#[derive(Debug)]
pub struct SeamCandidate {
    pub roots: (usize, usize),
    pub span: Edge,
    pub heights: [[f64; 2]; 2],
}

impl SeamCandidate {
    pub fn delta(&self) -> f64 {
        (self.heights[0][0] - self.heights[1][0])
            .abs()
            .max((self.heights[0][1] - self.heights[1][1]).abs())
    }
}

// A coarse border edge and a refined border edge can share only part of
// their spans. Compare both surfaces over the actual intersection. The
// caller must verify the terrain and clearance for any height recovery.
pub fn nearby_edges(a: &Border, b: &Border) -> Vec<SeamCandidate> {
    let mut matches = Vec::new();
    for (&[axis, line, lo, hi], spans) in a {
        for (&[_, _, other_lo, other_hi], other) in
            b.range([axis, line, i32::MIN, i32::MIN]..=[axis, line, hi, i32::MAX])
        {
            let (start, end) = (lo.max(other_lo), hi.min(other_hi));
            if end <= start {
                continue;
            }
            let heights = |ys: [f64; 2], a, b| {
                [start, end].map(|p| {
                    let t = (f64::from(p) - f64::from(a)) / (f64::from(b) - f64::from(a));
                    ys[0] + t * (ys[1] - ys[0])
                })
            };
            for &(ra, ya) in spans {
                for &(rb, yb) in other {
                    let candidate = SeamCandidate {
                        roots: (ra, rb),
                        span: [axis, line, start, end],
                        heights: [heights(ya, lo, hi), heights(yb, other_lo, other_hi)],
                    };
                    let delta = candidate.delta();
                    if delta <= 0.15 && (delta > 0.02 || (lo, hi) != (other_lo, other_hi)) {
                        matches.push(candidate);
                    }
                }
            }
        }
    }
    matches
}

pub fn recovered_seam_row(a: Key, b: Key, candidate: &SeamCandidate) -> String {
    let [axis, line, start, end] = candidate.span;
    let [[ya0, ya1], [yb0, yb1]] = candidate.heights;
    let (ra, rb) = candidate.roots;
    let tolerance = if candidate.delta() <= 0.02 {
        0.02
    } else {
        0.15
    };
    format!(
        "{{\"{}/{ra}\",\"{}/{rb}\",{{{axis},{line},{start},{end},{tolerance},{ya0},{ya1},{yb0},{yb1}}}}},",
        name(a),name(b)
    )
}

#[cfg(test)]
#[test]
fn nearby_edge_preserves_partial_span_and_interpolated_heights() {
    let a = Border::from([([0, 480, 0, 4], vec![(1, [10.0, 12.0])])]);
    let b = Border::from([([0, 480, 2, 4], vec![(2, [11.1, 12.1]), (3, [13.0, 14.0])])]);
    assert!(matching_edges(&a, &b).is_empty());
    let matches = nearby_edges(&a, &b);
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].roots, (1, 2));
    assert_eq!(matches[0].span, [0, 480, 2, 4]);
    assert_eq!(matches[0].heights, [[11.0, 12.0], [11.1, 12.1]]);
}

pub fn seam_row(a: Key, b: Key, ra: usize, rb: usize, [axis, line, start, end]: Edge) -> String {
    format!(
        "{{\"{}/{ra}\",\"{}/{rb}\",{{{axis},{line},{start},{end}}}}},",
        name(a),
        name(b)
    )
}

pub fn add_catalog(output: &Path, rows: &str) -> Result<()> {
    let path = output.join("catalog.lua");
    let catalog = fs::read_to_string(&path)?;
    let (start, tail) = catalog
        .split_once("maps = {\n")
        .ok_or("unexpected bundled catalog layout")?;
    fs::write(path, format!("{start}maps = {{\n{rows}{tail}"))?;
    Ok(())
}

pub fn write_ravenfell(output: &Path, world: &World, simplify: bool) -> Result<()> {
    let atlas = output.join("ravenfell");
    let baked = bake(&atlas, world, Some(RAVENFELL), false, simplify)?;
    if baked.tiles.is_empty() {
        return Err("Ravenfell produced no walkable tiles".into());
    }
    add_catalog(output, "\t\t[3] = {atlas=\"ravenfell\"},\n")?;
    eprintln!(
        "Ravenfell (unsurveyed): {} tiles, {} faces, {} seams",
        baked.tiles.len(),
        baked.faces,
        baked.seams
    );
    Ok(())
}

pub fn name((x, z): Key) -> String {
    format!("{x}-{z}")
}

#[cfg(test)]
#[test]
fn regional_edges_preserve_half_unit_clearance() {
    let tile = mesh::Mesh {
        vertices: vec![[0.0, 1.0, -3.5], [1.0, 1.0, -3.5], [0.0, 1.0, -3.0]],
        faces: vec![[0, 1, 2]],
    };
    let border = regional_border(&tile, (0, -480));
    assert_eq!(border[&[0, 0, -7, -6]], vec![(0, [1.0, 1.0])]);
}
