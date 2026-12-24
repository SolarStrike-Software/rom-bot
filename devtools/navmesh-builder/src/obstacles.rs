//! Generate clearance from the installed prop models. Only the surveyed
//! exceptions to those models (e.g. a passable overhang) are authored.
use crate::{
    archive::{Key, Point, Result, Terrain, World},
    mesh::{self, Mesh},
    models::{self, Fdb, Transform, Triangle},
};
use std::collections::{HashMap, HashSet};
type Xz = [f64; 2];
// Terrain expansion must leave room for the actor at either end of a rail.
// Keep the original mesh and its surveyed passages at their existing precision.
const FENCE_CLEARANCE: f64 = 3.0;
fn xz([x, _, z]: Point) -> Xz {
    [x, z]
}
fn cross([x, z]: Xz, [a, b]: Xz, [c, d]: Xz) -> f64 {
    (a - x) * (d - z) - (b - z) * (c - x)
}
fn sides<T: Copy>(p: &[T]) -> impl Iterator<Item = (T, T)> + '_ {
    p.iter().copied().zip(p.iter().copied().cycle().skip(1))
}
fn hull(mut p: Vec<Xz>) -> Vec<Xz> {
    p.sort_by(|a, b| a.partial_cmp(b).unwrap());
    p.dedup();
    let mut out = Vec::new();
    for _ in 0..2 {
        let start = out.len();
        for &q in &p {
            while out.len() >= start + 2 && cross(out[out.len() - 2], out[out.len() - 1], q) <= 0.0
            {
                out.pop();
            }
            out.push(q);
        }
        out.pop();
        p.reverse();
    }
    out
}
pub fn overlaps(a: &[Xz], b: &[Xz], margin: f64) -> bool {
    sides(a).chain(sides(b)).all(|([x, z], [u, v])| {
        let (nx, nz) = (z - v, u - x);
        let project = |ring: &[Xz]| {
            ring.iter()
                .map(|[x, z]| nx * x + nz * z)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| {
                    (lo.min(q), hi.max(q))
                })
        };
        let (l, h) = project(a);
        let (r, s) = project(b);
        h + margin * nx.hypot(nz) >= r && s + margin * nx.hypot(nz) >= l
    })
}

