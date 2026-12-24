use flate2::{Decompress, FlushDecompress, Status};
use memmap2::Mmap;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, path::Path};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub type Point = [f64; 3];
pub type Bounds = [f64; 6];
pub type Key = (u16, u16);
type Records = BTreeMap<u32, (usize, usize)>;

#[derive(Debug)]
pub struct UnsupportedGraph;

impl std::fmt::Display for UnsupportedGraph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("unsupported native graph format")
    }
}

impl std::error::Error for UnsupportedGraph {}

const WDB: &[u8] = b"\xb4\xb9\x9c\x31\x00\x46\xb9\x4c\x22\x20\x6d\xa3\x1d\xdf\x59\xd0";
const CHUNK: &[u8] = b"\x8e\x10\x98\xb9\xe0\x43\x26\x64\x8c\xa6\x2a\x9c\x03\xef\x9a\x5b";
const GRAPH: &[u8] = b"\x58\xf3\x27\xb5\x57\x41\x53\x5d\x42\xcd\xb3\xae\xcc\x76\x20\x21";
const WATER_LAYER: &[u8] =
    b"\xac\x53\x1f\x9e\x67\x46\x41\xd1\x10\x32\xc4\x87\x5f\xb8\xed\x4c\x03\x00\x00\x00";
const WATER_FRAME: &[u8] =
    b"\xf4\x51\xaf\xd3\x36\x44\x58\x40\xa3\xb5\x6d\x83\x66\xcc\x24\xa5\x02\x00\x00\x00";

pub fn open(path: &Path, fingerprint: Option<&str>) -> Result<Mmap> {
    open_supported(path, fingerprint.as_slice())
}

pub fn open_supported(path: &Path, fingerprints: &[&str]) -> Result<Mmap> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // Game archives are read-only inputs. Do not update the installation during a build.
    let map = unsafe { Mmap::map(&file)? };
    if !fingerprints.is_empty() {
        let actual = format!("{:x}", Sha256::digest(&map[..]));
        if !fingerprints.contains(&actual.as_str()) {
            let expected = fingerprints.join(" or ");
            return Err(format!(
                "{} is unsupported (SHA-256 {actual}; expected {expected}). Check the game folder and update the game and builder to compatible versions.",
                path.display()
            )
            .into());
        }
    }
    Ok(map)
}

#[test]
fn supported_archives_require_an_exact_match() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let hash = format!("{:x}", Sha256::digest(std::fs::read(&file).unwrap()));
    assert!(open_supported(&file, &["other", &hash]).is_ok());
    assert!(open_supported(&file, &[&hash, "other"]).is_ok());
    assert!(open_supported(&file, &["other", &hash[..63]]).is_err());
    assert!(open(&file, Some("other")).is_err());
}

pub fn span(data: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    data.get(at..at.checked_add(len).ok_or("record length overflow")?)
        .ok_or_else(|| "truncated archive record".into())
}

pub fn u32_at(b: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(span(b, at, 4)?.try_into()?))
}

pub fn uint(b: &[u8], at: usize) -> Result<usize> {
    Ok(u32_at(b, at)? as usize)
}

pub fn floats<const N: usize>(b: &[u8], at: usize) -> Result<[f64; N]> {
    let mut values = [0.0; N];
    for (i, value) in values.iter_mut().enumerate() {
        *value = f32::from_bits(u32_at(b, at + i * 4)?) as f64;
        if !value.is_finite() {
            return Err("non-finite archive coordinate".into());
        }
    }
    Ok(values)
}

pub fn find(data: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > data.len() {
        return None;
    }
    data[..=data.len() - needle.len()]
        .iter()
        .enumerate()
        .find_map(|(n, b)| (*b == needle[0] && data[n..].starts_with(needle)).then_some(n))
}

pub fn table(data: &[u8], name: &[u8], width: usize) -> Result<(usize, usize)> {
    if !data.starts_with(WDB) {
        return Err("invalid WDB signature".into());
    }
    let count = uint(data, 20)?;
    if count > uint(data, 24)? {
        return Err("invalid WDB directory count".into());
    }
    for i in 0..count {
        let at = 28 + i * 272;
        let label = span(data, at, 256)?;
        if label.split(|&n| n == 0).next() != Some(name) {
            continue;
        }
        let start = uint(data, at + 260)?;
        let rows = uint(data, at + 264)?;
        let slots = uint(data, at + 268)?;
        if uint(data, at + 256)? != width || rows > slots {
            return Err("invalid WDB table".into());
        }
        span(data, start, slots * (width + 12))?;
        return Ok((start, rows));
    }
    Err(format!("missing WDB table {}", String::from_utf8_lossy(name)).into())
}

