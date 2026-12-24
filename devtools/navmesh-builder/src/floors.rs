//! Grounded side maps, raised Varanas streets and the Logar shed.
use crate::{
    archive::{Point, Result, World},
    mesh::{rounded, Mesh},
    models::{self, Fdb, Transform},
    obstacles::overlaps,
    write_mesh,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::Path,
};

#[derive(Default)]
struct Builder {
    mesh: Mesh,
    ids: HashMap<[u64; 3], usize>,
}
impl Builder {
    fn vertex(&mut self, p: Point) -> usize {
        *self.ids.entry(p.map(f64::to_bits)).or_insert_with(|| {
            self.mesh.vertices.push(p);
            self.mesh.vertices.len() - 1
        })
    }
    fn quad(&mut self, points: [Point; 4]) {
        let [a, b, c, d] = points.map(|p| self.vertex(p));
        self.mesh.faces.extend([[a, b, c], [b, d, c]]);
    }
}
pub fn build(output: &Path, world: &World, fdb: &Fdb, maps: [(&World, &[u8]); 2]) -> Result<()> {
    let root = output.join("terrain-refined");
    fs::create_dir(&root)?;
    for ((map, raw), name) in maps
        .into_iter()
        .zip(["fungus-garden", "millers-ranch-integrated"])
    {
        let mut builder = dry(map, fdb, &models::placements(raw)?)?;
        if name.starts_with("millers") {
            join_ranch(&mut builder)?;
        }
        // These counts are versioned with the four archive fingerprints. Do not
        // publish a floor when a decoding change drops part of a prop or route.
        let expected = if name.starts_with("millers") {
            31501
        } else {
            34179
        };
        if builder.mesh.faces.len() != expected {
            return Err(format!("unexpected {name} coverage").into());
        }
        write_mesh(&root.join(format!("{name}.lua")), &builder.mesh)?;
    }
    let areas = output.join("world/areas");
    for (side, bounds) in [
        ("east", [4250.0, 44.0, -420.0, 4980.0, 64.0, 490.0]),
        ("west", [2770.0, 41.0, -1180.0, 4310.0, 63.0, -550.0]),
    ] {
        let mesh = streets(world, bounds)?;
        if mesh.faces.len() != if side == "east" { 25552 } else { 45920 } {
            return Err(format!("unexpected {side} street coverage").into());
        }
        write_mesh(&areas.join(format!("varanas-{side}-streets.lua")), &mesh)?;
    }
    write_mesh(&areas.join("logar-shed.lua"), &shed())?;
    Ok(())
}
fn dry(world: &World, fdb: &Fdb, props: &[(Vec<u8>, Transform)]) -> Result<Builder> {
    let mut models = HashMap::new();
    let mut boxes: HashMap<_, Vec<[f64; 6]>> = HashMap::new();
    let (mut xmin, mut zmin, mut xmax, mut zmax) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    let bin = |v: f64| (v / 32.0).floor() as i32;
    for (name, placement) in props {
        let (x, z) = (placement[7], placement[9]);
        xmin = xmin.min(x);
        zmin = zmin.min(z);
        xmax = xmax.max(x);
        zmax = zmax.max(z);
        for &tri in models
            .entry(name)
            .or_insert_with(|| fdb.prop(name, true).unwrap_or_default())
            .iter()
        {
            let mut bounds = [
                f64::INFINITY,
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ];
            for p in tri.map(|p| models::transform(p, *placement)) {
                for k in 0..3 {
                    let pad = if k == 1 { 0.0 } else { 1.0 };
                    bounds[k] = bounds[k].min(p[k] - pad);
                    bounds[k + 3] = bounds[k + 3].max(p[k] + pad);
                }
            }
            // Index by the lower corner of each candidate 7.5-unit cell.
            for i in bin(bounds[0] - 7.5)..=bin(bounds[3]) {
                for j in bin(bounds[2] - 7.5)..=bin(bounds[5]) {
                    boxes.entry((i, j)).or_default().push(bounds);
                }
            }
        }
    }
    let mut out = Builder::default();
    for key in world.keys() {
        let t = world.terrain(key)?;
        let (lo, hi) = t.height_range();
        if t.water != Some(f64::NEG_INFINITY) || hi - lo <= 0.1 {
            continue;
        }
        for j in 0..64 {
            for i in 0..64 {
                let (x, z) = (t.x + i as f64 * 7.5, t.z + j as f64 * 7.5);
                if x < xmin || x + 7.5 > xmax || z < zmin || z + 7.5 > zmax {
                    continue;
                }
                let h = [0, 1, 65, 66].map(|a| t.height[j * 65 + i + a]);
                let lo = h.into_iter().fold(f64::INFINITY, f64::min);
                let hi = h.into_iter().fold(f64::NEG_INFINITY, f64::max);
                if boxes.get(&(bin(x), bin(z))).is_some_and(|bs| {
                    bs.iter().any(|&[a, b, c, d, e, f]| {
                        a <= x + 7.5
                            && x <= d
                            && c <= z + 7.5
                            && z <= f
                            && b <= hi + 8.0
                            && e >= lo + 0.25
                    })
                }) {
                    continue;
                }
                let p = [
                    [x, h[0], z],
                    [x + 7.5, h[1], z],
                    [x, h[2], z + 7.5],
                    [x + 7.5, h[3], z + 7.5],
                ];
                for [a, b, c] in [[0, 2, 1], [1, 2, 3]] {
                    if models::walkable([p[a], p[b], p[c]], 0.75) {
                        let f = [c, b, a].map(|k| out.vertex(p[k].map(rounded)));
                        out.mesh.faces.push(f);
                    }
                }
            }
        }
    }
    Ok(out)
}
fn join_ranch(out: &mut Builder) -> Result<()> {
    let mut path = Vec::new();
    for line in include_str!("../data/ranch.txt").lines() {
        let mut nums = line.split_whitespace().map(|v| v.parse::<f64>().unwrap());
        path.push(std::array::from_fn(|_| nums.next().unwrap()));
    }
    let bank = [4147.5, 4140.0].map(|x| {
        out.mesh
            .vertices
            .iter()
            .position(|p| p[0] == x && p[2] == 3360.0 && p[1].abs() < 0.1)
    });
    let [Some(left), Some(right)] = bank else {
        return Err("missing Ranch landing".into());
    };
    if !out
        .mesh
        .faces
        .iter()
        .any(|f| f.contains(&left) && f.contains(&right))
    {
        return Err("disconnected Ranch landing".into());
    }
    path.push([4143.75, out.mesh.vertices[left][1], 3360.0]);
    let mut prev: Option<[usize; 2]> = None;
    for i in 0..path.len() {
        let pair = if i + 1 == path.len() {
            [left, right]
        } else {
            crate::surveys::sides(&path, i, 0.95, 0.95)?.map(|p| out.vertex(p))
        };
        if let Some([a, b]) = prev {
            let [c, d] = pair;
            out.mesh.faces.extend([[a, b, c], [b, d, c]]);
        }
        prev = Some(pair);
    }
    Ok(())
}