struct Block {
    shape: Vec<Xz>,
    low: f64,
    high: f64,
    margin: f64,
    bounds: [f64; 4],
}
impl Block {
    fn new(shape: Vec<Xz>, low: f64, high: f64, margin: f64) -> Self {
        let mut bounds = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for &[x, z] in &shape {
            bounds[0] = bounds[0].min(x - margin);
            bounds[1] = bounds[1].min(z - margin);
            bounds[2] = bounds[2].max(x + margin);
            bounds[3] = bounds[3].max(z + margin);
        }
        Self {
            shape,
            low,
            high,
            margin,
            bounds,
        }
    }
    fn hits(&self, t: Triangle) -> bool {
        self.hits_with_padding(t, 0.0)
    }
    fn hits_with_padding(&self, t: Triangle, pad: f64) -> bool {
        let [l, b, r, u] = self.bounds;
        !t.iter().all(|p| p[0] < l - pad)
            && !t.iter().all(|p| p[0] > r + pad)
            && !t.iter().all(|p| p[2] < b - pad)
            && !t.iter().all(|p| p[2] > u + pad)
            && !t.iter().all(|p| p[1] < self.low)
            && !t.iter().all(|p| p[1] > self.high)
            && overlaps(&self.shape, &t.map(xz), self.margin + pad)
    }
}
fn clip(t: Triangle, terrain: &Terrain, low: f64, high: f64) -> Vec<Xz> {
    let mut p = t
        .map(|[x, y, z]| [x, y - mesh::height_at(terrain, x, z), z])
        .to_vec();
    for (level, sign) in [(low, 1.0), (high, -1.0)] {
        let mut next = Vec::new();
        for (a, b) in sides(&p) {
            let inside = |q: Point| (q[1] - level) * sign >= 0.0;
            if inside(a) {
                next.push(a);
            }
            if inside(a) != inside(b) {
                let f = (level - a[1]) / (b[1] - a[1]);
                next.push(std::array::from_fn(|i| a[i] + f * (b[i] - a[i])));
            }
        }
        p = next;
    }
    p.into_iter().map(xz).collect()
}
fn trace(s: &str) -> Vec<Xz> {
    s.lines()
        .map(|line| {
            let mut nums = line.split_whitespace().map(|v| v.parse().unwrap());
            [nums.next().unwrap(), nums.next().unwrap()]
        })
        .collect()
}
#[derive(Default)]
pub struct Obstacles {
    vase: Vec<Block>,
    fences: HashMap<Key, Vec<Block>>,
    solid: HashMap<Key, Vec<Block>>,
    pool: HashSet<(i32, i32)>,
    gate: Vec<Block>,
    rails: Vec<Vec<Xz>>,
    road: Vec<Xz>,
}
impl Obstacles {
    pub fn load(world: &World, fdb: &Fdb, placed: &[(Vec<u8>, Transform)]) -> Result<Self> {
        let mut out = Self {
            road: trace(include_str!("../data/west-road.txt")),
            pool: basin(world)?,
            ..Self::default()
        };
        let gate = world.terrain((95, 82))?;
        for (asset, placement) in placed {
            let placement = *placement;
            let name = String::from_utf8_lossy(asset);
            let (x, z) = (placement[7], placement[9]);
            let near = |a: f64, b: f64| (x - a).hypot(z - b) < 3.0;
            let wall = name.ends_with(r"\wall_stone.ros") && near(-1750.0, -5678.0);
            let rail = name.ends_with(r"\fence05.ros") && near(-501.66, -1469.45);
            if wall || rail {
                let key = if wall { (92, 84) } else { (94, 92) };
                let terrain = world.terrain(key)?;
                for tri in fdb.prop(asset, true)? {
                    let shape = clip(
                        tri.map(|p| models::transform(p, placement)),
                        &terrain,
                        0.2,
                        8.0,
                    );
                    if shape.len() >= 2 {
                        out.block(key, shape, 2.0);
                    }
                }
            }
            let vase = name.ends_with(r"wood_box\small_box.ros") && near(478.054, -8186.312);
            let crate_box = name.ends_with(r"wood_box\small_box.ros") && near(477.841, -8180.157);
            if !vase
                && !crate_box
                && (!name.contains("fence")
                    || !(-7500.0..6000.0).contains(&x)
                    || !(-11900.0..-1620.0).contains(&z))
            {
                continue;
            }
            let indexed = name.ends_with(r"wood_fence02\wood_fence06.ros")
                || name.ends_with(r"wood_fence\wood_fence01.ros");
            let parts = fdb.rendered(asset, placement)?;
            if near(-304.26, -6405.88) || near(-322.86, -6374.49) || near(-317.87, -6380.28) {
                out.rails.push(hull(
                    parts.iter().flatten().flatten().copied().map(xz).collect(),
                ));
                for &tri in parts.iter().flatten() {
                    let poly = clip(tri, &gate, 0.15, 2.0);
                    if poly.len() >= 2 {
                        out.gate
                            .push(Block::new(poly, f64::NEG_INFINITY, f64::INFINITY, 0.0));
                    }
                }
            }
            for part in parts {
                let (lo, hi) = part
                    .iter()
                    .flatten()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                        (lo.min(p[1]), hi.max(p[1]))
                    });
                let mut add = |shape: Vec<Xz>| {
                    if shape.len() < 2 {
                        return;
                    }
                    if vase {
                        out.vase.push(Block::new(shape, lo - 2.0, hi, 0.0));
                        return;
                    }
                    let [a, b, c, d] =
                        Block::new(shape.clone(), lo - 2.0, hi, FENCE_CLEARANCE).bounds;
                    let tile = |u: f64| ((u / 480.0).floor() + 96.0) as u16;
                    for i in tile(a)..=tile(c) {
                        for j in tile(b)..=tile(d) {
                            out.fences.entry((i, j)).or_default().push(Block::new(
                                shape.clone(),
                                lo - 2.0,
                                hi,
                                0.0,
                            ));
                        }
                    }
                };
                if indexed {
                    for tri in part {
                        add(hull(tri.map(xz).to_vec()));
                    }
                } else {
                    add(hull(part.into_iter().flatten().map(xz).collect()));
                }
            }
        }
        if out.rails.len() != 3 {
            return Err("missing Logar gate fences".into());
        }
        out.block(
            (94, 92),
            vec![
                [-513.0, -1472.0],
                [-488.0, -1472.0],
                [-488.0, -1452.0],
                [-513.0, -1452.0],
            ],
            2.0,
        );
        out.block(
            (95, 83),
            vec![
                [-355.0, -5958.0],
                [-305.0, -5946.0],
                [-307.0, -5940.0],
                [-357.0, -5952.0],
            ],
            1.0,
        );
        out.block(
            (96, 82),
            vec![
                [178.15, -6580.60],
                [187.36, -6591.08],
                [204.43, -6609.56],
                [217.98, -6610.38],
                [240.63, -6595.05],
                [246.96, -6582.91],
                [247.8, -6569.29],
                [242.53, -6556.21],
                [220.74, -6540.31],
                [207.33, -6539.31],
                [194.72, -6544.9],
                [179.78, -6552.99],
            ],
            1.0,
        );
        Ok(out)
    }
    pub fn fence_guard(&self, key: Key) -> impl Fn(Triangle) -> bool + '_ {
        let fences = self.fences.get(&key).map_or(&[][..], Vec::as_slice);
        move |tri| {
            !fences
                .iter()
                .any(|f| f.hits_with_padding(tri, FENCE_CLEARANCE))
        }
    }
    fn block(&mut self, key: Key, shape: Vec<Xz>, margin: f64) {
        self.solid.entry(key).or_default().push(Block::new(
            shape,
            f64::NEG_INFINITY,
            f64::INFINITY,
            margin,
        ));
    }
    pub fn apply(&self, terrain: &Terrain, key: Key, m: &mut Mesh, mountain: bool) -> Result<()> {
        if mountain {
            if let Some(fences) = self.fences.get(&key) {
                refine(m, fences);
            }
        }
        if key == (96, 78) {
            refine(m, &self.vase);
        }
        if key == (95, 82) {
            self.patch(terrain, m);
        }
        if key == (95, 82) {
            connect(m, terrain, include_str!("../data/logar.txt"));
        }
        if key == (94, 91) {
            let mut w = Weld::new(m);
            for x in [-688.0, -684.0] {
                w.cell(terrain, x, -2120.0, 4.0);
            }
        }
        if key == (94, 83) {
            for p in &mut m.vertices {
                if p[0] == -640.0 && p[2] == -5776.0 {
                    p[1] = 27.45;
                }
            }
        }
        let solid = self.solid.get(&key);
        if solid.is_none()
            && !matches!(
                key,
                (87..=89, 75..=76) | (95, 85) | (96, 84) | (94, 83) | (103, 94)
            )
        {
            return Ok(());
        }
        m.faces.retain(|&f| {
            let t = f.map(|i| m.vertices[i]);
            if solid.is_some_and(|blocks| blocks.iter().any(|b| b.hits(t))) {
                return false;
            }
            let [x, _, z] = center(t);
            match key {
                (87..=89, 75..=76) => !t
                    .iter()
                    .any(|&[x, y, z]| y <= 188.5 && self.pool.contains(&(x as i32, z as i32))),
                (95, 85) | (96, 84) => {
                    let [x0, z0, x1, z1] = if key == (95, 85) {
                        [-204.0, -5240.0, -126.0, -5192.0]
                    } else {
                        [112.0, -5720.0, 224.0, -5632.0]
                    };
                    t.iter().all(|p| p[0] <= x0)
                        || t.iter().all(|p| p[0] >= x1)
                        || t.iter().all(|p| p[2] <= z0)
                        || t.iter().all(|p| p[2] >= z1)
                        || models::walkable([t[0], t[2], t[1]], 0.85)
                }
                (94, 83) => !(x > -912.0 && x < -888.0 && z > -6112.0 && z < -6080.0),
                (103, 94) => {
                    !t.iter().all(|p| (p[1] - 53.3874).abs() < 0.05)
                        || !self.road.iter().any(|[a, b]| (x - a).hypot(z - b) <= 4.25)
                }
                _ => true,
            }
        });
        if key == (92, 84) {
            connect(m, terrain, include_str!("../data/windmill-wall.txt"));
        }
        Ok(())
    }
}
fn basin(world: &World) -> Result<HashSet<(i32, i32)>> {
    // Connected shallows around the recorded swim point at Pioneers Colony.
    let mut tiles = HashMap::new();
    let mut pending = vec![(-3784i32, -9140i32)];
    let mut wet = HashSet::from([pending[0]]);
    while let Some((x, z)) = pending.pop() {
        for (a, b) in [(x - 4, z), (x + 4, z), (x, z - 4), (x, z + 4)] {
            if wet.contains(&(a, b)) {
                continue;
            }
            let k = (
                (a.div_euclid(480) + 96) as u16,
                (b.div_euclid(480) + 96) as u16,
            );
            if let std::collections::hash_map::Entry::Vacant(e) = tiles.entry(k) {
                e.insert(world.terrain(k)?);
            }
            let tile = &tiles[&k];
            if tile.water != Some(f64::NEG_INFINITY)
                && mesh::height_at(tile, a as f64, b as f64) <= 188.5
            {
                wet.insert((a, b));
                pending.push((a, b));
            }
        }
    }
    Ok(wet)
}
fn center(t: Triangle) -> Point {
    std::array::from_fn(|i| (t[0][i] + t[1][i] + t[2][i]) / 3.0)
}
fn edge(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}
fn refine(m: &mut Mesh, blocks: &[Block]) {
    // Split only intersecting ground. Also split the shared edges of adjacent
    // faces, so that no T junction disconnects a narrow bypass.
    let mut pending = HashMap::new();
    for (i, &f) in m.faces.iter().enumerate() {
        let t = f.map(|i| m.vertices[i]);
        let hits: Vec<_> = blocks.iter().filter(|b| b.hits(t)).collect();
        if !hits.is_empty() {
            pending.insert(i, hits);
        }
    }
    for level in 0..=3 {
        if pending.is_empty() {
            break;
        }
        let mut mid = HashMap::new();
        if level < 3 {
            for (i, f) in m.faces.iter().enumerate() {
                if pending.contains_key(&i) {
                    for (a, b) in sides(f) {
                        mid.entry(edge(a, b)).or_insert_with(|| {
                            let p = std::array::from_fn(|k| {
                                (m.vertices[a][k] + m.vertices[b][k]) / 2.0
                            });
                            m.vertices.push(p);
                            m.vertices.len() - 1
                        });
                    }
                }
            }
        }
        let mut next = HashMap::new();
        for (i, [a, b, c]) in std::mem::take(&mut m.faces).into_iter().enumerate() {
            let hits = pending.get(&i);
            if level == 3 && hits.is_some() {
                continue;
            }
            let mut ring = [0; 6];
            let mut n = 0;
            for (u, v) in [(a, b), (b, c), (c, a)] {
                ring[n] = u;
                n += 1;
                if let Some(&w) = mid.get(&edge(u, v)) {
                    ring[n] = w;
                    n += 1;
                }
            }
            let mut emit = |f: [usize; 3]| {
                if let Some(check) = hits {
                    let t = f.map(|i| m.vertices[i]);
                    let remain: Vec<_> = check.iter().copied().filter(|b| b.hits(t)).collect();
                    if !remain.is_empty() {
                        next.insert(m.faces.len(), remain);
                    }
                }
                m.faces.push(f);
            };
            if n == 3 {
                emit([a, b, c]);
            } else if n == 6 {
                let [_, u, _, v, _, w] = ring;
                for f in [[a, u, w], [u, b, v], [w, v, c], [u, v, w]] {
                    emit(f);
                }
            } else {
                let i = m.vertices.len();
                m.vertices.push(center([a, b, c].map(|k| m.vertices[k])));
                for (u, v) in sides(&ring[..n]) {
                    m.faces.push([i, u, v]);
                }
            }
        }
        pending = next;
    }
}

