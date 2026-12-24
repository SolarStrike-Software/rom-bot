use crate::{
    archive::{Bounds, Point, Terrain},
    models::Surface,
};
use std::{
    collections::{BTreeSet, HashMap},
    io::{self, Write},
};

pub type Face = [usize; 3];

#[derive(Default, PartialEq, Debug)]
pub struct Mesh {
    pub vertices: Vec<Point>,
    pub faces: Vec<Face>,
}

pub fn height_at(terrain: &Terrain, x: f64, z: f64) -> f64 {
    let (col, row) = ((x - terrain.x) / 7.5, (z - terrain.z) / 7.5);
    let (a, b) = ((col as usize).min(63), (row as usize).min(63));
    let (u, v) = (col - a as f64, row - b as f64);
    let i = 65 * b + a;
    let h = &terrain.height;
    if u + v <= 1.0 {
        (1.0 - u - v) * h[i] + u * h[i + 1] + v * h[i + 65]
    } else {
        (u + v - 1.0) * h[i + 66] + (1.0 - v) * h[i + 1] + (1.0 - u) * h[i + 65]
    }
}

pub fn rounded(y: f64) -> f64 {
    (y * 100000.0).round_ties_even() / 100000.0
}

pub fn terrain(terrain: &Terrain, nodes: &[Bounds], structures: Option<&Surface>) -> Mesh {
    sample(terrain, nodes, structures, false)
}
// The Howling survey uses the native walk bounds directly, including their
// steep approaches. Keep the original survey precision and restrict the original
// sheet to its chart. Local wet ground and slide exclusions follow separately.
pub fn mountain(terrain: &Terrain, nodes: &[Bounds], bounds: [i32; 4]) -> Mesh {
    let mut m = sample(terrain, nodes, None, true);
    m.faces.retain(|f| {
        f.iter().all(|&i| {
            let [x, _, z] = m.vertices[i];
            x >= bounds[0] as f64
                && z >= bounds[1] as f64
                && x <= bounds[2] as f64
                && z <= bounds[3] as f64
        })
    });
    m
}
fn sample(
    terrain: &Terrain,
    nodes: &[Bounds],
    structures: Option<&Surface>,
    mountain: bool,
) -> Mesh {
    const SIDE: usize = 121;
    let Some(water) = (if mountain {
        Some(f64::NEG_INFINITY)
    } else {
        terrain.water
    }) else {
        return Mesh::default();
    };
    let mut surfaces = Vec::with_capacity(SIDE * SIDE);
    for i in 0..SIDE {
        for j in 0..SIDE {
            let x = terrain.x + 4.0 * i as f64;
            let z = terrain.z + 4.0 * j as f64;
            let ground = height_at(terrain, x, z);
            let mut points = Vec::new();
            if ground > water + 0.25 {
                points.push(ground);
            }
            if let Some(surface) = structures {
                points.extend(surface.heights(x, z).filter(|y| *y > water + 0.25));
            }
            surfaces.push(points);
        }
    }
    let mut cells: Vec<BTreeSet<[i64; 4]>> = vec![BTreeSet::new(); SIDE * SIDE];
    let first = |local: f64| (((local - 0.02) / 4.0).ceil() as usize).min(SIDE - 1);
    let last = |local: f64| (((local + 0.02) / 4.0).floor() as usize).min(SIDE - 1);
    for &[x0, y0, z0, x1, y1, z1] in nodes {
        let center = (y0 + y1) / 2.0;
        for i in first(x0 - terrain.x)..last(x1 - terrain.x) {
            for j in first(z0 - terrain.z)..last(z1 - terrain.z) {
                let at = i * SIDE + j;
                if structures.is_none() && !cells[at].is_empty() {
                    continue;
                }
                let choose = |index: usize| {
                    let mut best: f64 = 0.0;
                    let mut distance = f64::INFINITY;
                    for &y in &surfaces[index] {
                        let delta = (y - center).abs();
                        if y >= y0 - 1.0 && y <= y1 + 1.0 && delta < distance {
                            best = y;
                            distance = delta;
                        }
                    }
                    distance
                        .is_finite()
                        .then_some((best * 100000.0).round_ties_even() as i64)
                };
                if let (Some(a), Some(b), Some(c), Some(d)) = (
                    choose(at),
                    choose(at + SIDE),
                    choose(at + 1),
                    choose(at + SIDE + 1),
                ) {
                    cells[at].insert([a, b, c, d]);
                }
            }
        }
    }
    let mut mesh = Mesh::default();
    let mut indices = HashMap::new();
    for i in 0..SIDE - 1 {
        for j in 0..SIDE - 1 {
            for &[a, b, c, d] in &cells[i * SIDE + j] {
                let mut vertex = |x: usize, z: usize, y: i64| {
                    *indices.entry((x, z, y)).or_insert_with(|| {
                        mesh.vertices.push([
                            terrain.x + 4.0 * x as f64,
                            if mountain {
                                // The survey and exterior-fill mask were calibrated
                                // with twelve significant digits. At half-way values
                                // extra noise can change the mask's five-decimal key.
                                format!("{:.11e}", surfaces[x * SIDE + z][0])
                                    .parse()
                                    .unwrap()
                            } else {
                                y as f64 / 100000.0
                            },
                            terrain.z + 4.0 * z as f64,
                        ]);
                        mesh.vertices.len() - 1
                    })
                };
                if mountain || ((b - a) as f64).hypot((c - a) as f64) <= 260000.0 {
                    let tri = [vertex(i, j, a), vertex(i + 1, j, b), vertex(i, j + 1, c)];
                    mesh.faces.push(tri);
                }
                if mountain || ((d - c) as f64).hypot((d - b) as f64) <= 260000.0 {
                    let tri = [
                        vertex(i + 1, j, b),
                        vertex(i + 1, j + 1, d),
                        vertex(i, j + 1, c),
                    ];
                    mesh.faces.push(tri);
                }
            }
        }
    }
    mesh
}

pub fn write(mut output: impl Write, mesh: &Mesh) -> io::Result<()> {
    writeln!(output, "return {{vertices={{")?;
    for &[x, y, z] in &mesh.vertices {
        writeln!(output, "{{X={:?},Y={:?},Z={:?}}},", x, y, z)?;
    }
    writeln!(output, "}},triangles={{")?;
    for &[a, b, c] in &mesh.faces {
        writeln!(output, "{{{},{},{}}},", a + 1, b + 1, c + 1)?;
    }
    writeln!(output, "}}}}")
}
