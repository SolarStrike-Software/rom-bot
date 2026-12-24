use crate::{
    archive::{Bounds, Point},
    models::{self, Fdb, Transform, Triangle},
};
use std::collections::{BTreeMap, HashMap};

const BIN: f64 = 16.;
const CLEARANCE: f64 = 8.;
const MARGIN: f64 = 1.;

#[derive(Clone, Copy)]
struct Solid {
    triangle: Triangle,
    bounds: Bounds,
    floor: bool,
}

struct Node {
    bounds: Bounds,
    range: std::ops::Range<usize>,
    children: Option<(usize, usize)>,
}

#[derive(Default)]
pub struct Collision {
    solids: Vec<Solid>,
    nodes: Vec<Node>,
    unknown: HashMap<(i32, i32), Vec<Point>>,
    pub issues: BTreeMap<String, (usize, Point)>,
    pub placements: usize,
}

fn bins(x: f64, z: f64, x1: f64, z1: f64, size: f64) -> impl Iterator<Item = (i32, i32)> {
    let bin = move |value: f64| (value / size).floor() as i32;
    (bin(x)..=bin(x1)).flat_map(move |i| (bin(z)..=bin(z1)).map(move |j| (i, j)))
}

impl Collision {
    pub fn load(
        fdb: &Fdb,
        placed: &[(Vec<u8>, Transform)],
        [x0, z0, x1, z1]: [i32; 4],
        tiled: bool,
    ) -> Self {
        let bounds = [x0, z0, x1, z1].map(f64::from);
        let mut result = Self::default();
        let mut cache = HashMap::new();
        for (asset, mut pose) in placed {
            if asset.starts_with(b"model\\character\\") {
                continue;
            }
            let point = [pose[7], pose[8], pose[9]];
            if point[0] < bounds[0] - 960.
                || point[0] > bounds[2] + 960.
                || point[2] < bounds[1] - 960.
                || point[2] > bounds[3] + 960.
            {
                continue;
            }
            let (triangles, incomplete) = cache
                .entry(asset.as_slice())
                .or_insert_with(|| fdb.collision_asset(asset, tiled));
            if *incomplete
                && point[0] >= bounds[0] - 32.
                && point[0] <= bounds[2] + 32.
                && point[2] >= bounds[1] - 32.
                && point[2] <= bounds[3] + 32.
            {
                let issue = result
                    .issues
                    .entry(String::from_utf8_lossy(asset).into_owned())
                    .or_insert((0, point));
                issue.0 += 1;
                for key in bins(
                    point[0] - 32.,
                    point[2] - 32.,
                    point[0] + 32.,
                    point[2] + 32.,
                    BIN,
                ) {
                    result.unknown.entry(key).or_default().push(point);
                }
            }
            if !triangles.is_empty() {
                result.placements += 1;
            }
            // The measured city, public Abbey and north drawbridge use
            // the conjugate of the stored placement quaternion.
            if [
                b"\\act_varanas.ros".as_slice(),
                b"\\monastary_world.ros",
                b"\\drawbridge.ros",
            ]
            .iter()
            .any(|suffix| asset.ends_with(suffix))
            {
                for q in &mut pose[3..6] {
                    *q = -*q;
                }
            }
            let structural = structural_floor(asset);
            for triangle in triangles {
                result.insert(
                    triangle.map(|p| models::transform(p, pose)),
                    bounds,
                    structural,
                );
            }
        }
        result.prepare();
        eprintln!(
            "Indexed {} authored collision triangles from {} placements",
            result.solids.len(),
            result.placements
        );
        result
    }

