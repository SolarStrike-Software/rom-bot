//! Measured dry routes in places where the native ground graph has gaps.
use crate::{
    archive::{Point, Result},
    mesh::Mesh,
    models, write_mesh,
};
use std::{fmt::Write, fs, path::Path};
pub fn sides(path: &[Point], i: usize, left: f64, right: f64) -> Result<[Point; 2]> {
    let a = path[i.saturating_sub(1)];
    let b = path[(i + 1).min(path.len() - 1)];
    let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
    let len = dx.hypot(dz);
    if len == 0.0 {
        return Err("zero-length surveyed segment".into());
    }
    let [x, y, z] = path[i];
    Ok([left, -right].map(|w| [x - dz * w / len, y, z + dx * w / len]))
}

pub fn build(folder: &Path) -> Result<()> {
    for section in include_str!("../data/walks.txt").split('@').skip(1) {
        let mut lines = section.lines();
        let (name, width) = lines
            .next()
            .ok_or("empty survey")?
            .split_once(' ')
            .ok_or("missing width")?;
        let width: f64 = width.parse()?;
        let mut instructions = Vec::new();
        let mut path = Vec::new();
        for line in lines.filter(|l| !l.is_empty()) {
            let mut fields = line.split_whitespace();
            let mut number = || -> Result<f64> {
                Ok(fields.next().ok_or("missing station coordinate")?.parse()?)
            };
            let p = [number()?, number()?, number()?];
            let gait = fields.next().ok_or("missing station gait")?;
            // Continuous stair flights use intermediate foot samples for the floor
            // without directing the player to stop on individual steps.
            path.push(p);
            if gait == "sample" {
                continue;
            }
            let mut steps = String::new();

            if gait != "auto" {
                let walking = match gait.trim_end_matches("-through") {
                    "walk" => true,
                    "run" => false,
                    _ => return Err("unknown gait".into()),
                };
                write!(steps, ",walking={walking}")?;
                if gait.ends_with("-through") {
                    steps.push_str(",continuous=true");
                }
                if let Some(range) = fields.next() {
                    write!(steps, ",arrivalRange={}", range.parse::<f64>()?)?;
                }
            }
            instructions.push((path.len() - 1, steps));
        }

        let (file, route, mesh) = if name == "waterfall-approach-upper-bend" {
            let shelf = shelf(path[0]);
            validate(&shelf)?;
            write_mesh(&folder.join("waterfall-handoff.lua"), &shelf)?;
            (
                name.to_string(),
                "waterfall-centerline-crest-settled".to_owned(),
                waterfall(&path, &shelf)?,
            )
        } else {
            let file = if name.ends_with("-extended") {
                name.to_string()
            } else {
                format!("{name}-approach")
            };
            let mut pairs = Vec::new();
            for i in 0..path.len() {
                let pair = match name {
                    "moongorge-extended" if i < 60 => {
                        // The surveyed descent is narrower than the mine beyond it.
                        let (left, right) = match i {
                            0 => (0.58192, 0.55),
                            9 => (0.87134, 0.55),
                            12 => (0.55, 0.93745),
                            56 => (0.67063, 0.55),
                            _ => (0.55, 0.55),
                        };
                        sides(&path[..60], i, left, right)?
                    }
                    "dead-tree-extended" => {
                        // Follow the measured walking line through the widened turn.
                        let mut side = sides(&path, i, width, width)?;
                        if (31..41).contains(&i) {
                            side[0][2] -= 1.2;
                        }
                        side
                    }
                    _ => sides(&path, i, width, width)?,
                };
                pairs.push(pair);
            }
            (file, format!("{name}-stations"), strip(pairs))
        };
        validate(&mesh).map_err(|e| format!("{name}: {e}"))?;
        let mut steps = String::from("return {\n");
        for (i, flags) in instructions {
            let [x, mut y, z] = path[i];
            if name == "dead-tree-extended" && (31..41).contains(&i) {
                y = mesh
                    .faces
                    .iter()
                    .find_map(|f| models::floor_height(f.map(|k| mesh.vertices[k]), path[i]))
                    .ok_or("dead tree station off the surveyed path")?;
            }
            writeln!(steps, "{{X={x},Y={y},Z={z}{flags}}},")?;
        }
        steps.push_str("}\n");
        fs::write(folder.join(format!("{route}.lua")), steps)?;
        write_mesh(&folder.join(format!("{file}.lua")), &mesh)?;
    }
    Ok(())
}
fn validate(mesh: &Mesh) -> Result<()> {
    if mesh.faces.is_empty() {
        return Err("empty survey".into());
    }
    let roots = crate::tiled::topology(mesh).0;
    if roots.iter().any(|&root| root != roots[0]) {
        return Err("disconnected survey strip".into());
    }
    for (i, &face) in mesh.faces.iter().enumerate() {
        let [a, b, c] = face.map(|k| mesh.vertices[k]);
        if models::cross(a, b, c) <= 1e-7 {
            return Err(format!("folded survey at face {i}").into());
        }
    }
    Ok(())
}
fn strip(pairs: Vec<[Point; 2]>) -> Mesh {
    let mut mesh = Mesh::default();
    for pair in pairs {
        let c = mesh.vertices.len();
        mesh.vertices.extend(pair);
        if c > 0 {
            mesh.faces.extend([[c - 2, c - 1, c], [c - 1, c + 1, c]]);
        }
    }
    mesh
}

