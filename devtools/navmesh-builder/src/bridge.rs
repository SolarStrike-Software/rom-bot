use crate::{
    archive::{Key, Point, Result},
    mesh::Mesh,
    models::{self, Fdb, Transform},
    tiled, write_mesh,
};
use std::{collections::BTreeMap, fs, path::Path};

const AREA: &str = "silverspring-north-drawbridge";
const BANKS: [(Key, Point); 2] = [
    ((103, 109), [10.0, 0.0, -52.0]),
    ((103, 110), [4.0, 0.0, 50.0]),
];
const CONTACT_TOLERANCE: f64 = 0.02;

pub struct Drawbridge {
    floor: Mesh,
    roots: Vec<usize>,
    banks: [Point; 2],
    contacts: [BTreeMap<usize, [Point; 2]>; 2],
}

impl Drawbridge {
    pub fn load(fdb: &Fdb, placements: &[(Vec<u8>, Transform)]) -> Result<Self> {
        // The pinned client placement uses the conjugate rotation on this crossing.
        let (floor, placement) = models::rotated_scenery_floor(
            fdb,
            placements,
            "drawbridge",
            [3500.0, 6650.0, 3700.0, 6860.0],
        )?;
        let roots = tiled::topology(&floor).0;
        Ok(Self {
            floor,
            roots,
            banks: BANKS.map(|(_, point)| models::transform(point, placement)),
            contacts: Default::default(),
        })
    }

    pub fn observe(&mut self, key: Key, ground: &Mesh) {
        let Some(index) = BANKS.iter().position(|(tile, _)| *tile == key) else {
            return;
        };
        let probe = self.banks[index];
        let [x, _, z] = probe;
        let heights = |mesh: &Mesh, face: [usize; 3]| {
            models::floor_height(face.map(|v| mesh.vertices[v]), probe)
        };
        let ground: Vec<_> = ground
            .faces
            .iter()
            .filter_map(|&face| heights(ground, face))
            .collect();
        let contacts = &mut self.contacts[index];
        contacts.clear();
        for (&face, &root) in self.floor.faces.iter().zip(&self.roots) {
            let Some(deck) = heights(&self.floor, face) else {
                continue;
            };
            for &bank in &ground {
                let gap = (bank - deck).abs();
                if gap <= CONTACT_TOLERANCE {
                    let current = contacts.entry(root).or_insert([[x, bank, z], [x, deck, z]]);
                    if gap < (current[0][1] - current[1][1]).abs() {
                        *current = [[x, bank, z], [x, deck, z]];
                    }
                }
            }
        }
    }

    pub fn write(self, atlas: &Path) -> Result<()> {
        let mut common = self.contacts[0]
            .keys()
            .filter(|root| self.contacts[1].contains_key(root));
        let Some(&root) = common.next() else {
            return Err(
                "no connected Silverspring drawbridge deck touches both baked banks".into(),
            );
        };
        if common.next().is_some() {
            return Err("multiple Silverspring drawbridge decks touch both baked banks".into());
        }
        let mut deck = Mesh::default();
        let mut vertices = BTreeMap::new();
        for (face, component) in self.floor.faces.into_iter().zip(self.roots) {
            if component == root {
                deck.faces.push(face);
                vertices.extend(face.map(|index| (index, 0)));
            }
        }
        for (index, new) in vertices.iter_mut() {
            *new = deck.vertices.len();
            deck.vertices.push(self.floor.vertices[*index]);
        }
        for face in &mut deck.faces {
            *face = face.map(|index| vertices[&index]);
        }

        let tiles = BANKS.map(|(key, _)| tiled::name(key));
        let landings: [_; 2] = std::array::from_fn(|i| {
            let [entry, exit] = self.contacts[i][&root].map(lua_point);
            format!("{{tile=\"{}\",entry={entry},exit={exit}}}", tiles[i])
        });
        let [south, north] = tiles;
        let mesh_path = format!("areas/{AREA}.lua");
        let path = atlas.join("manifest.lua");
        let manifest = fs::read_to_string(&path)?;
        let prefix = manifest
            .trim_end()
            .strip_suffix("}}")
            .ok_or("invalid shared world manifest ending")?;
        let (_, areas) = prefix
            .split_once(",areas={")
            .ok_or("missing areas in the shared world manifest")?;
        if areas.contains(&format!("[\"{AREA}\"]")) {
            return Err(
                "Silverspring drawbridge already exists in the shared world manifest".into(),
            );
        }
        let separator = if areas.is_empty() { "" } else { "," };
        let landings = landings.join(",");
        let manifest = format!(
            "{prefix}{separator}[\"{AREA}\"]={{tile=\"{south}\",worldTiles={{[\"{south}\"]=true,[\"{north}\"]=true}},mesh=\"{mesh_path}\",landings={{{landings}}}}}}}}}\n"
        );
        write_mesh(&atlas.join(mesh_path), &deck)?;
        fs::write(path, manifest)?;
        eprintln!(
            "Silverspring drawbridge: {} deck faces with both bank contacts",
            deck.faces.len()
        );
        Ok(())
    }
}

fn lua_point([x, y, z]: Point) -> String {
    format!("{{X={x:?},Y={y:?},Z={z:?}}}")
}

#[cfg(test)]
#[test]
fn deck_contact_requires_matching_height_on_the_same_component() {
    let triangle = |x, y| [[x, y, 0.0], [x + 1.0, y, 0.0], [x, y, 1.0]];
    let floor = Mesh {
        vertices: [triangle(0.0, 1.0), triangle(2.0, 1.0)].concat(),
        faces: vec![[0, 1, 2], [3, 4, 5]],
    };
    let mut bridge = Drawbridge {
        roots: tiled::topology(&floor).0,
        floor,
        banks: [[0.25, 1.0, 0.25], [2.25, 1.0, 0.25]],
        contacts: Default::default(),
    };
    for (bank, x, ground_y) in [(0, 0.0, 1.009), (1, 2.0, 1.021), (1, 2.0, 1.01)] {
        bridge.observe(
            BANKS[bank].0,
            &Mesh {
                vertices: triangle(x, ground_y).into(),
                faces: vec![[0, 1, 2]],
            },
        );
        assert_eq!(bridge.contacts[bank].len(), usize::from(ground_y < 1.02));
    }
    let err = bridge.write(Path::new("")).unwrap_err().to_string();
    assert!(err.contains("no connected Silverspring drawbridge deck"));
}
