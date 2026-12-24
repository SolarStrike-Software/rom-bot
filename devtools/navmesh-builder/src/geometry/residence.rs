use super::{closest, supports, Collision, FLOOR_TOLERANCE, GRADE};
use crate::{
    archive::{span, uint, Point, Result, World},
    mesh::{rounded, Mesh},
    models::{self, Fdb, Triangle},
    write_mesh,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub const ARCHIVE: &str = "wdb/house/house_player.wdb";

// The supported Steam DBs have a 140-byte header and fixed-width records.
// Some also have a trailing string pool, which isn't part of the row array.
fn records(data: &[u8], width: usize) -> Result<&[u8]> {
    if uint(data, 136)? != width {
        return Err("unexpected Residence table format".into());
    }
    span(data, 140, uint(data, 132)? * width)
}

fn field(data: &[u8]) -> Result<&str> {
    let end = data
        .iter()
        .position(|&b| b == 0)
        .ok_or("unterminated Residence field")?;
    Ok(std::str::from_utf8(&data[..end])?)
}

struct Layout {
    style: usize,
    key: usize,
    icon: String,
    model: String,
}

fn layouts(db: &Fdb) -> Result<Vec<Layout>> {
    let zones = db.get(b"data\\zoneobject.db")?;
    let zone = span(records(&zones, 7276)?, 400 * 7276, 7276)?;
    if uint(zone, 0)? != 750400
        || uint(zone, 264)? != 400
        || field(&zone[144..208])?
            .replace('\\', "/")
            .to_ascii_lowercase()
            != ARCHIVE
    {
        return Err("unexpected Residence zone archive".into());
    }
    let keys = db.get(b"data\\syskeyvalue.db")?;
    let mut values = BTreeMap::new();
    for row in records(&keys, 76)?.chunks_exact(76) {
        if row[8..].starts_with(b"HouseType_") {
            values.insert(field(&row[8..72])?, uint(row, 72)?);
        }
    }
    let images = db.get(b"data\\imageobject.db")?;
    let rows = records(&images, 3680)?;
    let mut layouts = Vec::new();
    for (name, &style) in &values {
        let Some(prefix) = name.strip_suffix("_Style") else {
            continue;
        };
        let key = *values
            .get(format!("{prefix}_KeyItem").as_str())
            .ok_or("missing house key")?;
        let image = rows
            .chunks_exact(3680)
            .find(|r| uint(r, 0).ok() == Some(style))
            .ok_or("missing house style")?;
        let icon = field(&image[148..276])?
            .rsplit(['\\', '/'])
            .next()
            .unwrap()
            .to_ascii_lowercase();
        let model = field(&image[276..404])?
            .replace('/', "\\")
            .to_ascii_lowercase();
        if !icon.starts_with("housetype_")
            || !icon.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || !model.starts_with("model\\element\\house_system\\building\\")
            || !model.ends_with(".ros")
        {
            return Err("invalid house style assets".into());
        }
        layouts.push(Layout {
            style,
            key,
            icon,
            model,
        });
    }
    if layouts.len() != 7 {
        return Err("incomplete Residence style table".into());
    }
    Ok(layouts)
}

// The WDB is an instance container. The game places the chosen building in
// house coordinates. Never turn the empty terrain underneath into a floor.
fn floor(triangles: Vec<Triangle>, bounds: [f64; 4]) -> Result<Mesh> {
    let mut scene = Collision::default();
    let mut cells = BTreeSet::new();
    const STEP: f64 = 2.0;
    for tri in triangles {
        if tri
            .iter()
            .flatten()
            .any(|v| !v.is_finite() || v.abs() > 2048.0)
        {
            return Err("invalid house model extent".into());
        }
        scene.insert(tri, bounds, true);
        if models::walkable(tri, GRADE) {
            let range = |axis: usize| {
                let grid = tri.map(|p| (p[axis] / STEP).floor() as i32);
                *grid.iter().min().unwrap()..=*grid.iter().max().unwrap()
            };
            for i in range(0) {
                for j in range(2) {
                    cells.insert((i, j));
                }
            }
        }
    }
    scene.prepare();
    let mut faces = Vec::new();
    for (i, j) in cells {
        let x = i as f64 * STEP;
        let z = j as f64 * STEP;
        let corners = [(x, z), (x + STEP, z), (x, z + STEP), (x + STEP, z + STEP)];
        let levels = corners.map(|(x, z)| {
            let mut h = scene.heights(x, z);
            h.sort_by(f64::total_cmp);
            h.dedup_by(|a, b| (*a - *b).abs() < FLOOR_TOLERANCE);
            h
        });
        for [a, b, c] in [[0, 2, 1], [1, 2, 3]] {
            for &y in &levels[a] {
                let (Some(v), Some(w)) = (closest(&levels[b], y), closest(&levels[c], y)) else {
                    continue;
                };
                let tri =
                    [(a, y), (b, v), (c, w)].map(|(n, h)| [corners[n].0, rounded(h), corners[n].1]);
                if !models::walkable(tri, GRADE) {
                    continue;
                }
                let midpoint = |a: Point, b: Point| std::array::from_fn(|k| (a[k] + b[k]) * 0.5);
                let center = std::array::from_fn(|k| (tri[0][k] + tri[1][k] + tri[2][k]) / 3.0);
                if supports(&scene, center)
                    && (0..3).all(|k| supports(&scene, midpoint(tri[k], tri[(k + 1) % 3])))
                    && scene.clear_square(x, z, STEP, tri)
                {
                    faces.push(tri);
                }
            }
        }
    }
    Ok(models::floor_mesh(faces.into_iter()))
}

pub fn build(output: &Path, world: &World, db: &Fdb, models: &Fdb) -> Result<usize> {
    let bounds = world.tile_extent()?;
    let mut manifest = String::from("return {\n");
    let mut total = 0;
    fs::create_dir_all(output)?;
    for Layout {
        style,
        key,
        icon,
        model,
    } in layouts(db)?
    {
        let (mut parts, incomplete) = models.collision_asset(model.as_bytes(), false);
        if incomplete {
            return Err(format!("incomplete house model {model}").into());
        }
        let source = if parts.is_empty() {
            // Two styles ship only render meshes. Keep the same wall and
            // headroom tests, and exclude visual effects and roof surfaces.
            parts = models
                .rendered(model.as_bytes(), models::UNIT)?
                .into_iter()
                .flatten()
                .collect();
            "render"
        } else {
            "collision"
        };
        let mesh = floor(parts, bounds)?;
        if mesh.faces.is_empty() {
            return Err(format!("house style {style} has no usable floor").into());
        }
        write_mesh(&output.join(format!("{style}.lua")), &mesh)?;
        total += mesh.faces.len();
        manifest.push_str(&format!(
            "\t[{style}]={{key={key},icon=\"{icon}\",source=\"{source}\",faces={}}},\n",
            mesh.faces.len()
        ));
    }
    manifest.push_str("}\n");
    fs::write(output.join("layouts.lua"), manifest)?;
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_instance_does_not_create_ground() {
        assert!(floor(vec![], [-100.0, -100.0, 100.0, 100.0])
            .unwrap()
            .faces
            .is_empty());
        assert!(records(&[0; 140], 76).is_err());
        assert!(field(b"unterminated").is_err());
    }

    #[test]
    fn partition_blocks_only_the_lower_storey() {
        let mut building = Vec::new();
        for y in [0.0, 16.0] {
            building.push([[0.0, y, 0.0], [0.0, y, 20.0], [20.0, y, 0.0]]);
            building.push([[20.0, y, 0.0], [0.0, y, 20.0], [20.0, y, 20.0]]);
        }
        building.push([[10.0, 0.0, 0.0], [10.0, 12.0, 0.0], [10.0, 12.0, 20.0]]);
        building.push([[10.0, 0.0, 0.0], [10.0, 12.0, 20.0], [10.0, 0.0, 20.0]]);
        let mesh = floor(building, [0.0, 0.0, 20.0, 20.0]).unwrap();
        let mut lower = 0;
        let mut upper = 0;
        for f in mesh.faces {
            let tri = f.map(|i| mesh.vertices[i]);
            assert!(tri.iter().all(|p| p[1] == tri[0][1]));
            if tri[0][1] == 0.0 {
                assert!(tri.iter().all(|p| p[0] <= 8.0) || tri.iter().all(|p| p[0] >= 12.0));
                lower += 1;
            } else {
                upper += 1;
            }
        }
        assert_eq!((lower, upper), (160, 200));
    }
}