// The handoff follows two surveyed legs with a constant southern clearance.
// Widen the north shoulder gradually to the measured dry stopping area.
fn shelf(turn: Point) -> Mesh {
    let start = [1041.616821, -66.9804668757549, -5134.453125];
    let end = [1052.396851, -66.560654, -5142.100586];
    let (dx, dz) = (turn[0] - start[0], turn[2] - start[2]);
    let len = dx.hypot(dz);
    let mut pairs = Vec::new();
    for i in 0..=28 {
        let (a, b, k) = if i <= 14 {
            (start, turn, i)
        } else {
            (turn, end, i - 14)
        };
        let [x, y, z] = std::array::from_fn(|j| a[j] + (b[j] - a[j]) * k as f64 / 14.0);
        let width = match i {
            0 | 1 => 0.7,
            2 => 1.50493,
            3..=9 => 2.14839 + 0.301612 * (i - 3) as f64,
            10..=14 => 4.25759 + 0.003644 * (i - 10) as f64,
            _ => 4.27217 + 0.05165 * (i - 14) as f64,
        };
        pairs.push([width, -1.35].map(|w| [x - dz * w / len, y, z + dx * w / len]));
    }
    strip(pairs)
}
fn waterfall(path: &[Point], shelf: &Mesh) -> Result<Mesh> {
    let mut pairs = Vec::new();
    let route = &path[1..];
    for (i, &[x, y, z]) in route.iter().enumerate() {
        // Offset adjacent segments at a constant clearance, capping the miter at
        // hairpins. Dry lateral traversals establish the wider bank and its slope.
        let normal = |a: Point, b: Point| {
            let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
            let length = dx.hypot(dz);
            [-dz / length, dx / length]
        };
        let [nx, nz] = normal(route[i.max(1) - 1], route[i.max(1)]);
        let j = (i + 1).min(route.len() - 1);
        let [mx, mz] = normal(route[j - 1], route[j]);
        let (u, v) = (nx + mx, nz + mz);
        let len = u.hypot(v);
        let w = (0.7 / len).min(0.7);
        // At a width transition follow the dry leg on the narrow side.
        let align = |a: f64, b: f64, width: f64| (a * width, 0.0, b * width);
        let (dx, dy, dz) = match i {
            5 => align(mx, mz, 0.35),
            1 => (-1.097, -0.2375, 4.2335),
            2 => (-3.7585, 0.438, 0.5595),
            3 => (-2.053, 0.837, 2.662),
            4 => (-1.25547, 0.04732, 3.11883),
            16 => (-0.5348, 0.1665, 0.0227),
            17 => (-0.5876, 0.6091, -0.0401),
            18 => (-0.7823, 0.6501, 0.0957),
            53 | 80..=85 => {
                let p = sides(route, i, if i == 53 { 0.55 } else { 0.65 }, 0.0)?[0];
                (p[0] - x, 0.0, p[2] - z)
            }
            _ => (u * w / len, 0.0, v * w / len),
        };
        pairs.push([[x + dx, y + dy, z + dz], [x - dx, y - dy, z - dz]]);
    }
    let mut mesh = strip(pairs);
    let mut ring = Vec::new();
    // Project the dry turning apron onto the shelf, joining the two strips.
    for (x, z) in [
        (1043.65, -5136.72),
        (1048.95, -5139.3),
        (1050.75, -5139.03),
        (1050.75, -5137.95),
        (1044.25, -5135.98),
        (1043.7, -5136.05),
    ] {
        let y = shelf
            .faces
            .iter()
            .find_map(|f| models::floor_height(f.map(|i| shelf.vertices[i]), [x, 0.0, z]))
            .ok_or("turn outside dry landing")?;
        if ring.len() == 4 {
            ring.extend([1, 0]);
        }
        ring.push(mesh.vertices.len());
        mesh.vertices.push([x, y, z]);
    }
    let c = mesh.vertices.len();
    mesh.vertices.push(path[0]);
    for i in 0..ring.len() {
        mesh.faces.push([c, ring[i], ring[(i + 1) % ring.len()]]);
    }
    Ok(mesh)
}

#[cfg(test)]
#[test]
fn survey_strips_face_up_and_match_the_manifest() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("rombot-surveys-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let result = (|| -> Result<()> {
        build(&dir)?;
        let manifest = include_str!("../data/transfers.txt");
        for entry in fs::read_dir(&dir)? {
            let name = entry?.file_name();
            assert!(manifest.contains(name.to_str().unwrap()));
        }
        assert_eq!(fs::read_dir(&dir)?.count(), 45);
        Ok(())
    })();
    fs::remove_dir_all(&dir)?;
    result
}
