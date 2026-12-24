"""Compare isolated floor candidates with the installed native graph and outdoor bake."""

import argparse
from collections import Counter, defaultdict
import json
import math
import mmap
from pathlib import Path
import struct
import zlib

from bake_howling_submap_collision import world_table
from bake_north_flank_pilot import component_roots
from integrate_shed_bake import parse
from repair_logar_tree import cross
from wdb_pathds import graph_records, read_graph
from wdb_terrain import chunk_directory, read_tile


TERRAIN_MAPS = {
    "fungus-garden": "event_dungeon/eventdgn_myconid_farm",
    "millers-ranch": "event_dungeon/eventdgn_pet_system",
    "tutorial": "tutorial/tutorial",
    "player-housing": "house/house_player",
}
CELL = 16


def cells(x0, z0, x1, z1):
    for x in range(math.floor(x0 / CELL), math.floor(x1 / CELL) + 1):
        for z in range(math.floor(z0 / CELL), math.floor(z1 / CELL) + 1):
            yield x, z


class FloorIndex:
    def __init__(self, vertices, faces):
        self.bins = defaultdict(list)
        for face in faces:
            points = [vertices[i-1] for i in face]
            xs, _, zs = zip(*points)
            for cell in cells(min(xs), min(zs), max(xs), max(zs)):
                self.bins[cell].append(points)

    def heights(self, x, z):
        for triangle in self.bins.get((math.floor(x/CELL), math.floor(z/CELL)), ()):
            a, b, c = [p[::2] for p in triangle]
            weights = cross(b, c, (x, z)), cross(c, a, (x, z)), cross(a, b, (x, z))
            if min(weights) >= -1e-8:
                yield sum(w * p[1] for w, p in zip(weights, triangle)) / cross(a, b, c)


def outdoor_contacts(vertices, faces, atlas, cache):
    # Look for places where both meshes share a near-identical standing height.
    # A contact is a survey candidate. It does not assert that the approach is clear.
    roots = component_roots(faces)
    edges = Counter(tuple(sorted(edge)) for face in faces for edge in zip(face, face[1:] + face[:1]))
    matches = defaultdict(list)
    for face, root in zip(faces, roots):
        for edge in zip(face, face[1:] + face[:1]):
            if edges[tuple(sorted(edge))] != 1:
                continue
            x, y, z = [(a+b)/2 for a, b in zip(*(vertices[i-1] for i in edge))]
            tile = f"{math.floor(x/480)+96}-{math.floor(z/480)+96}"
            if tile not in cache:
                file = atlas / "tiles" / (tile + ".lua")
                cache[tile] = FloorIndex(*parse(file.read_bytes())) if file.is_file() else None
            index = cache[tile]
            if index:
                for height in index.heights(x, z):
                    if abs(height-y) <= .5:
                        matches[root].append((abs(height-y), (x, height, z), (x, y, z)))
    return {"edge_samples": sum(map(len, matches.values())),
            "candidate_components": len(matches),
            "closest_contacts": sorted(min(points) for points in matches.values())[:12]}


def native_comparison(world, vertices, faces):
    records = graph_records(world)
    mesh = FloorIndex(vertices, faces)
    native_bins = defaultdict(list)
    checked, covered = 0, 0
    for key, record in records.items():
        for _, x0, y0, z0, x1, y1, z1 in read_graph(world, key, record)["nodes"]:
            checked += 1
            if any(y0 <= h <= y1 for h in mesh.heights((x0+x1)/2, (z0+z1)/2)):
                covered += 1
            for cell in cells(x0, z0, x1, z1):
                native_bins[cell].append((x0, y0, z0, x1, y1, z1))
    supported = 0
    for face in faces:
        x, y, z = [sum(values)/3 for values in zip(*(vertices[i-1] for i in face))]
        candidates = native_bins.get((math.floor(x/CELL), math.floor(z/CELL)), ())
        if any(x0 <= x <= x1 and y0 <= y <= y1 and z0 <= z <= z1 for x0, y0, z0, x1, y1, z1 in candidates):
            supported += 1
    return {"native_nodes": checked, "matched_node_centers": covered,
            "candidate_faces": len(faces), "face_centers_inside_native_boxes": supported}


def terrain_inventory(world):
    key, offset, count, _ = world_table(world, "water_descriptor")
    if key != 16 or offset + 28 * count > len(world):
        raise ValueError("invalid water descriptor directory")
    water = [guid for guid, *_ in struct.iter_unpack("<16sIII", world[offset:offset+28*count])]
    records = chunk_directory(world)
    varied, wet = [], []
    for key in records:
        x, z, _, heights = read_tile(world, records, key)
        if max(heights)-min(heights) > .1:
            varied.append([x, z])
        if water:
            at, size = records[key]
            chunk = zlib.decompressobj().decompress(world[at:at+size])
            if any(guid in chunk for guid in water):
                wet.append([x, z])
    return {"terrain_tiles": len(records), "varied_tiles": varied, "tiles_referencing_water": wet,
            "native_graphs": len(graph_records(world))}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client", type=Path)
    parser.add_argument("atlas", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    report, tile_cache = {}, {}
    for name, scene in json.loads((args.candidate / "collision.json").read_text()).items():
        vertices, faces = parse((args.candidate / (name + ".lua")).read_bytes())
        if scene["map_id"] == 1:
            report[name] = {"outdoor": outdoor_contacts(vertices, faces, args.atlas, tile_cache)}
        else:
            with (args.client / "wdb" / (scene["source"] + ".wdb")).open("rb") as f:
                with mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as world:
                    report[name] = {"native": native_comparison(world, vertices, faces)}
    for name, path in TERRAIN_MAPS.items():
        with (args.client / "wdb" / (path + ".wdb")).open("rb") as f:
            with mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as world:
                report[name] = {"terrain": terrain_inventory(world)}
    with args.output.open("x", encoding="utf8") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    for name, row in report.items():
        if "native" in row:
            print(name, row["native"])
        elif "outdoor" in row:
            print(name, row["outdoor"]["edge_samples"], "matching edge stations")
        else:
            terrain = row["terrain"]
            print(name, len(terrain["varied_tiles"]), "varied tiles,", len(terrain["tiles_referencing_water"]), "wet tiles")


if __name__ == "__main__":
    main()
