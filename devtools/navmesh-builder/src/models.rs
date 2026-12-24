use crate::archive::{find, floats, inflate, span, table, uint, Point, Result};
use std::collections::{HashMap, HashSet};

pub type Transform = [f64; 10];
pub type Triangle = [Point; 3];
const MODEL: &[u8] = b"\x5e\x34\x86\xc7\x99\x4d\x16\x95\x0d\x08\x10\xa2\x48\xab\xc9\x59";
const COLLISION: &[u8] = b"\xfb\xbc\xf3\x44\xe5\x4d\x73\xcb\x35\xf6\x5b\x9c\x7b\xa0\x4a\x65";
const MESH: &[u8] = b"\x48\x60\xc6\xa8\x47\x41\x23\x2d\xc5\x3a\x0d\xab\x00\x27\x81\xd4";
const MORPH: &[u8] = b"\x9c\x09\x2a\x3b\xac\x49\x1e\xaf\x66\x5c\x3b\x89\x3b\xce\x01\x72";
const MODEL_FRAME: &[u8] = b"\xf4\x51\xaf\xd3\x36\x44\x58\x40\xa3\xb5\x6d\x83\x66\xcc\x24\xa5";
const MODEL_DESCRIPTOR: &[u8] = b"\xb3\x82\x59\x90\x8a\x49\x48\xff\x0a\x4d\x33\x93\x39\x4a\xb2\x3c";
pub const UNIT: Transform = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
const EXCLUDED: &[&str] = &[
    "water", "lake", "lava", "magma", "pond", "light", "ceiling", "glow", "fog", "pillar", "roof",
];

pub fn transform(p: Point, t: Transform) -> Point {
    let [sx, sy, sz, qx, qy, qz, qw, px, py, pz] = t;
    let [x, y, z] = [p[0] * sx, p[1] * sy, p[2] * sz];
    let a = 2.0 * (qy * z - qz * y);
    let b = 2.0 * (qz * x - qx * z);
    let c = 2.0 * (qx * y - qy * x);
    [
        px + x + qw * a + qy * c - qz * b,
        py + y + qw * b + qz * a - qx * c,
        pz + z + qw * c + qx * b - qy * a,
    ]
}

fn valid(t: &Transform) -> bool {
    (t[3..7].iter().map(|x| x * x).sum::<f64>() - 1.0).abs() < 0.002
}

pub fn paths(data: &[u8]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        while let Some(offset) = find(&data[start..], b"model\\") {
            let a = start + offset;
            start = a + 6;
            let tail = &data[start..];
            let Some(n) = tail
                .iter()
                .position(|x| !x.is_ascii_graphic() && *x != b' ')
            else {
                return None;
            };
            let end = start + n;
            if tail[n] == 0 && tail[..n].ends_with(b".ros") {
                start = end + 1;
                return Some((a, end + 1));
            }
        }
        None
    })
}

pub struct Fdb<'a> {
    data: &'a [u8],
    names: HashMap<Vec<u8>, usize>,
}

impl<'a> Fdb<'a> {
    pub fn new(data: &'a [u8]) -> Result<Self> {
        let at = 8 + 20 * uint(data, 4)?;
        let mut names = HashMap::new();
        for (i, name) in span(data, at + 4, uint(data, at)?)?
            .split(|&b| b == 0)
            .enumerate()
        {
            if name.starts_with(b"model") || name.starts_with(b"data\\") {
                names.entry(name.to_ascii_lowercase()).or_insert(i);
            }
        }
        Ok(Self { data, names })
    }