fn records(data: &[u8], name: &[u8]) -> Result<Records> {
    let (at, rows) = table(data, name, 4)?;
    let mut records = BTreeMap::new();
    for row in span(data, at, 16 * rows)?.chunks_exact(16) {
        let key = u32_at(row, 0)?;
        let offset = uint(row, 4)?;
        let size = uint(row, 8)?;
        span(data, offset, size)?;
        if size == 0 || records.insert(key, (offset, size)).is_some() {
            return Err("empty or duplicate WDB record".into());
        }
    }
    Ok(records)
}

pub fn inflate(bytes: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut decoder = Decompress::new(true);
    let mut decoded = Vec::with_capacity(limit + 1);
    let status = decoder.decompress_vec(bytes, &mut decoded, FlushDecompress::Sync)?;
    if decoder.total_in() != bytes.len() as u64
        || decoded.len() > limit
        || (status != Status::StreamEnd && !bytes.ends_with(b"\x00\x00\xff\xff"))
    {
        return Err("invalid or oversized zlib record".into());
    }
    Ok(decoded)
}

pub struct Terrain {
    pub x: f64,
    pub z: f64,
    pub height: Vec<f64>,
    pub water: Option<f64>,
    pub water_layers: Vec<WaterGrid>,
}

pub struct WaterGrid {
    step: f64,
    side: usize,
    base: f64,
    scale: f64,
    samples: Vec<u16>,
}

impl Terrain {
    pub fn height_range(&self) -> (f64, f64) {
        self.height
            .iter()
            .copied()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), y| {
                (min.min(y), max.max(y))
            })
    }

    // Use the highest decoded water sample in every grid square touched by
    // this footprint. Presence masks are unknown, so the upper bound is dry-safe.
    pub fn water_over(&self, x: f64, z: f64, end_x: f64, end_z: f64) -> f64 {
        let mut height = f64::NEG_INFINITY;
        for layer in &self.water_layers {
            let first = |p: f64| (p / layer.step + 1.0).floor() as usize;
            let last = |p: f64| ((p / layer.step + 1.0).ceil() as usize).min(layer.side - 1);
            let mut highest = 0;
            for row in first(z - self.z)..=last(end_z - self.z) {
                for col in first(x - self.x)..=last(end_x - self.x) {
                    highest = highest.max(layer.samples[row * layer.side + col]);
                }
            }
            height = height.max(layer.base + f64::from(highest) * layer.scale);
        }
        height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn water_bound_uses_samples_near_the_face() {
        let samples = (0..25)
            .map(|i| if i % 5 >= 3 { u16::MAX } else { 0 })
            .collect();
        let tile = Terrain {
            x: 0.0,
            z: 0.0,
            height: Vec::new(),
            water: Some(0.0),
            water_layers: vec![WaterGrid {
                step: 240.0,
                side: 5,
                base: -10.0,
                scale: 10.0 / f64::from(u16::MAX),
                samples,
            }],
        };
        assert_eq!(tile.water_over(40.0, 40.0, 44.0, 44.0), -10.0);
        assert_eq!(tile.water_over(300.0, 40.0, 304.0, 44.0), 0.0);
    }
}

pub struct World<'a> {
    pub data: &'a [u8],
    chunks: Records,
    graphs: Records,
    water: Vec<&'a [u8]>,
}

impl<'a> World<'a> {
    pub fn new(data: &'a [u8], need_graphs: bool) -> Result<Self> {
        let (at, count) = table(data, b"water_descriptor", 16)?;
        Ok(Self {
            data,
            chunks: records(data, b"chunks")?,
            graphs: if need_graphs {
                records(data, b"pathds_graphs")?
            } else {
                BTreeMap::new()
            },
            water: span(data, at, count * 28)?
                .chunks_exact(28)
                .map(|row| &row[..16])
                .collect(),
        })
    }