    pub(super) fn insert(&mut self, triangle: Triangle, bounds: [f64; 4], structural: bool) {
        let min: Point = std::array::from_fn(|i| {
            triangle
                .map(|p| p[i])
                .into_iter()
                .fold(f64::INFINITY, f64::min)
        });
        let max: Point = std::array::from_fn(|i| {
            triangle
                .map(|p| p[i])
                .into_iter()
                .fold(f64::NEG_INFINITY, f64::max)
        });
        let low_x = min[0].max(bounds[0] - 480.);
        let low_z = min[2].max(bounds[1] - 480.);
        let high_x = max[0].min(bounds[2] + 480.);
        let high_z = max[2].min(bounds[3] + 480.);
        if low_x > high_x || low_z > high_z {
            return;
        }
        self.solids.push(Solid {
            triangle,
            bounds: [min[0], min[1], min[2], max[0], max[1], max[2]],
            floor: structural && models::walkable(triangle, 0.65),
        });
    }

    pub(super) fn prepare(&mut self) {
        if !self.solids.is_empty() {
            partition(&mut self.solids, 0, &mut self.nodes);
        }
    }

    fn any(&self, bounds: Bounds, mut visit: impl FnMut(&Solid) -> bool) -> bool {
        !self.nodes.is_empty() && self.visit(0, &bounds, &mut visit)
    }

    fn visit(&self, id: usize, bounds: &Bounds, visit: &mut impl FnMut(&Solid) -> bool) -> bool {
        let node = &self.nodes[id];
        if !intersects(&node.bounds, bounds) {
            return false;
        }
        if let Some((a, b)) = node.children {
            self.visit(a, bounds, visit) || self.visit(b, bounds, visit)
        } else {
            self.solids[node.range.clone()]
                .iter()
                .any(|solid| intersects(&solid.bounds, bounds) && visit(solid))
        }
    }

    pub fn has_tile(&self, x: f64, z: f64) -> bool {
        self.any(
            [
                x - MARGIN,
                f64::NEG_INFINITY,
                z - MARGIN,
                x + 480. + MARGIN,
                f64::INFINITY,
                z + 480. + MARGIN,
            ],
            |_| true,
        ) || bins(
            x - MARGIN,
            z - MARGIN,
            x + 480. + MARGIN,
            z + 480. + MARGIN,
            BIN,
        )
        .any(|key| self.unknown.contains_key(&key))
    }

    pub fn heights(&self, x: f64, z: f64) -> Vec<f64> {
        let mut heights = Vec::new();
        self.any([x, f64::NEG_INFINITY, z, x, f64::INFINITY, z], |solid| {
            if let Some(y) = height_at(solid, x, z) {
                heights.push(y);
            }
            false
        });
        heights
    }

    pub fn supports(&self, p: Point, tolerance: f64) -> bool {
        let [x, y, z] = p;
        self.any([x, y - tolerance, z, x, y + tolerance, z], |s| {
            height_at(s, x, z).is_some_and(|height| (height - y).abs() <= tolerance)
        })
    }

    pub fn clear(&self, x: f64, z: f64, face: Triangle) -> bool {
        self.clear_square(x, z, 4., face)
    }

    pub fn clear_square(&self, x: f64, z: f64, width: f64, face: Triangle) -> bool {
        let footprint = [
            x - MARGIN,
            z - MARGIN,
            x + width + MARGIN,
            z + width + MARGIN,
        ];
        let [x, z, x1, z1] = footprint;
        // The clearance footprint extends outside the face. Include its
        // extrapolated height range in the coarse reject before clipping.
        let heights = [[x, 0., z], [x1, 0., z], [x, 0., z1], [x1, 0., z1]].map(|p| plane(face, p));
        let low = heights.into_iter().fold(f64::INFINITY, f64::min);
        let high = heights.into_iter().fold(f64::NEG_INFINITY, f64::max);
        for key in bins(x, z, x1, z1, BIN) {
            if self
                .unknown
                .get(&key)
                .into_iter()
                .flatten()
                .any(|p| p[0] + 32. >= x && p[0] - 32. <= x1 && p[2] + 32. >= z && p[2] - 32. <= z1)
            {
                return false;
            }
        }
        !self.any([x, low + 0.25, z, x1, high + CLEARANCE, z1], |solid| {
            obstructs(solid.triangle, face, footprint)
        })
    }
}

