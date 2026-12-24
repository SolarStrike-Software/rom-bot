"""Rebuild the ground recorded around the Logar tree in baked tile 95-82."""

import argparse
import csv
import math
import mmap
from pathlib import Path
import re
import zipfile

from wdb_terrain import chunk_directory, read_tile


TILE = (95, 82)
MEMBER = "tiles/95-82.lua"
# World-space convex hull of rendered trunk vertices from Y=19 to Y=28.
TRUNK = ((-75.512, -6612.714), (-72.602, -6614.858), (-69.324, -6613.456),
         (-68.956, -6609.910), (-71.866, -6607.766), (-75.144, -6609.168))
STEP = .5
MARGIN = .2


def cross(a, b, c):
    return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])


def overlaps_trunk(polygon):
    for ring in (TRUNK, polygon):
        for a, b in zip(ring, ring[1:] + ring[:1]):
            nx, nz = a[1] - b[1], b[0] - a[0]
            trunk = [nx * x + nz * z for x, z in TRUNK]
            face = [nx * x + nz * z for x, z in polygon]
            margin = MARGIN * math.hypot(nx, nz)
            if max(trunk) + margin < min(face) or max(face) + margin < min(trunk):
                return False
    return True


def terrain_height(terrain, x, z):
    x0, z0, step, heights = terrain
    col, row = (x - x0) / step, (z - z0) / step
    i, j = math.floor(col), math.floor(row)
    u, v = col - i, row - j
    k = j * 65 + i
    a, b, c, d = (heights[k + offset] for offset in (0, 1, 65, 66))
    if u + v <= 1:
        return a * (1 - u - v) + b * u + c * v
    return d * (u + v - 1) + b * (1 - v) + c * (1 - u)


def survey_cells(samples):
    cells = set()
    for (ax, _, az), (bx, _, bz) in zip(samples, samples[1:]):
        distance = math.hypot(bx - ax, bz - az)
        if distance > 8:
            raise ValueError("Unexpected gap in the tree recording")
        count = max(1, math.ceil(distance / .1))
        for i in range(count + 1):
            x, z = ax + (bx - ax) * i / count, az + (bz - az) * i / count
            if not (-84 <= x < -60 and -6624 <= z < -6584):
                raise ValueError("Sample outside the Logar tree repair area")
            cells.add((math.floor(x / 4) * 4, math.floor(z / 4) * 4))
    return cells


def repair(vertices, faces, terrain, samples):
    def xz(index):
        x, _, z = vertices[index - 1]
        return x, z

    local_faces = {}
    for face in faces:
        points = tuple(map(xz, face))
        x, z = min(p[0] for p in points), min(p[1] for p in points)
        if -88 <= x < -56 and -6628 <= z < -6580:
            if any(px not in (x, x + 4) or pz not in (z, z + 4) for px, pz in points):
                raise ValueError("Repair expects the original four-unit ground grid")
            local_faces[face] = (x, z)
            if overlaps_trunk(points):
                raise ValueError("Existing terrain overlaps the trunk; review the source tile")
    new_cells = survey_cells(samples) - set(local_faces.values())
    local_vertices = {xz(i): i for face in local_faces for i in face}

    def vertex(point):
        if point not in local_vertices:
            x, z = point
            vertices.append((x, terrain_height(terrain, x, z), z))
            local_vertices[point] = len(vertices)
        return local_vertices[point]

    # ponytail: only the survey's missing cells are refined. This is a local
    # repair; a general baker should use independently verified collision.
    out = []
    for face in faces:
        if face not in local_faces:
            out.append(face)
            continue
        x, z = local_faces[face]
        ring = []
        for first, second in zip(face, face[1:] + face[:1]):
            ring.append(first)
            ax, az = xz(first)
            bx, bz = xz(second)
            neighbor = None
            if ax == bx:
                neighbor = (x - 4 if ax == x else x + 4, z)
            elif az == bz:
                neighbor = (x, z - 4 if az == z else z + 4)
            if neighbor in new_cells:
                parts = round(4 / STEP)
                ring.extend(vertex((ax + (bx - ax) * i / parts,
                                    az + (bz - az) * i / parts)) for i in range(1, parts))
        if len(ring) == 3:
            out.append(face)
        else:
            center = vertex(tuple(sum(axis) / 3 for axis in zip(*map(xz, face))))
            out.extend((center, a, b) for a, b in zip(ring, ring[1:] + ring[:1]))

    for x, z in sorted(new_cells):
        for i in range(round(4 / STEP)):
            for j in range(round(4 / STEP)):
                a, b = x + i * STEP, z + j * STEP
                sw, se, nw, ne = (a, b), (a + STEP, b), (a, b + STEP), (a + STEP, b + STEP)
                if not overlaps_trunk((sw, se, ne, nw)):
                    out.append(tuple(map(vertex, (sw, se, nw))))
                    out.append(tuple(map(vertex, (se, ne, nw))))
    return out, new_cells