    pub fn get(&self, name: &[u8]) -> Result<Vec<u8>> {
        let id = self
            .names
            .get(name)
            .ok_or_else(|| format!("missing FDB asset {}", String::from_utf8_lossy(name)))?;
        let at = uint(self.data, 20 + id * 16)?;
        let codec = uint(self.data, at + 8)?;
        let raw = uint(self.data, at + 12)?;
        let packed = uint(self.data, at + 16)?;
        let path_len = uint(self.data, at + 28)?;
        if raw > 256 * 1024 * 1024 {
            return Err("oversized FDB asset".into());
        }
        let position = at + 32 + path_len;
        match codec {
            0 => Ok(span(self.data, position, raw)?.to_vec()),
            3 => {
                let data = inflate(span(self.data, position, packed)?, raw)?;
                if data.len() != raw {
                    return Err("FDB asset length mismatch".into());
                }
                Ok(data)
            }
            _ => Err(format!("unsupported FDB codec {codec}").into()),
        }
    }

    pub fn rendered(&self, name: &[u8], placement: Transform) -> Result<Vec<Vec<Triangle>>> {
        Ok(meshes(&self.get(name)?, false, false, UNIT, placement)?
            .into_iter()
            .map(|(_, t)| t)
            .collect())
    }
    // Use the collision shape when present. Some props supply only a render model
    // or a container of transformed child models.
    pub fn prop(&self, name: &[u8], children: bool) -> Result<Vec<Triangle>> {
        let asset = self.get(name)?;
        for collision in [true, false] {
            let parts = read_parts(&asset, collision, false, UNIT, UNIT)?;
            if !parts.is_empty() {
                return Ok(parts.into_iter().flat_map(|(_, t)| t).collect());
            }
        }
        let mut out = Vec::new();
        if children {
            for (a, b) in paths(&asset) {
                if let Ok(t) = floats(&asset, b) {
                    if valid(&t) {
                        out.extend(
                            self.prop(&asset[a..b - 1].to_ascii_lowercase(), false)?
                                .into_iter()
                                .map(|tri| tri.map(|p| transform(p, t))),
                        );
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn collision_asset(&self, name: &[u8], tiled: bool) -> (Vec<Triangle>, bool) {
        let mut active = HashSet::new();
        let mut incomplete = false;
        let triangles = self.collect_collision(name, tiled, &mut active, &mut incomplete);
        (triangles, incomplete)
    }

    fn collect_collision(
        &self,
        name: &[u8],
        tiled: bool,
        active: &mut HashSet<Vec<u8>>,
        incomplete: &mut bool,
    ) -> Vec<Triangle> {
        if active.len() == 4 || !active.insert(name.to_vec()) {
            *incomplete = true;
            return Vec::new();
        }
        let Ok(asset) = self.get(name) else {
            active.remove(name);
            *incomplete = true;
            return Vec::new();
        };
        let standalone = matches!(
            name,
            b"model\\dungeon\\city_of_naga_front_part\\boss_01.ros"
                | b"model\\dungeon\\city_of_naga_front_part\\boss_02.ros"
        );
        let mut triangles = match meshes(&asset, true, standalone, UNIT, UNIT) {
            Ok(parts) => parts
                .into_iter()
                .flat_map(|(_, tris)| tris)
                .collect::<Vec<_>>(),
            Err(_) => {
                *incomplete = true;
                Vec::new()
            }
        };
        for (a, b) in paths(&asset) {
            let child = asset[a..b - 1].to_ascii_lowercase();
            if child == name || find(&child, b"skybox").is_some() {
                continue;
            }
            let inner = if tiled && child.starts_with(b"model\\tilemap\\") {
                floats::<8>(&asset, b + 24)
                    .map(|[s, qx, qy, qz, qw, x, y, z]| [s, s, s, qx, qy, qz, qw, x, y, z])
            } else {
                floats(&asset, b)
            };
            if let Ok(inner) = inner {
                if valid(&inner) {
                    triangles.extend(
                        self.collect_collision(&child, tiled, active, incomplete)
                            .into_iter()
                            .map(|t| t.map(|p| transform(p, inner))),
                    );
                }
            }
        }
        active.remove(name);
        triangles
    }
}

pub fn placements(world: &[u8]) -> Result<Vec<(Vec<u8>, Transform)>> {
    let (at, count) = table(world, b"worldEntityContainer_EntityDescriptor", 16)?;
    let mut entries = Vec::new();
    for row in span(world, at, count * 28)?.chunks_exact(28) {
        let data = span(world, uint(row, 16)?, uint(row, 20)?)?;
        if let Some((begin, end)) = paths(data).next() {
            let shift = if data.len() - end == 64 { 4 } else { 44 };
            if let Ok(transform) = floats(data, end + shift) {
                if valid(&transform) {
                    entries.push((data[begin..end - 1].to_ascii_lowercase(), transform));
                }
            }
        }
    }
    Ok(entries)
}

fn header(asset: &[u8], at: usize) -> Result<(String, Transform)> {
    let base = asset[..at]
        .windows(MODEL.len())
        .rposition(|w| w == MODEL)
        .ok_or("mesh missing model header")?;
    let mut descriptor = base + 16;
    if uint(asset, descriptor)? == u32::MAX as usize {
        if uint(asset, base + 20)? != 3
            || span(asset, base + 24, 16)? != MODEL_FRAME
            || uint(asset, base + 40)? != 2
            || span(asset, base + 44, 16)? != MODEL_DESCRIPTOR
        {
            return Err("unsupported wrapped ROS model descriptor".into());
        }
        descriptor = base + 60;
    }
    let version = uint(asset, descriptor)?;
    let (name, len) = if version == 1
        && descriptor == base + 16
        && base >= 24
        && span(asset, base - 24, 16)? == MODEL
        && uint(asset, base - 8)? == u32::MAX as usize
        && uint(asset, base - 4)? == 3
    {
        (descriptor + 4, 0)
    } else {
        (descriptor + 8, uint(asset, descriptor + 4)?)
    };
    let end = name + len + if version == 1 { 0 } else { 4 };
    if end + 40 > at {
        return Err("truncated model transform".into());
    }
    let label = span(asset, name, len)?
        .split(|&x| x == 0)
        .next()
        .unwrap_or_default();
    let pose = floats(asset, end)?;
    if !valid(&pose) {
        return Err("invalid ROS model rotation".into());
    }
    Ok((String::from_utf8_lossy(label).to_ascii_lowercase(), pose))
}

#[cfg(test)]
#[test]
fn wrapped_ros_model_reads_nested_descriptor_and_transform() {
    let mut model = MODEL.to_vec();
    model.extend(u32::MAX.to_le_bytes());
    model.extend(3u32.to_le_bytes());
    model.extend(MODEL_FRAME);
    model.extend(2u32.to_le_bytes());
    model.extend(MODEL_DESCRIPTOR);
    model.extend(2u32.to_le_bytes());
    model.extend(5u32.to_le_bytes());
    model.extend(b"deck\0");
    model.extend(0u32.to_le_bytes());
    for value in UNIT {
        model.extend((value as f32).to_le_bytes());
    }
    assert_eq!(
        header(&model, model.len()).unwrap(),
        ("deck".to_owned(), UNIT)
    );
}

fn meshes(
    asset: &[u8],
    collision: bool,
    archive_space: bool,
    inner: Transform,
    outer: Transform,
) -> Result<Vec<(String, Vec<Triangle>)>> {
    let mut parts = read_parts(asset, collision, archive_space, inner, outer)?;
    if !collision {
        parts.retain(|(label, _)| !EXCLUDED.iter().any(|filter| label.contains(filter)));
    }
    Ok(parts)
}
fn read_parts(
    asset: &[u8],
    collision: bool,
    archive_space: bool,
    inner: Transform,
    outer: Transform,
) -> Result<Vec<(String, Vec<Triangle>)>> {
    let marker = if collision { COLLISION } else { MESH };
    let mut result = Vec::new();
    let mut start = 0;
    while let Some(offset) = find(&asset[start..], marker) {
        let at = start + offset;
        start = at + marker.len();
        let (count, n, index, verts) = if collision {
            let n = uint(asset, at + 48)?;
            let count = uint(asset, at + 44)?;
            if uint(asset, at + 16)? != 1 {
                return Err("unsupported ROS collision mesh".into());
            }
            (count, n, at + 60 + 12 * count + 4 * n, at + 60)
        } else {
            let fmt = uint(asset, at + 28)?;
            if uint(asset, at + 16)? != u32::MAX as usize
                || uint(asset, at + 20)? != 3
                || uint(asset, at + 24)? != 0
                || !matches!(fmt, 9 | 41)
                || uint(asset, at + 40)? != 1
            {
                continue;
            }
            let count = uint(asset, at + 32)?;
            let n = uint(asset, at + 36)?;
            let index = at + 44;
            let morph = index + 6 * n;
            if span(asset, morph, 16)? != MORPH
                || uint(asset, morph + 16)? != u32::MAX as usize
                || uint(asset, morph + 20)? != 2
                || uint(asset, morph + 24)? != fmt
                || uint(asset, morph + 28)? != count
                || uint(asset, morph + 32)? > 2
            {
                return Err("invalid ROS vertex stream".into());
            }
            (count, n, index, morph + 36)
        };
        if !(1..=65536).contains(&count) || n == 0 {
            return Err("invalid ROS mesh counts".into());
        }
        let (label, local) = if archive_space {
            // These Entity Chamber collision records store vertices in
            // asset space and have no preceding per-model transform.
            (String::new(), UNIT)
        } else {
            header(asset, at)?
        };
        let bounds = if collision {
            Some(floats::<6>(asset, at + 20)?)
        } else {
            None
        };
        let mut points = Vec::with_capacity(count);
        for i in 0..count {
            let point = floats::<3>(asset, verts + 12 * i)?;
            if bounds.is_some_and(|b| {
                (0..3).any(|axis| point[axis] < b[axis] - 0.05 || point[axis] > b[axis + 3] + 0.05)
            }) {
                return Err("collision vertex outside record bounds".into());
            }
            let mut point = transform(point, local);
            if collision {
                point = transform(point, UNIT);
            }
            points.push(transform(transform(point, inner), outer));
        }
        let mut triangles = Vec::new();
        for face in span(asset, index, 6 * n)?.chunks_exact(6) {
            let point = |i| {
                let i = u16::from_le_bytes([face[i], face[i + 1]]);
                points
                    .get(i as usize)
                    .copied()
                    .ok_or("invalid ROS face index")
            };
            triangles.push([point(0)?, point(2)?, point(4)?]);
        }
        result.push((label, triangles));
    }
    Ok(result)
}

fn scenery_placement<'a>(
    objects: &'a [(Vec<u8>, Transform)],
    actor: &str,
    bounds: [f64; 4],
) -> Result<(&'a [u8], Transform)> {
    let suffix = format!("\\{actor}.ros");
    let mut matched = objects.iter().filter(|(name, t)| {
        name.ends_with(suffix.as_bytes())
            && t[7] >= bounds[0]
            && t[9] >= bounds[1]
            && t[7] <= bounds[2]
            && t[9] <= bounds[3]
    });
    let (actor_path, outer) = matched
        .next()
        .ok_or_else(|| format!("missing {actor} placement"))?;
    if matched.next().is_some() {
        return Err(format!("ambiguous {actor} placement").into());
    }
    Ok((actor_path, *outer))
}

pub fn scenery(
    fdb: &Fdb,
    objects: &[(Vec<u8>, Transform)],
    actor: &str,
    model: &str,
    rendered: bool,
    bounds: [f64; 4],
) -> Result<Vec<Triangle>> {
    let (actor_path, outer) = scenery_placement(objects, actor, bounds)?;
    let actor_data = fdb.get(actor_path)?;
    let (model_data, inner) = if actor == model {
        (actor_data, UNIT)
    } else {
        let suffix = format!("\\{model}.ros");
        let mut matches = paths(&actor_data).filter(|&(a, b)| {
            actor_data[a..b - 1]
                .to_ascii_lowercase()
                .ends_with(suffix.as_bytes())
        });
        let (a, b) = matches
            .next()
            .ok_or_else(|| format!("missing {model} child"))?;
        let inner = floats(&actor_data, b)?;
        if matches.next().is_some() || !valid(&inner) {
            return Err(format!("invalid {model} child").into());
        }
        (fdb.get(&actor_data[a..b - 1].to_ascii_lowercase())?, inner)
    };
    let mut parts = if rendered {
        vec![]
    } else {
        meshes(&model_data, true, false, inner, outer)?
    };
    if parts.is_empty() {
        parts = meshes(&model_data, false, false, inner, outer)?;
    }
    Ok(parts
        .into_iter()
        .filter(|(name, _)| !name.contains("dummy") && !name.contains("baseplate"))
        .flat_map(|(_, triangles)| triangles)
        .collect())
}

pub fn rotated_scenery_floor(
    fdb: &Fdb,
    objects: &[(Vec<u8>, Transform)],
    actor: &str,
    bounds: [f64; 4],
) -> Result<(crate::mesh::Mesh, Transform)> {
    let (path, mut placement) = scenery_placement(objects, actor, bounds)?;
    for q in &mut placement[3..6] {
        *q = -*q;
    }
    let parts = meshes(&fdb.get(path)?, true, false, UNIT, placement)?;
    let floor = floor_mesh(parts.into_iter().flat_map(|(_, triangles)| triangles));
    Ok((floor, placement))
}

pub fn cross(a: Point, b: Point, c: Point) -> f64 {
    (b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0])
}

pub fn floor_height([a, b, c]: Triangle, p: Point) -> Option<f64> {
    let area = cross(a, b, c);
    if area <= 1e-7 {
        return None;
    }
    let weights = [cross(b, c, p), cross(c, a, p), cross(a, b, p)];
    (weights.into_iter().all(|w| w >= -1e-8))
        .then(|| (weights[0] * a[1] + weights[1] * b[1] + weights[2] * c[1]) / area)
}

pub fn walkable([a, b, c]: Triangle, max_grade: f64) -> bool {
    let [vx, vy, vz] = std::array::from_fn(|i| b[i] - a[i]);
    let [ux, uy, uz] = std::array::from_fn(|i| c[i] - a[i]);
    let ny = vz * ux - vx * uz;
    ny > 0.0 && (vy * uz - vz * uy).hypot(vx * uy - vy * ux) <= max_grade * ny
}

#[derive(Default)]
pub struct Surface {
    bins: HashMap<(i32, i32), Vec<Triangle>>,
}

fn bin(n: f64) -> i32 {
    (n / 16.0).floor() as i32
}

pub fn floor_mesh(parts: impl Iterator<Item = Triangle>) -> crate::mesh::Mesh {
    let mut vertices = Vec::new();
    let mut indices = HashMap::new();
    let mut used = HashSet::new();
    let mut faces = Vec::new();
    for tri in parts.filter(|&t| walkable(t, 0.75)) {
        let [a, b, c] = [tri[2], tri[1], tri[0]].map(|p| {
            let key = p.map(|v| (v * 1000.0).round() as i64);
            *indices.entry(key).or_insert_with(|| {
                vertices.push(p);
                vertices.len() - 1
            })
        });
        if a == b || b == c || c == a || cross(vertices[a], vertices[b], vertices[c]) <= 1e-7 {
            continue;
        }
        let mut key = [a, b, c];
        key.sort_unstable();
        if used.insert(key) {
            faces.push([a, b, c]);
        }
    }
    let mut edges = HashMap::<_, Vec<(usize, bool)>>::new();
    for (i, &[a, b, c]) in faces.iter().enumerate() {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            edges
                .entry((u.min(v), u.max(v)))
                .or_default()
                .push((i, u < v));
        }
    }
    let rejected: HashSet<_> = edges
        .values()
        .filter(|e| e.len() > 2 || (e.len() == 2 && e[0].1 == e[1].1))
        .flatten()
        .map(|p| p.0)
        .collect();

    let faces = faces
        .into_iter()
        .enumerate()
        .filter_map(|(i, face)| (!rejected.contains(&i)).then_some(face))
        .collect();
    crate::mesh::Mesh { vertices, faces }
}

impl Surface {
    pub fn new(parts: impl Iterator<Item = Triangle>) -> Self {
        let crate::mesh::Mesh { vertices, faces } = floor_mesh(parts);
        let mut bins: HashMap<_, Vec<_>> = HashMap::new();
        for face in faces {
            let tri = face.map(|n| vertices[n]);
            let bounds = |d| {
                let values = tri.map(|p: Point| p[d]);
                bin(values.into_iter().fold(f64::INFINITY, f64::min))
                    ..=bin(values.into_iter().fold(f64::NEG_INFINITY, f64::max))
            };
            for x in bounds(0) {
                for z in bounds(2) {
                    bins.entry((x, z)).or_default().push(tri);
                }
            }
        }
        Self { bins }
    }

    pub fn has_tile(&self, x: f64, z: f64) -> bool {
        (bin(x)..bin(x + 480.0))
            .any(|i| (bin(z)..bin(z + 480.0)).any(|j| self.bins.contains_key(&(i, j))))
    }

    pub fn heights(&self, x: f64, z: f64) -> impl Iterator<Item = f64> + '_ {
        let p = [x, 0.0, z];
        self.bins
            .get(&(bin(x), bin(z)))
            .into_iter()
            .flatten()
            .filter_map(move |&triangle| floor_height(triangle, p))
    }
}
pub fn structural_floor(
    world: &crate::archive::World,
    fdb: &Fdb,
    tiled: bool,
) -> Result<(crate::mesh::Mesh, usize)> {
    let [x0, z0, x1, z1] = world.tile_extent()?;
    let height_limit = (x1 - x0).max(z1 - z0);
    let placed = placements(world.data)?;
    let mut geometry = Vec::new();
    let mut issues = 0;
    for (name, outer) in &placed {
        let scenery = name.starts_with(b"model\\dungeon\\")
            || name.starts_with(b"model\\tilemap\\")
            || (placed.len() == 1 && find(name, b"\\building\\").is_some());
        if !scenery {
            continue;
        }
        let actor = match fdb.get(name) {
            Ok(asset) => asset,
            Err(_) => {
                issues += 1;
                continue;
            }
        };
        let accept = |p: Point| {
            x0 <= p[0] && p[0] <= x1 && z0 <= p[2] && p[2] <= z1 && p[1].abs() <= height_limit
        };
        let mut collect = |asset: &[u8], inner, archive_space| {
            let read = meshes(asset, true, archive_space, inner, *outer);
            let read = match read {
                Ok(parts) if parts.is_empty() => meshes(asset, false, false, inner, *outer),
                Err(_) => {
                    issues += 1;
                    meshes(asset, false, false, inner, *outer)
                }
                result => result,
            };
            match read {
                Ok(parts) => {
                    for (_, triangles) in parts {
                        if triangles.iter().flatten().copied().all(accept) {
                            geometry.extend(triangles);
                        }
                    }
                }
                Err(_) => issues += 1,
            }
        };
        collect(&actor, UNIT, false);
        for (a, b) in paths(&actor) {
            let child = actor[a..b - 1].to_ascii_lowercase();
            let transform = if tiled && child.starts_with(b"model\\tilemap\\") {
                floats::<8>(&actor, b + 24)
                    .map(|[s, qx, qy, qz, qw, x, y, z]| [s, s, s, qx, qy, qz, qw, x, y, z])
            } else {
                floats(&actor, b)
            };
            let Ok(inner) = transform else {
                continue;
            };
            if child == *name || find(&child, b"skybox").is_some() || !valid(&inner) {
                continue;
            }
            match fdb.get(&child) {
                Ok(data) => collect(
                    &data,
                    inner,
                    matches!(
                        child.as_slice(),
                        b"model\\dungeon\\city_of_naga_front_part\\boss_01.ros"
                            | b"model\\dungeon\\city_of_naga_front_part\\boss_02.ros"
                    ),
                ),
                Err(_) => { /* The child may be a non-geometry reference. */ }
            }
        }
    }
    Ok((floor_mesh(geometry.into_iter()), issues))
}