fn streets(world: &World, [west, low, south, east, high, north]: [f64; 6]) -> Result<Mesh> {
    let mut cells = BTreeSet::new();
    let mut corners: BTreeMap<_, BTreeSet<i64>> = BTreeMap::new();
    let first = |x: f64| ((x - 0.02) / 5.0).ceil() as i32;
    let last = |x: f64| ((x + 0.02) / 5.0).floor() as i32;
    let quad = |x: i32, z: i32| [(x, z), (x + 1, z), (x, z + 1), (x + 1, z + 1)];
    for key in world.keys() {
        let (x, z) = crate::tiled::origin(key);
        if !crate::tiled::meets(x, z, [west as i32, south as i32, east as i32, north as i32]) {
            continue;
        }
        for [a, b, c, d, e, f] in world.nodes(key)?.unwrap_or_default() {
            let y = (b + e) / 2.0;
            if y < low || y > high {
                continue;
            }
            let h = (y * 10000.0).round_ties_even() as i64;
            for i in first(a.max(west))..last(d.min(east)) {
                for j in first(c.max(south))..last(f.min(north)) {
                    cells.insert((i, j, h));
                    for p in quad(i, j) {
                        corners.entry(p).or_default().insert(h);
                    }
                }
            }
        }
    }
    // Average close samples at a common corner without welding stacked streets.
    let mut heights = HashMap::new();
    for (p, values) in corners {
        let mut group: Vec<i64> = Vec::new();
        for y in values.into_iter().chain([i64::MAX]) {
            if !group.is_empty() && y - group[0] > 16000 {
                let avg =
                    group.iter().map(|&v| v as f64 / 10000.0).sum::<f64>() / group.len() as f64;
                let h = format!("{avg:.4}").parse::<f64>()?;
                for old in group.drain(..) {
                    heights.insert((p, old), h);
                }
            }
            group.push(y);
        }
    }
    let mut out = Builder::default();
    let mut seen = HashSet::new();
    for (x, z, y) in cells {
        let points = quad(x, z).map(|p| [(5 * p.0) as f64, heights[&(p, y)], (5 * p.1) as f64]);
        if points
            .iter()
            .any(|p| points.iter().any(|q| (p[1] - q[1]).abs() > 3.0))
        {
            continue;
        }
        out.quad(points);
    }
    out.mesh.faces.retain(|&f| seen.insert(f));
    Ok(out.mesh)
}
fn shed() -> Mesh {
    // Surveyed local floor, with two ground-level crates and a sloping threshold.
    let yaw = 2.0 * 0.737f64.atan2(0.676);
    let (s, c) = yaw.sin_cos();
    let crates = [
        (450.225, -8189.692, 0.245f64, 0.970),
        (463.373, -8184.373, -0.012, 1.0),
    ]
    .map(|(x, z, q, w)| {
        let (a, b) = (x - 457.606, z + 8176.389);
        let (u, v) = (2.0 * q.atan2(w) - yaw).sin_cos();
        [[-4.68, -4.68], [4.68, -4.68], [4.68, 4.68], [-4.68, 4.68]]
            .map(|[i, j]| [c * a - s * b + v * i + u * j, s * a + c * b - u * i + v * j])
    });
    let mut out = Builder::default();
    for i in -40..44 {
        for j in -24..69 {
            if !(i >= -36 && j < 28 || i < -28 && j >= 24) {
                continue;
            }
            let (x, z) = (i as f64 / 2.0, j as f64 / 2.0);
            let ring = [[x, z], [x + 0.5, z], [x + 0.5, z + 0.5], [x, z + 0.5]];
            if crates.iter().any(|r| overlaps(&ring, r, 0.0)) {
                continue;
            }
            out.quad([0, 1, 3, 2].map(|k| {
                let [x, z] = ring[k];
                let y = if z <= 14.0 {
                    1.7
                } else if z <= 16.5 {
                    1.7 - 0.79 * (z - 14.0) / 2.5
                } else if z <= 24.5 {
                    0.91 - 1.27 * (z - 16.5) / 8.0
                } else {
                    -0.36 - 0.25 * (z - 24.5) / 10.0
                };
                [
                    457.606 + c * x + s * z,
                    23.714 + y,
                    -8176.389 - s * x + c * z,
                ]
            }));
        }
    }
    out.mesh
}

#[cfg(test)]
#[test]
fn shed_threshold_connects_around_both_crates() {
    let floor = shed();
    assert_eq!(floor.faces.len(), 7762);
    let roots = crate::tiled::topology(&floor).0;
    assert!(roots.iter().all(|r| *r == roots[0]));
}
