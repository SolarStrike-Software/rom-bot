"""Add the two missing ground cells on the surveyed northern tree flank."""

import argparse
import mmap
from pathlib import Path

from integrate_shed_bake import parse
from repair_logar_tree import lua_point, terrain_height
from wdb_terrain import chunk_directory, read_tile


def component_roots(faces):
    parents, edges = [], {}

    def root(index):
        while parents[index] != index:
            parents[index] = parents[parents[index]]
            index = parents[index]
        return index

    for index, face in enumerate(faces):
        parents.append(index)
        for a, b in zip(face, face[1:] + face[:1]):
            edge = min(a, b), max(a, b)
            adjacent = edges.pop(edge, None)
            if adjacent is None:
                edges[edge] = index
            else:
                parents[root(index)] = root(adjacent)
    return [root(index) for index in range(len(faces))]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("world", type=Path)
    parser.add_argument("tile", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()

    vertices, faces = parse(args.tile.read_bytes())
    roots = component_roots(faces)
    with args.world.open("rb") as source, mmap.mmap(
        source.fileno(), 0, access=mmap.ACCESS_READ
    ) as world:
        terrain = read_tile(world, chunk_directory(world), (94, 91))

    local = {}
    for index, (x, y, z) in enumerate(vertices, 1):
        if -688 <= x <= -680 and -2120 <= z <= -2116:
            if abs(y - terrain_height(terrain, x, z)) <= .15:
                assert (x, z) not in local, "Ambiguous join on the dry flank"
                local[x, z] = index

    def vertex(x, z):
        if (x, z) not in local:
            vertices.append((x, terrain_height(terrain, x, z), z))
            local[x, z] = len(vertices)
        return local[x, z]

    for face in faces:
        a, b, c = (vertices[index - 1] for index in face)
        x = (a[0] + b[0] + c[0]) / 3
        z = (a[2] + b[2] + c[2]) / 3
        assert not (-688 < x < -680 and -2120 < z < -2116), (
            "Dry flank cells already overlap existing triangles"
        )
    assert (-680, -2120) in local and (-680, -2116) in local
    for x in (-684, -688):
        a, b = vertex(x, -2120), vertex(x + 4, -2120)
        c, d = vertex(x, -2116), vertex(x + 4, -2116)
        # Visit the internal diagonal before welding to the older east edge.
        faces.extend(((a, b, c), (d, c, b)))
    extended = component_roots(faces)
    assert extended[:len(roots)] == roots, "Existing portal IDs changed"
    assert len(set(extended[-4:])) == 1 and extended[-1] < len(roots)

    with args.output.open("x", encoding="ascii") as output:
        output.write("return {vertices={\n")
        output.writelines(lua_point(point) + ",\n" for point in vertices)
        output.write("},triangles={\n")
        output.writelines("{%d,%d,%d},\n" % face for face in faces)
        output.write("}}\n")


if __name__ == "__main__":
    main()