    pub fn keys(&self) -> impl Iterator<Item = Key> + '_ {
        self.chunks
            .keys()
            .map(|key| ((key >> 16) as u16, *key as u16))
    }

    pub fn tile_extent(&self) -> Result<[f64; 4]> {
        let keys: Vec<_> = self.keys().collect();
        let mut extent = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for axis in [0, 1] {
            let value = |&(x, z): &Key| if axis == 0 { x } else { z };
            for key in [
                keys.iter().min_by_key(|&key| value(key)),
                keys.iter().max_by_key(|&key| value(key)),
            ] {
                let tile = self.terrain(*key.ok_or("world archive has no terrain chunks")?)?;
                extent[0] = extent[0].min(tile.x);
                extent[1] = extent[1].min(tile.z);
                extent[2] = extent[2].max(tile.x + 480.0);
                extent[3] = extent[3].max(tile.z + 480.0);
            }
        }
        Ok(extent)
    }

    pub fn terrain(&self, key: Key) -> Result<Terrain> {
        let (start, len) = *self
            .chunks
            .get(&((u32::from(key.0) << 16) | u32::from(key.1)))
            .ok_or("missing terrain tile")?;
        let data = inflate(span(self.data, start, len)?, 4 * 1024 * 1024)?;
        if !data.starts_with(CHUNK) || u32_at(&data, 20)? != 64 || floats::<1>(&data, 24)?[0] != 7.5
        {
            return Err("unsupported terrain header".into());
        }
        let [min_x, min_y, min_z, max_x, max_y, max_z, x, z] = floats(&data, 32)?;
        if (min_x, min_z, max_x, max_z) != (x, z, x + 480.0, z + 480.0) {
            return Err("invalid terrain bounds".into());
        }
        let mut height = Vec::with_capacity(4225);
        for i in 0..4225 {
            let y = floats::<1>(&data, 64 + i * 4)?[0];
            if y < min_y - 0.01 || y > max_y + 0.01 {
                return Err("terrain height outside bounds".into());
            }
            height.push(y);
        }
        let mut ceiling = f64::NEG_INFINITY;
        let mut water_layers = Vec::new();
        for guid in &self.water {
            let mut offset = 0;
            while let Some(position) = find(&data[offset..], guid) {
                let at = offset + position;
                let layer = if let Some(start) = at.checked_sub(WATER_LAYER.len()) {
                    data[start..].starts_with(WATER_LAYER)
                        && data
                            .get(at + 16..)
                            .is_some_and(|tail| tail.starts_with(WATER_FRAME))
                } else {
                    false
                };
                if !layer {
                    return Ok(Terrain {
                        x,
                        z,
                        height,
                        water: None,
                        water_layers: Vec::new(),
                    });
                }
                let transform: [f64; 10] = floats(&data, at + 65)?;
                let [ox, oy, oz, step] = floats(&data, at + 117)?;
                let [lo, hi] = floats(&data, at + 145)?;
                let rows = uint(&data, at + 141)?;
                if transform != [1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, x, transform[8], z]
                    || oy != 0.0
                    || u32_at(&data, at + 133)? != 1
                    || !(4..=131).contains(&rows)
                    || rows != uint(&data, at + 137)?
                    || step <= 0.0
                    || ox != -step
                    || oz != -step
                    || (rows - 3) as f64 * step != 480.0
                    || lo > hi
                    || span(&data, at + 153, rows * rows * 2).is_err()
                {
                    return Ok(Terrain {
                        x,
                        z,
                        height,
                        water: None,
                        water_layers: Vec::new(),
                    });
                }
                ceiling = ceiling.max(transform[8] + hi);
                let samples = span(&data, at + 153, rows * rows * 2)?
                    .chunks_exact(2)
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
                    .collect();
                water_layers.push(WaterGrid {
                    step,
                    side: rows,
                    base: transform[8] + lo,
                    scale: (hi - lo) / f64::from(u16::MAX),
                    samples,
                });
                offset = at + 16;
            }
        }
        Ok(Terrain {
            x,
            z,
            height,
            water: Some(ceiling),
            water_layers,
        })
    }

    pub fn nodes(&self, key: Key) -> Result<Option<Vec<Bounds>>> {
        if key.0 >= 512 || key.1 >= 512 {
            return Ok(None);
        }
        let id = (u32::from(key.0) << 9) | u32::from(key.1);
        let Some(&(start, len)) = self.graphs.get(&id) else {
            return Ok(None);
        };
        let raw = span(self.data, start, len)?;
        let unpacked;
        let data = if raw.starts_with(b"\x78\x9c") {
            unpacked = inflate(raw, 4 * 1024 * 1024)?;
            &unpacked
        } else {
            raw
        };
        if !data.starts_with(GRAPH) || u32_at(data, 16)? != 2 {
            return Err(UnsupportedGraph.into());
        }
        for at in [49, 45] {
            let count = uint(data, at + 4)?;
            if u32_at(data, at)? != id || at + 8 + count * 28 + 24 != data.len() {
                continue;
            }
            let mut nodes = Vec::with_capacity(count);
            for i in 0..count {
                let node: Bounds = floats(data, at + 12 + i * 28)?;
                if (0..3).any(|d| node[d] > node[d + 3]) {
                    return Err("reversed graph bounds".into());
                }
                nodes.push(node);
            }
            return Ok(Some(nodes));
        }
        Err("invalid native node table".into())
    }
}
