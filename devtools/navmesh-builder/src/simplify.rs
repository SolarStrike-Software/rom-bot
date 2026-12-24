use crate::mesh::{Face, Mesh};

const STEP: f64 = 4.0;
const SIDE: usize = 121;
const CLEARANCE: usize = 3; // Original cells kept around every edge or hole.
const PATCH_SIZES: [usize; 4] = [32, 16, 8, 4]; // 128, 64, 32 and 16 world units.
const HEIGHT_ERROR: f64 = 0.5;
const MAX_GRADE: f64 = 0.45;

pub fn open_ground(mesh: &Mesh, x: i32, z: i32) -> Option<Mesh> {
    let mut points = vec![None; SIDE * SIDE];
    let mut coordinates = Vec::with_capacity(mesh.vertices.len());
    for (i, &[px, _, pz]) in mesh.vertices.iter().enumerate() {
        let (col, row) = ((px - f64::from(x)) / STEP, (pz - f64::from(z)) / STEP);
        if !(0.0..SIDE as f64).contains(&col)
            || !(0.0..SIDE as f64).contains(&row)
            || col.fract() != 0.0
            || row.fract() != 0.0
        {
            return None;
        }
        let (col, row) = (col as usize, row as usize);
        if points[col * SIDE + row].replace(i).is_some() {
            return None;
        }
        coordinates.push((col, row));
    }

    let mut cells = vec![[None; 2]; SIDE * SIDE];
    for (i, face) in mesh.faces.iter().enumerate() {
        let [a, b, c] = face.map(|id| coordinates[id]);
        let (col, row, half) = match [a, b, c] {
            [(col, row), east, north] if east == (col + 1, row) && north == (col, row + 1) => {
                (col, row, 0)
            }
            [(east, row), top, west]
                if east > 0 && top == (east, row + 1) && west == (east - 1, row + 1) =>
            {
                (east - 1, row, 1)
            }
            _ => return None,
        };
        if cells[col * SIDE + row][half].replace(i).is_some() {
            return None;
        }
    }

    // A summed-area table gives a constant-time check for missing triangles
    // anywhere in a patch or its clearance buffer.
    let mut gaps = vec![0i32; SIDE * SIDE];
    for col in 1..SIDE {
        for row in 1..SIDE {
            let at = col * SIDE + row;
            gaps[at] = gaps[at - SIDE] + gaps[at - 1] - gaps[at - SIDE - 1]
                + i32::from(cells[at - SIDE - 1].contains(&None));
        }
    }
    let mut replaced = vec![false; mesh.faces.len()];
    let mut replacement = Vec::new();
    for size in PATCH_SIZES {
        for col in (size..SIDE - 1).step_by(size) {
            let far_col = col + size;
            if far_col + CLEARANCE >= SIDE {
                break;
            }
            for row in (size..SIDE - 1).step_by(size) {
                let far_row = row + size;
                if far_row + CLEARANCE >= SIDE {
                    break;
                }
                // Powers of two use the same grid. A smaller patch that
                // overlaps a previously accepted one is wholly inside it.
                if cells[col * SIDE + row][0].is_some_and(|i| replaced[i]) {
                    continue;
                }
                let gap = |i, j| gaps[i * SIDE + j];
                if gap(far_col + CLEARANCE, far_row + CLEARANCE)
                    - gap(col - CLEARANCE, far_row + CLEARANCE)
                    - gap(far_col + CLEARANCE, row - CLEARANCE)
                    + gap(col - CLEARANCE, row - CLEARANCE)
                    != 0
                {
                    continue;
                }
                let vertex =
                    |i: usize, j: usize| points[i * SIDE + j].expect("complete ground grid");
                let height = |i, j| mesh.vertices[vertex(i, j)][1];
                let base = height(col, row);
                let dx = (height(far_col, row) - base) / size as f64;
                let dz = (height(col, far_row) - base) / size as f64;
                let (mut low, mut high) = (0.0f64, 0.0f64);
                for i in 0..=size {
                    for j in 0..=size {
                        let error =
                            height(col + i, row + j) - (base + dx * i as f64 + dz * j as f64);
                        low = low.min(error);
                        high = high.max(error);
                    }
                }
                // Both surfaces interpolate within the same residual range
                // relative to this plane, even where their diagonals cross.
                if high - low > HEIGHT_ERROR {
                    continue;
                }
                let ring: Vec<_> = (col..far_col)
                    .map(|i| vertex(i, row))
                    .chain((row..far_row).map(|j| vertex(far_col, j)))
                    .chain((col + 1..=far_col).rev().map(|i| vertex(i, far_row)))
                    .chain((row + 1..=far_row).rev().map(|j| vertex(col, j)))
                    .collect();
                let center = vertex(col + size / 2, row + size / 2);
                let fan = ring
                    .iter()
                    .zip(ring.iter().cycle().skip(1))
                    .map(|(&a, &b)| [center, a, b]);
                if !fan.clone().all(|face| grade(mesh, face) <= MAX_GRADE) {
                    continue;
                }
                replacement.extend(fan);
                for i in col..far_col {
                    for j in row..far_row {
                        for face in cells[i * SIDE + j].into_iter().flatten() {
                            replaced[face] = true;
                        }
                    }
                }
            }
        }
    }
    if replacement.is_empty() {
        return None;
    }
    let mut faces: Vec<_> = mesh
        .faces
        .iter()
        .zip(replaced)
        .filter_map(|(&face, removed)| (!removed).then_some(face))
        .collect();
    faces.extend(replacement);
    let mut used = vec![false; mesh.vertices.len()];
    for i in faces.iter().flatten() {
        used[*i] = true;
    }
    let mut remap = vec![0; used.len()];
    let mut vertices = Vec::new();
    for (i, used) in used.into_iter().enumerate() {
        if used {
            remap[i] = vertices.len();
            vertices.push(mesh.vertices[i]);
        }
    }
    for i in faces.iter_mut().flatten() {
        *i = remap[*i];
    }
    Some(Mesh { vertices, faces })
}

