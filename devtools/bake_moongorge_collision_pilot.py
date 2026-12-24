"""Build an isolated collision-floor pilot for the outdoor Moongorge entrance."""

import argparse
import math
import mmap
from pathlib import Path
import struct
import zlib

from bake_north_flank_pilot import component_roots
from repair_logar_tree import lua_point, project
from ros_collision import read_collision_meshes


ACTOR = b"model\\dungeon\\moonspring_hollow\\act_moonspring_hollow.ros"
MODEL = b"model\\dungeon\\moonspring_hollow\\moonspring_hollow.ros"
UPPER = (1036.55, -68.29, -5172.136)
LOWER = (1258.697, -160.588, -5264.410)


def load_asset(archive, names, name):
    archive.seek(20 + names.index(name) * 16)
    archive.seek(struct.unpack("<I", archive.read(4))[0])
    _, _, codec, raw_size, packed_size, _, name_size = struct.unpack(
        "<5IQI", archive.read(32)
    )
    archive.seek(name_size, 1)
    data = archive.read(packed_size if codec else raw_size)
    if codec == 3:
        data = zlib.decompressobj().decompress(data)
    if len(data) != raw_size or codec not in (0, 3):
        raise ValueError("unsupported packed model record")
    return data


def actor_placement(world):
    label = b"worldEntityContainer_EntityDescriptor"
    directory = world.find(label, 0, 8192)
    if directory < 0:
        raise ValueError("missing world entity directory")
    key_size, start, count, _ = struct.unpack_from("<4I", world, directory + 256)
    if key_size != 16:
        raise ValueError("unsupported entity directory")
    placements = []
    for _, offset, size, _ in struct.iter_unpack("<16sIII", world[start:start + 28 * count]):
        entity = world[offset:offset + size]
        match = entity.find(ACTOR + b"\0")
        if match >= 0:
            placements.append(struct.unpack_from("<10f", entity, match + len(ACTOR) + 45))
    if len(placements) != 1 or abs(sum(v*v for v in placements[0][3:7]) - 1) > .001:
        raise ValueError("expected one valid outdoor Moongorge placement")
    return placements[0]


def walkable(points, face):
    a, b, c = (points[i] for i in face)
    vx, vy, vz = (j - i for i, j in zip(a, b))
    ux, uy, uz = (j - i for i, j in zip(a, c))
    ny = vz * ux - vx * uz
    return ny > 0 and math.hypot(vy * uz - vz * uy, vx * uy - vy * ux) <= .75 * ny


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    with (args.client / "wdb/world/world.wdb").open("rb") as source, mmap.mmap(
        source.fileno(), 0, access=mmap.ACCESS_READ
    ) as world:
        placement = actor_placement(world)
    with (args.client / "fdb/model.fdb").open("rb") as archive:
        _, count = struct.unpack("<II", archive.read(8))
        archive.seek(8 + 20 * count)
        names = archive.read(struct.unpack("<I", archive.read(4))[0]).split(b"\0")
        actor = load_asset(archive, names, ACTOR)
        child = actor.index(MODEL + b"\0") + len(MODEL) + 1
        if struct.unpack_from("<10f", actor, child) != (1, 1, 1, 0, 0, 0, 1, 0, 0, 0):
            raise ValueError("the entrance model transform changed")
        model = load_asset(archive, names, MODEL)

    points, faces = next(
        (points, faces) for label, points, faces in read_collision_meshes(model, placement)
        if label == b"moonspring_entrance"
    )
    # The runtime ground projection expects positive XZ winding.
    faces = [tuple(i + 1 for i in face[::-1]) for face in faces if walkable(points, face)]
    roots = component_roots(faces)
    start = project(points, faces, UPPER, 2)
    if not start:
        raise ValueError("upper survey anchor is missing from the collision floor")
    root = next(roots[i] for i, face in enumerate(faces) if project(points, [face], start, .05))
    faces = [face for i, face in enumerate(faces) if roots[i] == root]
    finish = project(points, faces, LOWER, 2)
    if not finish:
        raise ValueError("no moderate-grade connection to the lower survey anchor")

    args.output.mkdir()
    with (args.output / "entrance.lua").open("x", encoding="ascii") as mesh:
        mesh.write("return {vertices={\n")
        mesh.writelines(lua_point(point) + ",\n" for point in points)
        mesh.write("},triangles={\n")
        mesh.writelines("{%d,%d,%d},\n" % face for face in faces)
        mesh.write("}}\n")
    (args.output / "terminals.lua").write_text(
        "return {" + lua_point(start) + "," + lua_point(finish) + "}\n", encoding="ascii"
    )
    print(f"Isolated {len(faces)} candidate cave entrance faces at grade <= 0.75")


if __name__ == "__main__":
    main()