def project(vertices, faces, sample, tolerance=3):
    x, y, z = sample
    point = x, z
    for face in faces:
        xyz = [vertices[i - 1] for i in face]
        a, b, c = [(px, pz) for px, _, pz in xyz]
        weights = cross(b, c, point), cross(c, a, point), cross(a, b, point)
        if min(weights) >= -1e-8:
            height = sum(v[1] * w for v, w in zip(xyz, weights)) / cross(a, b, c)
            if abs(height - y) <= tolerance:
                return x, height, z
    return None


def lua_point(point):
    return "{X=%.17g,Y=%.17g,Z=%.17g}" % point


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("world", type=Path)
    parser.add_argument("survey", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    with args.survey.open(newline="") as csvfile:
        rows = list(csv.DictReader(csvfile))
        if len(rows) < 2 or any(row["zone_id"] != "1" for row in rows):
            parser.error("expected a Logar tree recording")
        samples = [tuple(float(row[k]) for k in "xyz") for row in rows]
    with zipfile.ZipFile(args.archive) as archive:
        vx, tx = archive.read(MEMBER).split(b"triangles={")
    vertices = [tuple(map(float, v)) for v in re.findall(rb"X=([^,]+),Y=([^,]+),Z=([^}]+)", vx)]
    faces = [tuple(map(int, f)) for f in re.findall(rb"\{(\d+),(\d+),(\d+)\}", tx)]
    with args.world.open("rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as world:
        terrain = read_tile(world, chunk_directory(world), TILE)
    fixed, cells = repair(vertices, faces, terrain, samples)
    projected = [project(vertices, fixed, sample) for sample in samples]
    missing = [i for i, point in enumerate(projected) if point is None]
    if missing:
        raise ValueError(f"Tree survey samples missed by repair: {missing}")
    assert project(vertices, fixed, (-73.078, 21.798, -6610.612), math.inf) is None

    args.output.mkdir()
    with (args.output / "95-82.lua").open("x", encoding="ascii") as out:
        out.write("return {vertices={\n")
        out.writelines(lua_point(v) + ",\n" for v in vertices)
        out.write("},triangles={\n")
        out.writelines("{%d,%d,%d},\n" % face for face in fixed)
        out.write("}}\n")
    with (args.output / "verify.lua").open("x", encoding="ascii") as out:
        out.write('dofile("navigation.lua")\nlocal mesh=dofile(assert(arg[1]))\nlocal points={\n')
        out.writelines(lua_point(v) + ",\n" for v in projected)
        out.write("""
}
local function route(a,b)
    local path, reason = findNavigationPath(mesh,a,b)
    assert(path, reason)
    assert(path[#path] == b)
    return path
end
for i=1,#points-1 do
    route(points[i],points[i+1])
end
local north, south = points[15], points[26]
assert(#route(north,south) > 1, "cross-trunk shortcut")
assert(#route(south,north) > 1, "reverse cross-trunk shortcut")
print((#points-1) .. " replay legs and two trunk detours passed")
""")
    errors = [abs(point[1] - sample[1]) for point, sample in zip(projected, samples)]
    print(f"{len(projected)}/{len(samples)} projected samples, {len(cells)} restored cells, "
          f"{len(fixed):,} triangles, maximum elevation correction {max(errors):.3f}")


if __name__ == "__main__":
    main()