// A local single-layer terrain patch must reuse the perimeter vertices.
struct Weld<'a> {
    mesh: &'a mut Mesh,
    ids: HashMap<[u64; 2], usize>,
}
impl<'a> Weld<'a> {
    fn new(mesh: &'a mut Mesh) -> Self {
        let ids = mesh
            .vertices
            .iter()
            .enumerate()
            .map(|(i, &p)| (xz(p).map(f64::to_bits), i))
            .collect();
        Self { mesh, ids }
    }
    fn vertex(&mut self, p: Point) -> usize {
        *self.ids.entry(xz(p).map(f64::to_bits)).or_insert_with(|| {
            self.mesh.vertices.push(p);
            self.mesh.vertices.len() - 1
        })
    }
    fn ground(&mut self, t: &Terrain, [x, z]: Xz) -> usize {
        self.vertex([x, mesh::height_at(t, x, z), z])
    }
    fn cell(&mut self, t: &Terrain, x: f64, z: f64, d: f64) {
        let [a, b, c, e] = square(x, z, d).map(|p| self.ground(t, p));
        self.mesh.faces.extend([[a, b, e], [b, c, e]]);
    }
    fn retain(&mut self, t: &Terrain, tri: [Xz; 3], blocks: &[&Block], depth: u8) {
        if !blocks.iter().any(|b| overlaps(&tri, &b.shape, 0.0)) {
            let ids = tri.map(|p| self.ground(t, p));
            self.mesh.faces.push(ids);
        } else if depth > 0 {
            let c = std::array::from_fn(|i| (tri[0][i] + tri[1][i] + tri[2][i]) / 3.0);
            for (a, b) in sides(&tri) {
                self.retain(t, [a, b, c], blocks, depth - 1);
            }
        }
    }
}
fn square(x: f64, z: f64, d: f64) -> [Xz; 4] {
    [[x, z], [x + d, z], [x + d, z + d], [x, z + d]]
}
fn distance([x, z]: Xz, [a, b]: Xz, [u, v]: Xz) -> f64 {
    let (dx, dz) = (u - a, v - b);
    let n = dx * dx + dz * dz;
    let q = if n == 0.0 {
        0.0
    } else {
        (((x - a) * dx + (z - b) * dz) / n).clamp(0.0, 1.0)
    };
    (x - a - q * dx).hypot(z - b - q * dz)
}
fn cell([x, z]: Xz) -> (i32, i32) {
    ((x / 4.0).floor() as i32 * 4, (z / 4.0).floor() as i32 * 4)
}
impl Obstacles {
    fn patch(&self, t: &Terrain, m: &mut Mesh) {
        let trace_tree = trace(include_str!("../data/trunk.txt"));
        let mut new = std::collections::BTreeSet::new();
        for pair in trace_tree.windows(2) {
            let ([a, b], [u, v]) = (pair[0], pair[1]);
            let n = ((u - a).hypot(v - b) * 10.0).ceil().max(1.0) as i32;
            for i in 0..=n {
                new.insert(cell([
                    a + (u - a) * i as f64 / n as f64,
                    b + (v - b) * i as f64 / n as f64,
                ]));
            }
        }
        let mut interior: HashMap<_, Vec<Triangle>> = HashMap::new();
        let mut w = Weld::new(m);
        w.ids.retain(|&[x, z], _| {
            let (x, z) = (f64::from_bits(x), f64::from_bits(z));
            !(x > -356.0 && x < -264.0 && z > -6448.0 && z < -6332.0)
        });
        let gate = |(x, z): (i32, i32)| (-356..-264).contains(&x) && (-6448..-6332).contains(&z);
        for &f in &w.mesh.faces {
            new.remove(&cell(xz(center(f.map(|i| w.mesh.vertices[i])))));
        }
        for f in std::mem::take(&mut w.mesh.faces) {
            let tri = f.map(|i| w.mesh.vertices[i]);
            let mid = center(tri);
            let key = cell(xz(mid));
            if gate(key) {
                interior.entry(key).or_default().push(tri);
                continue;
            }
            if !(-366.0..-50.0).contains(&mid[0]) || !(-6632.0..-6320.0).contains(&mid[2]) {
                w.mesh.faces.push(f);
                continue;
            }
            let mut ring = Vec::new();
            for (i, j) in sides(&f) {
                ring.push(i);
                let (a, b) = (w.mesh.vertices[i], w.mesh.vertices[j]);
                if a[0] != b[0] && a[2] != b[2] {
                    continue;
                }
                let other = cell([a[0] + b[0] - mid[0], a[2] + b[2] - mid[2]]);
                if !gate(other) && !new.contains(&other) {
                    continue;
                }
                let count = ((a[0] - b[0]).hypot(a[2] - b[2]) * 2.0).round() as i32;
                for k in 1..count {
                    let p = std::array::from_fn(|l| a[l] + (b[l] - a[l]) * k as f64 / count as f64);
                    ring.push(if gate(other) {
                        w.vertex(p)
                    } else {
                        w.ground(t, xz(p))
                    });
                }
            }
            if ring.len() == 3 {
                w.mesh.faces.push(f);
            } else {
                let i = if mid[0] < -200.0 {
                    w.vertex(mid)
                } else {
                    w.ground(t, xz(mid))
                };
                w.mesh.faces.extend(sides(&ring).map(|(u, v)| [i, u, v]));
            }
        }
        let trunk = [
            [-75.512, -6612.714],
            [-72.602, -6614.858],
            [-69.324, -6613.456],
            [-68.956, -6609.910],
            [-71.866, -6607.766],
            [-75.144, -6609.168],
        ];
        for (a, b) in new {
            for i in 0..8 {
                for j in 0..8 {
                    let (x, z) = (a as f64 + i as f64 / 2.0, b as f64 + j as f64 / 2.0);
                    if !overlaps(&square(x, z, 0.5), &trunk, 0.2) {
                        w.cell(t, x, z, 0.5);
                    }
                }
            }
        }
        let path = trace(include_str!("../data/south-gate.txt"));
        for i in -712..-528 {
            for j in -12896..-12664 {
                let (x, z) = (i as f64 / 2.0, j as f64 / 2.0);
                let p = [x + 0.25, z + 0.25];
                let near = path.windows(2).any(|s| distance(p, s[0], s[1]) <= 1.5);
                if !near {
                    let h = mesh::height_at(t, p[0], p[1]);
                    if !interior.get(&cell(p)).is_some_and(|ts| {
                        ts.iter().any(|&tri| {
                            models::floor_height(tri, [p[0], h, p[1]])
                                .is_some_and(|y| (y - h).abs() <= 2.0)
                        })
                    }) {
                        continue;
                    }
                    if self.rails.iter().any(|r| {
                        sides(r).all(|(a, b)| cross(a, b, p) >= 0.0)
                            || sides(r).any(|(a, b)| distance(p, a, b) < 10.0)
                    }) {
                        continue;
                    }
                }
                let ring = square(x, z, 0.5);
                // One logged passage runs under a high overhang.
                let mut blocks = Vec::new();
                if !near || distance(p, path[28], path[28]) > 1.0 {
                    for block in &self.gate {
                        let [l, b, r, u] = block.bounds;
                        if x <= r
                            && x + 0.5 >= l
                            && z <= u
                            && z + 0.5 >= b
                            && overlaps(&ring, &block.shape, 0.0)
                        {
                            blocks.push(block);
                        }
                    }
                }
                if !blocks.is_empty()
                    && !path.iter().any(|&[a, b]| {
                        (a * 2.0).floor() == i as f64 && (b * 2.0).floor() == j as f64
                    })
                {
                    continue;
                }
                let [a, b, c, d] = ring;
                w.retain(t, [a, b, d], &blocks, 5);
                w.retain(t, [b, c, d], &blocks, 5);
            }
        }
    }
}

