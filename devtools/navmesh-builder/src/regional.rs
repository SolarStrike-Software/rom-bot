use crate::{
    archive::{Result, World},
    bridge::Drawbridge,
    geometry::Geometry,
    mesh,
    models::Surface,
    simplify, tiled, write_mesh,
};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
};

#[path = "geometry/protected.rs"]
mod protected_fill;
const TRANSFERS: &str = include_str!("../data/transfers.txt");

pub fn write_atlas(
    output: &Path,
    world: &World,
    city: &Surface,
    obstacles: &crate::obstacles::Obstacles,
    simplify_ground: bool,
    mut geometry: Option<&mut Geometry>,
    drawbridge: &mut Drawbridge,
) -> Result<()> {
    let atlas = output.join("world");
    fs::create_dir_all(atlas.join("tiles"))?;
    fs::create_dir_all(atlas.join("areas"))?;
    fs::write(
        output.join("catalog.lua"),
        include_str!("../data/catalog.lua"),
    )?;
    let protected: HashSet<_> = TRANSFERS.split('"').skip(1).step_by(2).collect();
    let bounds = |id| crate::all_maps::geometry_source(id).map(|(_, b)| b);
    let charts = [bounds(1)?, bounds(2)?, bounds(10000)?];
    let mut remap = BTreeMap::new();
    let mut borders = BTreeMap::new();
    let mut before_pool = BTreeMap::new();
    for key in world.keys() {
        let (x, z) = tiled::origin(key);
        if !charts.iter().any(|&bounds| tiled::meets(x, z, bounds)) {
            continue;
        }
        let Some(nodes) = world.nodes(key)? else {
            continue;
        };
        let terrain = world.terrain(key)?;
        if (terrain.x, terrain.z) != (x as f64, z as f64) {
            return Err("unexpected world terrain origin".into());
        }
        let structures = city.has_tile(terrain.x, terrain.z).then_some(city);
        let mountain = tiled::meets(x, z, charts[0]);
        let mesh = if mountain {
            mesh::mountain(&terrain, &nodes, charts[0])
        } else {
            mesh::Mesh::default()
        };
        let mountain = !mesh.faces.is_empty();
        let transfer = protected.contains(tiled::name(key).as_str());
        let clear = !mountain && !transfer && structures.is_none() && key != (94, 92);
        // At the Silverspring wooden bridge the measured deck connects the banks.
        let mut mesh = if mountain {
            mesh
        } else if tiled::meets(x, z, charts[1]) || tiled::meets(x, z, charts[2]) {
            mesh::terrain(
                &terrain,
                &nodes,
                if key == (97, 96) { None } else { structures },
            )
        } else {
            continue;
        };
        if mesh.faces.is_empty() {
            continue;
        }
        if matches!(key, (87..=89, 75..=76)) {
            before_pool.insert(key, tiled::regional_border(&mesh, (x, z)));
        }
        obstacles.apply(&terrain, key, &mut mesh, mountain)?;
        if mesh.faces.is_empty() {
            continue;
        }
        let existing = mesh.faces.len();
        let border = tiled::regional_border(&mesh, (x, z));
        if let Some(g) = geometry.as_deref_mut() {
            let areas = protected_fill::transfer_areas(key);
            if g.intersects(key) && (!transfer || areas.is_some()) {
                if clear {
                    g.augment(world, key, key, &mut mesh);
                } else {
                    let native = mesh::terrain(&terrain, &nodes, structures);
                    if !native.faces.is_empty() {
                        let mask = protected_fill::FillMask::new(
                            x,
                            z,
                            &mesh,
                            &native,
                            areas.unwrap_or_default(),
                        );
                        // Render-only fences can sit entirely in a gap in the
                        // native graph, leaving no removed face for the mask.
                        let clear_of_fences = obstacles.fence_guard(key);
                        g.augment_guarded(
                            world,
                            key,
                            key,
                            &mut mesh,
                            Some(&|t| mask.allows(t) && (!mountain || clear_of_fences(t))),
                        );
                    }
                }
            }
        }
        let mut original = existing;
        if simplify_ground && clear && existing == mesh.faces.len() {
            if let Some(reduced) = simplify::open_ground(&mesh, x, z) {
                let map = tiled::seam_remap(&mesh, &reduced, key)?;
                for (a, b) in map {
                    remap.insert((key, a), b);
                }
                mesh = reduced;
                original = mesh.faces.len();
            }
        }
        if let Some(g) = geometry.as_deref_mut() {
            g.observe(key, &mesh, original, true);
        }
        drawbridge.observe(key, &mesh);
        if mesh.faces.len() != original {
            let roots = tiled::topology(&mesh).0;
            for &(root, _) in border.values().flatten() {
                remap.insert((key, root), roots[root]);
            }
        }
        borders.insert(key, border);
        write_mesh(
            &atlas.join(format!("tiles/{}.lua", tiled::name(key))),
            &mesh,
        )?;
    }
    let mut rows = String::from("return {tiles={\n");
    use std::fmt::Write;
    for &key in borders.keys() {
        writeln!(rows, "[\"{}\"]=true,", tiled::name(key))?;
    }
    rows.push_str("},seams={\n");
    let mut seams = 0;
    for (&a, left) in &borders {
        for b in [(a.0 + 1, a.1), (a.0, a.1 + 1)] {
            let Some(right) = borders.get(&b) else {
                continue;
            };
            // Closing a crossing at the swimming pool must not silently relocate it
            // to another bank when the water splits a component.
            let prior = if before_pool.contains_key(&a) || before_pool.contains_key(&b) {
                Some(tiled::matching_edges(
                    before_pool.get(&a).unwrap_or(left),
                    before_pool.get(&b).unwrap_or(right),
                ))
            } else {
                None
            };
            for (ra, rb, edge @ [axis, line, lo, hi]) in tiled::matching_edges(left, right) {
                if prior
                    .as_ref()
                    .is_some_and(|p| !p.iter().any(|&(_, _, e)| e == edge))
                {
                    continue;
                }
                // Choose the original spans before remapping. An expansion can connect
                // old components without invalidating either of their crossings.
                let ra = *remap.get(&(a, ra)).unwrap_or(&ra);
                let rb = *remap.get(&(b, rb)).unwrap_or(&rb);
                if lo >= hi {
                    return Err("collapsed world seam".into());
                }
                writeln!(
                    rows,
                    "{{\"{}/{ra}\",\"{}/{rb}\",{{{axis},{line},{},{}}}}},",
                    tiled::name(a),
                    tiled::name(b),
                    lo as f64 / 2.0,
                    hi as f64 / 2.0
                )?;
                seams += 1;
            }
        }
    }
    eprintln!("Built {} world tiles with {seams} seams", borders.len());
    if borders.len() != 1204 || seams != 3990 {
        return Err("unexpected regional coverage".into());
    }
    rows.push_str("},");
    rows.push_str(TRANSFERS);
    fs::write(atlas.join("manifest.lua"), rows)?;
    Ok(())
}
pub fn manifest_parts(manifest: &str) -> Result<(&str, &str, &str)> {
    let (tiles, rest) = manifest
        .split_once("},seams={")
        .ok_or("atlas manifest missing seams")?;
    let (seams, transfers) = rest
        .split_once("\n},")
        .ok_or("atlas manifest missing transfers")?;
    Ok((tiles, seams, transfers))
}

pub fn verify_links(output: &Path) -> Result<()> {
    let atlas = output.join("world");
    for (dir, file) in [(output, "catalog.lua"), (atlas.as_path(), "manifest.lua")] {
        let text = fs::read_to_string(dir.join(file))?;
        for name in text.split('"').skip(1).step_by(2) {
            if name.ends_with(".lua") && !dir.join(name).is_file() {
                return Err(format!("missing navigation file {name}").into());
            }
        }
    }
    Ok(())
}
