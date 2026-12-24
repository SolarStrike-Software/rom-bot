"""Stage the northern Silverspring drawbridge from its installed collision mesh."""

import argparse
from collections import defaultdict
from pathlib import Path
import shutil
import struct

from audit_howling_submap_coverage import FloorIndex
from bake_howling_submap_collision import floor, scenery, write_mesh
from bake_north_flank_pilot import component_roots
from integrate_shed_bake import parse
from repair_logar_tree import lua_point
from ros_collision import transform


AREA = "silverspring-north-drawbridge"
# Model-local deck points where collision and the two baked banks overlap.
BANKS = {"103-109": (10, 0, -52), "103-110": (4, 0, 50)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("client", type=Path)
    parser.add_argument("atlas", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()

    manifest = (args.atlas / "manifest.lua").read_text().strip()
    if not manifest.endswith("}}}") or ",areas={" not in manifest or f'["{AREA}"]=' in manifest:
        raise ValueError("Expected an outdoor atlas without the drawbridge area")

    with (args.client / "fdb/model.fdb").open("rb") as archive:
        _, count = struct.unpack("<II", archive.read(8))
        archive.seek(8 + 20 * count)
        names = archive.read(struct.unpack("<I", archive.read(4))[0]).lower().split(b"\0")
        # The conjugate rotation aligns the deck with the native terrain on both banks.
        _, placement, _, parts = scenery(
            args.client, "world/world", "drawbridge", "drawbridge", archive, names, False,
            bounds=(3500, 6650, 3700, 6860), invert_placement_rotation=True,
        )
    vertices, faces, _, _ = floor(parts)
    components = defaultdict(list)
    for face, root in zip(faces, component_roots(faces)):
        components[root].append(face)
    surfaces = {root: FloorIndex(vertices, faces) for root, faces in components.items()}

    contacts = {}
    for tile, point in BANKS.items():
        x, _, z = transform(point, placement)
        ground = FloorIndex(*parse((args.atlas / "tiles" / f"{tile}.lua").read_bytes()))
        ground_heights = list(ground.heights(x, z))
        contacts[tile] = {}
        for root, surface in surfaces.items():
            overlap = min(
                ((abs(g - h), g, h) for h in surface.heights(x, z) for g in ground_heights),
                default=None,
            )
            if overlap and overlap[0] <= .02:
                _, g, h = overlap
                contacts[tile][root] = (x, g, z), (x, h, z)
    common = set.intersection(*(set(options) for options in contacts.values()))
    if len(common) != 1:
        raise ValueError("Expected one connected drawbridge deck touching both banks")
    root = common.pop()
    faces = components[root]
    used = {vertex: i for i, vertex in enumerate(sorted({v for face in faces for v in face}), 1)}
    deck = [vertices[vertex - 1] for vertex in used]
    faces = [tuple(used[v] for v in face) for face in faces]

    mesh = f"areas/{AREA}.lua"
    landings = []
    for tile, options in contacts.items():
        entry, exit = options[root]
        landings.append(f'{{tile="{tile}",entry={lua_point(entry)},exit={lua_point(exit)}}}')
    tiles = ",".join(f'["{tile}"]=true' for tile in BANKS)
    area = (f',["{AREA}"]={{tile="103-109",worldTiles={{{tiles}}},mesh="{mesh}",'
            f'landings={{{",".join(landings)}}}}}')
    shutil.copytree(args.atlas, args.output)
    write_mesh(args.output / mesh, deck, faces)
    (args.output / "manifest.lua").write_text(manifest[:-2] + area + "}}\n", encoding="ascii")
    print(f"Staged {len(faces)} drawbridge deck faces with both bank contacts")


if __name__ == "__main__":
    main()
