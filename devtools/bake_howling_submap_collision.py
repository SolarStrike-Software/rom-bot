"""Build isolated floor candidates from the installed Howling cave collision."""

import argparse
from collections import Counter, defaultdict
from functools import lru_cache
import json
import math
import mmap
from pathlib import Path
import re
import struct

from bake_moongorge_collision_pilot import load_asset, walkable
from bake_north_flank_pilot import component_roots
from repair_logar_tree import cross, lua_point
from ros_collision import read_collision_meshes, read_render_meshes, transform


ROS = re.compile(rb"model[\\/][a-zA-Z0-9_./\\ -]+[.]ros\0")
UNIT = (1, 1, 1, 0, 0, 0, 1, 0, 0, 0)

# Select the authored cave structure, leaving unrelated scenery out of the floor source.
SCENES = {
    "cavern-of-trials": (101, "dungeon/dgn_cavern_of_trials", "cavern_of_trials", "cavern_of_trials"),
    "barren-instance": (110, "dungeon/dgn_wretched_grotto", "act_world_wretched_grotto",
                        "world_wretched_grotto"),
    "water-dragon": (118, "dungeon/dgn_moonspring_hollow", "act_water_dragon_hole",
                     "water_dragon_hole"),
    "barren-public": (1, "world/world", "act_wretched_grotto", "wretched_grotto"),
    "dead-tree": (1, "world/world", "act_deadwood_cavern", "deadwood_cavern"),
    "moongorge": (1, "world/world", "act_moonspring_hollow", "moonspring_hollow"),
    "western-mine": (1, "world/world", "act_mine", "mine"),
    "southeastern-mine": (1, "world/world", "mine", "mine"),
    "southern-quarry": (1, "world/world", "duskthorn_quarry_small", "duskthorn_quarry_small"),
    "windmill-basement": (250, "tile_dungeon/tiledgn_windmill_basement",
                         "tiledgn_windmill_basement", "tiledgn_windmill_basement"),
}


def world_table(world, name):
    label = name.encode()
    directory = world.find(label, 0, 8192)
    if directory < 0:
        raise ValueError(f"missing {name} directory")
    return struct.unpack_from("<4I", world, directory + 256)


def placements(world, indexed_only=False):
    name = b"worldEntityContainer_EntityDescriptor"
    key_size, offset, count, capacity = world_table(world, name.decode())
    if key_size != 16 or count > capacity or offset + 28 * count > len(world):
        raise ValueError("invalid world entity directory")
    cell_payloads = []
    if indexed_only:
        key, at, rows, _ = world_table(world, "worldObjectContainer_Cells")
        if key != 4 or at + rows * 16 > len(world):
            raise ValueError("invalid world object cells")
        cell_payloads = [world[start:start + length] for _, start, length, _
                         in struct.iter_unpack("<4I", world[at:at+rows*16])]
    for guid, start, length, _ in struct.iter_unpack("<16sIII", world[offset:offset + 28 * count]):
        if indexed_only and not any(guid in payload for payload in cell_payloads):
            continue
        if start + length > len(world):
            raise ValueError("invalid world entity record")
        data = world[start:start + length]
        match = ROS.search(data)
        if not match:
            continue
        tail = data[match.end():]
        shift = 4 if len(tail) == 64 else 44
        if shift + 40 <= len(tail):
            t = struct.unpack_from("<10f", tail, shift)
            if valid_transform(t):
                yield match[0][:-1].lower(), t


def valid_transform(t):
    return all(map(math.isfinite, t)) and abs(sum(x*x for x in t[3:7]) - 1) < .002


def tiled_meshes(tilemap, outer, load):
    count = 0
    for match in ROS.finditer(tilemap):
        name = match[0][:-1].lower()
        if not name.startswith(b"model\\tilemap\\"):
            continue
        at = match.end() + 24
        if at + 32 > len(tilemap):
            raise ValueError("truncated tile transform")
        scale, *rotation_position = struct.unpack_from("<8f", tilemap, at)
        local = (scale,) * 3 + tuple(rotation_position)
        if not valid_transform(local):
            raise ValueError("invalid tile transform")
        for label, points, faces in load(name):
            yield f"{count}/{label.decode()}", [transform(transform(p, local), outer) for p in points], faces
        count += 1
    if count != 625:
        raise ValueError(f"unexpected Windmill dungeon layout size {count}")


