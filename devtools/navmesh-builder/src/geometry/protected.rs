//! Conservative fill mask for surveyed routes and obstacles.
use crate::{
    archive::{Key, Point},
    mesh::Mesh,
    models::Triangle,
};
use std::collections::HashSet;

const STEP: f64 = 4.0;
const SIDE: usize = 120;
const APPROACH_MARGIN: f64 = 12.0;

// Keep these bounds in sync with the surveyed landings and station paths.
const SURVEY_AREAS: &[[i32; 4]] = &[
    [839, 13, 881, 196],        // Silverspring wooden bridge
    [2576, -61, 3381, 1022],    // Varanas gate bridge
    [2739, 954, 2759, 958],     // gates transporter
    [3363, -622, 3622, -59],    // lower city
    [2907, -833, 3036, -786],   // west transporter
    [2770, -1180, 4310, -550],  // west streets
    [3660, -1247, 3685, -1033], // west main stairs
    [3698, -942, 4022, -659],   // west wishing well
    [4018, -958, 4022, -907],   // wishing well stairs
    [4743, -1971, 4994, -1810], // plaza courtyard
];

pub fn transfer_areas(key: Key) -> Option<&'static [[i32; 4]]> {
    matches!(
        key,
        (97, 96)
            | (101, 93 | 94 | 97 | 98)
            | (102, 93..=97)
            | (103, 93..=95)
            | (104, 93 | 94)
            | (106, 92)
    )
    .then_some(SURVEY_AREAS)
}

pub struct FillMask {
    x: f64,
    z: f64,
    exterior: Vec<bool>,
}

impl FillMask {
    pub fn new(x: i32, z: i32, corrected: &Mesh, native: &Mesh, areas: &[[i32; 4]]) -> Self {
        let mut mask = Self {
            x: f64::from(x),
            z: f64::from(z),
            exterior: vec![false; SIDE * SIDE],
        };
        let mut locked = vec![false; SIDE * SIDE];
        for [x, z, ex, ez] in areas.iter().map(|area| area.map(f64::from)) {
            mask.lock(
                [[x, 0.0, z], [ex, 0.0, z], [x, 0.0, ez]],
                APPROACH_MARGIN,
                &mut locked,
            );
        }
        let mut retained = HashSet::new();
        for face in &corrected.faces {
            let tri = face.map(|i| corrected.vertices[i]);
            retained.insert(face_key(tri));
            mask.lock(tri, 0.0, &mut locked);
        }
        for face in &native.faces {
            let tri = face.map(|i| native.vertices[i]);
            if !retained.contains(&face_key(tri)) {
                // A removed or replaced native face can represent a survey carve.
                // Preserve its projected footprint plus one original grid cell.
                mask.lock(tri, STEP, &mut locked);
            }
        }
        // An enclosed hole may be authored even where native data is absent.
        // Only expand into the exterior connected to the tile perimeter.
        let mut queue = Vec::new();
        for i in 0..SIDE {
            queue.extend([(i, 0), (i, SIDE - 1), (0, i), (SIDE - 1, i)]);
        }
        while let Some((i, j)) = queue.pop() {
            let at = i * SIDE + j;
            if locked[at] || mask.exterior[at] {
                continue;
            }
            mask.exterior[at] = true;
            if i > 0 {
                queue.push((i - 1, j));
            }
            if i + 1 < SIDE {
                queue.push((i + 1, j));
            }
            if j > 0 {
                queue.push((i, j - 1));
            }
            if j + 1 < SIDE {
                queue.push((i, j + 1));
            }
        }
        mask
    }

    pub fn allows(&self, tri: Triangle) -> bool {
        let [x, z] = self.cells(tri, 0.0);
        !x.is_empty()
            && !z.is_empty()
            && x.into_iter()
                .all(|i| z.clone().all(|j| self.exterior[i * SIDE + j]))
    }

    fn lock(&self, tri: Triangle, pad: f64, values: &mut [bool]) {
        let [x, z] = self.cells(tri, pad);
        for i in x {
            for j in z.clone() {
                values[i * SIDE + j] = true;
            }
        }
    }

    fn cells(&self, tri: Triangle, pad: f64) -> [std::ops::Range<usize>; 2] {
        [(0, self.x), (2, self.z)].map(|(axis, origin)| {
            let [a, b, c] = tri.map(|p| p[axis]);
            let low = ((a.min(b).min(c) - origin - pad + 1e-7) / STEP).floor();
            let high = ((a.max(b).max(c) - origin + pad - 1e-7) / STEP).ceil();
            low.clamp(0.0, SIDE as f64) as usize..high.clamp(0.0, SIDE as f64) as usize
        })
    }
}

fn face_key(tri: [Point; 3]) -> [[i64; 3]; 3] {
    let mut key = tri.map(|p| p.map(|v| (v * 100_000.0).round_ties_even() as i64));
    key.sort_unstable();
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(x: f64, z: f64) -> Triangle {
        [[x, 0.0, z], [x + 4.0, 0.0, z], [x, 0.0, z + 4.0]]
    }

    fn mesh(tris: impl IntoIterator<Item = Triangle>) -> Mesh {
        let mut mesh = Mesh::default();
        for tri in tris {
            let i = mesh.vertices.len();
            mesh.vertices.extend(tri);
            mesh.faces.push([i, i + 1, i + 2]);
        }
        mesh
    }

    #[test]
    fn fill_preserves_survey_carves_and_enclosed_holes() {
        let surveyed = mesh((0..3).flat_map(|i| {
            (0..3).filter_map(move |j| {
                (i != 1 || j != 1).then(|| face(40.0 + 4.0 * i as f64, 40.0 + 4.0 * j as f64))
            })
        }));
        let original = mesh([face(80.0, 80.0)]);
        let mask = FillMask::new(0, 0, &surveyed, &original, &[[192, 192, 208, 220]]);
        assert!(!mask.allows(face(180.0, 200.0)));
        assert!(mask.allows(face(176.0, 200.0)));
        assert!(!mask.allows(face(44.0, 44.0)));
        assert!(!mask.allows(face(76.0, 80.0)));
        assert!(!mask.allows(face(40.0, 40.0)));
        assert!(!mask.allows(face(40.0, 40.0).map(|[x, _, z]| [x, 20.0, z])));
        assert!(mask.allows(face(100.0, 100.0)));
    }
}