// Extend only along completed round trips, including minor lateral drift.
fn connect(mesh: &mut Mesh, t: &Terrain, paths: &str) {
    let mut cells = std::collections::BTreeSet::new();
    for path in paths.replace('\r', "").split("\n\n") {
        for pair in trace(path).windows(2) {
            let ([a, b], [u, v]) = (pair[0], pair[1]);
            let n = ((u - a).hypot(v - b) / 0.15).ceil().max(1.0) as i32;
            for i in 0..=n {
                let (x, z) = (
                    a + (u - a) * i as f64 / n as f64,
                    b + (v - b) * i as f64 / n as f64,
                );
                for (dx, dz) in [
                    (0.0, 0.0),
                    (-0.25, 0.0),
                    (0.25, 0.0),
                    (0.0, -0.25),
                    (0.0, 0.25),
                ] {
                    cells.insert(cell([x + dx, z + dz]));
                }
            }
        }
    }
    for &f in &mesh.faces {
        cells.remove(&cell(xz(center(f.map(|i| mesh.vertices[i])))));
    }
    let mut w = Weld::new(mesh);
    for (x, z) in cells {
        w.cell(t, x as f64, z as f64, 4.0);
    }
}

#[test]
fn terrain_fill_respects_rail_ends_openings_and_elevation() {
    let mut obstacles = Obstacles::default();
    let key = (96, 96);
    for z in [0.0, 20.0] {
        obstacles.fences.entry(key).or_default().push(Block::new(
            vec![[8.0, z], [8.0, z + 8.0]],
            0.0,
            12.0,
            0.0,
        ));
    }
    let allowed = obstacles.fence_guard(key);
    let face = |z, y| [[7.0, y, z], [9.0, y, z], [7.0, y, z + 2.0]];
    assert!(!allowed(face(4.0, 1.0)));
    assert!(!allowed(face(10.0, 1.0)));
    assert!(allowed(face(13.0, 1.0)));
    assert!(allowed(face(4.0, 16.0)));
    assert!(obstacles.fence_guard((97, 96))(face(4.0, 1.0)));
}