fn grade(mesh: &Mesh, face: Face) -> f64 {
    let [[ax, ay, az], [bx, by, bz], [cx, cy, cz]] = face.map(|i| mesh.vertices[i]);
    let area = (bx - ax) * (cz - az) - (cx - ax) * (bz - az);
    let dx = (by - ay) * (cz - az) - (cy - ay) * (bz - az);
    let dz = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
    dx.hypot(dz) / area
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{archive::Terrain, mesh, tiled};
    use std::collections::BTreeSet;

    #[test]
    fn large_flat_patches_keep_the_obstacle_margin_and_tile_seams() {
        let terrain = Terrain {
            x: 0.0,
            z: 0.0,
            height: vec![0.0; 65 * 65],
            water: Some(f64::NEG_INFINITY),
            water_layers: Vec::new(),
        };
        let mut original = mesh::terrain(&terrain, &[[0.0, 0.0, 0.0, 480.0, 0.0, 480.0]], None);
        // Carve a rectangular obstacle wholly inside the flat ground.
        original.faces.retain(|face| {
            !face.iter().all(|&i| {
                let [x, _, z] = original.vertices[i];
                (200.0..=208.0).contains(&x) && (200.0..=208.0).contains(&z)
            })
        });
        let simplified = open_ground(&original, 0, 0).expect("flat terrain should simplify");
        assert!(simplified.faces.len() < original.faces.len() / 2);
        assert!(simplified.faces.iter().any(|face| {
            let x = face.map(|i| simplified.vertices[i][0]);
            x[0].max(x[1]).max(x[2]) - x[0].min(x[1]).min(x[2]) > 32.0
        }));

        let obstacle_faces = |mesh: &Mesh| -> BTreeSet<_> {
            mesh.faces
                .iter()
                .filter_map(|face| {
                    let points = face.map(|i| {
                        let [x, _, z] = mesh.vertices[i];
                        (x as i32, z as i32)
                    });
                    points
                        .iter()
                        .all(|(x, z)| (188..=220).contains(x) && (188..=220).contains(z))
                        .then_some(points)
                })
                .collect()
        };
        assert_eq!(obstacle_faces(&original), obstacle_faces(&simplified));
        assert_eq!(
            tiled::seam_remap(&original, &simplified, (96, 96))
                .unwrap()
                .len(),
            1
        );
    }
}