def scenery(client, world_name, actor_name, model_name, archive, names, rendered,
            bounds=(-7215,-11580,5655,-1920), *, invert_placement_rotation=False):
    x0,z0,x1,z1 = bounds
    tiled = actor_name == "tiledgn_windmill_basement"
    with (client / "wdb" / (world_name + ".wdb")).open("rb") as src:
        with mmap.mmap(src.fileno(), 0, access=mmap.ACCESS_READ) as world:
            records = [(path, t) for path, t in placements(world, indexed_only=tiled)
                       if path.endswith(("\\" + actor_name + ".ros").encode())
                       and (world_name != "world/world" or x0 <= t[7] <= x1 and z0 <= t[9] <= z1)]
    if len(records) != 1:
        raise ValueError(f"expected one placement of {actor_name}, found {len(records)}")
    actor_path, outer = records[0]
    if invert_placement_rotation:
        outer = (*outer[:3], *(-q for q in outer[3:6]), *outer[6:])
    actor = load_asset(archive, names, actor_path)
    if tiled:
        @lru_cache(None)
        def load(name):
            return list(read_render_meshes(load_asset(archive, names, name)))

        return actor_path.decode(), outer, "rendered tile floor", list(tiled_meshes(actor, outer, load))
    inner, model = UNIT, actor
    if actor_name != model_name:
        matches = [m for m in ROS.finditer(actor) if
                   m[0][:-1].lower().endswith(("\\" + model_name + ".ros").encode())]
        if len(matches) != 1:
            raise ValueError(f"expected one {model_name} child")
        match = matches[0]
        inner = struct.unpack_from("<10f", actor, match.end())
        if not valid_transform(inner):
            raise ValueError(f"invalid {model_name} child transform")
        model = load_asset(archive, names, match[0][:-1].lower())
    parts = [] if rendered else list(read_collision_meshes(model, UNIT))
    method = "collision" if parts else "rendered floor"
    if not parts:
        parts = [(label, points, faces) for label, points, faces in read_render_meshes(model)
                 if not re.search(rb"water|lake|lava|magma|pond|light|ceiling|glow|fog|pillar|roof", label, re.I)]
    return actor_path.decode(), outer, method, [
        (label.decode(), [transform(transform(p, inner), outer) for p in points], faces)
        for label, points, faces in parts
    ]


def floor(parts):
    vertices, unique, faces, distinct, parts_stats = [], {}, [], set(), {}
    for label, points, indices in parts:
        count = 0
        for t in indices:
            if not walkable(points, t):
                continue
            face = []
            for k in reversed(t):
                p = points[k]
                q = tuple(round(x, 3) for x in p)
                if q not in unique:
                    vertices.append(p)
                    unique[q] = len(vertices)
                face.append(unique[q])
            key = tuple(sorted(face))
            if len(set(face)) != 3 or key in distinct:
                continue
            a, b, c = (vertices[i - 1][::2] for i in face)
            if cross(a, b, c) <= 1e-7:
                continue
            distinct.add(key)
            faces.append(tuple(face))
            count += 1
        parts_stats[label] = parts_stats.get(label, 0) + count

    edges = defaultdict(list)
    for i, face in enumerate(faces):
        for a, b in zip(face, face[1:] + face[:1]):
            edges[min(a,b), max(a,b)].append((i, a < b))
    rejected = {i for uses in edges.values() if len(uses) > 2 or
                (len(uses) == 2 and uses[0][1] == uses[1][1]) for i, _ in uses}
    output = [face for i, face in enumerate(faces) if i not in rejected]
    if not output:
        raise ValueError("collision asset has no supported floor")
    return vertices, output, parts_stats, len(rejected)


def write_mesh(path, vertices, faces):
    with path.open("x", encoding="ascii") as file:
        file.write("return {vertices={\n")
        file.writelines(lua_point(point) + ",\n" for point in vertices)
        file.write("},triangles={\n")
        file.writelines("{%d,%d,%d},\n" % face for face in faces)
        file.write("}}\n")


def terminals(vertices, faces, roots):
    """Choose spread-out stations on every floor component with at least 20 faces."""
    major = {root for root, count in Counter(roots).items() if count >= 20}
    groups = defaultdict(list)
    for face, root in zip(faces, roots):
        if root in major:
            groups[root].append(tuple(sum(values)/3 for values in zip(*(vertices[i - 1] for i in face))))
    for root, points in groups.items():
        a = min(points)
        b = max(points, key=lambda p: math.dist(a, p))
        c = max(points, key=lambda p: min(math.dist(a, p), math.dist(b, p)))
        yield root, [a, b, c]


def bake(client, output, only_rendered):
    output.mkdir()
    report = {}
    with (client / "fdb/model.fdb").open("rb") as archive:
        _, count = struct.unpack("<II", archive.read(8))
        archive.seek(8 + 20 * count)
        names = archive.read(struct.unpack("<I", archive.read(4))[0]).lower().split(b"\0")
        for name, (map_id, world_name, actor, model) in SCENES.items():
            if only_rendered and name not in ("water-dragon", "barren-instance"):
                continue
            path, placement, method, parts = scenery(client, world_name, actor, model, archive, names, only_rendered)
            vertices, faces, parts_stats, rejected = floor(parts)
            roots = component_roots(faces)
            write_mesh(output / (name + ".lua"), vertices, faces)
            points = list(terminals(vertices, faces, roots))
            (output / (name + "-routes.lua")).write_text("return {\n" + "".join(
                "{" + ",".join(map(lua_point, row)) + "},\n" for _, row in points
            ) + "}\n", encoding="ascii")
            report[name] = dict(map_id=map_id, source=world_name, actor=path, placement=placement, method=method,
                parts=parts_stats, faces=len(faces), ambiguous_faces_excluded=rejected,
                components=len(set(roots)), largest_components=Counter(roots).most_common(8),
                route_groups=len(points))
    (output / "collision.json").write_text(json.dumps(report, indent=2) + "\n")
    for name, row in report.items():
        print(name, row["faces"], "faces,", row["components"], "components,", row["route_groups"], "route groups")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--rendered-instances", action="store_true",
                        help="compare rendered floors for the Water Dragon and Barren instances")
    args = parser.parse_args()
    bake(args.client, args.output, args.rendered_instances)