fn structural_floor(asset: &[u8]) -> bool {
    use crate::archive::find;
    if find(asset, b"\\vegetation\\").is_some() {
        return false;
    }
    let name = asset.rsplit(|&byte| byte == b'\\').next().unwrap_or(asset);
    asset.starts_with(b"model\\dungeon\\")
        || asset.starts_with(b"model\\tilemap\\")
        || find(asset, b"\\building\\").is_some()
        || [b"bridge".as_slice(), b"stair", b"ramp", b"cave", b"mine"]
            .iter()
            .any(|word| find(name, word).is_some())
}

fn intersects(a: &Bounds, b: &Bounds) -> bool {
    (0..3).all(|i| a[i] <= b[i + 3] && b[i] <= a[i + 3])
}

fn partition(solids: &mut [Solid], from: usize, nodes: &mut Vec<Node>) -> usize {
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for solid in solids.iter() {
        for i in 0..3 {
            bounds[i] = bounds[i].min(solid.bounds[i]);
            bounds[i + 3] = bounds[i + 3].max(solid.bounds[i + 3]);
        }
    }
    let id = nodes.len();
    nodes.push(Node {
        bounds,
        range: from..from + solids.len(),
        children: None,
    });
    if solids.len() > 12 {
        let extent = |i: usize| bounds[i + 3] - bounds[i];
        let axis = (0..3)
            .max_by(|&a, &b| extent(a).total_cmp(&extent(b)))
            .unwrap();
        let center = |s: &Solid| s.bounds[axis] + s.bounds[axis + 3];
        let middle = solids.len() / 2;
        solids.select_nth_unstable_by(middle, |a, b| center(a).total_cmp(&center(b)));
        let (a, b) = solids.split_at_mut(middle);
        let a = partition(a, from, nodes);
        let b = partition(b, from + middle, nodes);
        nodes[id].children = Some((a, b));
    }
    id
}

fn height_at(solid: &Solid, x: f64, z: f64) -> Option<f64> {
    if !solid.floor {
        return None;
    }
    let [a, b, c] = solid.triangle;
    let p = [x, 0., z];
    let weights = [
        models::cross(b, c, p),
        models::cross(c, a, p),
        models::cross(a, b, p),
    ];
    weights
        .iter()
        .all(|w| *w <= 1e-8)
        .then(|| plane(solid.triangle, p))
}

pub fn plane([a, b, c]: Triangle, p: Point) -> f64 {
    (models::cross(b, c, p) * a[1] + models::cross(c, a, p) * b[1] + models::cross(a, b, p) * c[1])
        / models::cross(a, b, c)
}

fn obstructs(solid: Triangle, floor: Triangle, [x, z, x1, z1]: [f64; 4]) -> bool {
    // Clip the collision triangle to the buffered footprint before
    // comparing heights. The points retain Y even for vertical walls.
    let mut vertices = solid.to_vec();
    let mut clipped = Vec::with_capacity(7);
    for (axis, edge, sign) in [(0, x, 1.), (0, x1, -1.), (2, z, 1.), (2, z1, -1.)] {
        let Some(&last) = vertices.last() else {
            return false;
        };
        let mut a = last;
        for &b in &vertices {
            let da = sign * (a[axis] - edge);
            let db = sign * (b[axis] - edge);
            if (da >= 0.) != (db >= 0.) {
                let t = da / (da - db);
                clipped.push(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t));
            }
            if db >= 0. {
                clipped.push(b);
            }
            a = b;
        }
        std::mem::swap(&mut vertices, &mut clipped);
        clipped.clear();
    }
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in vertices {
        let delta = p[1] - plane(floor, p);
        min = min.min(delta);
        max = max.max(delta);
    }
    max > 0.25 && min < CLEARANCE
}
