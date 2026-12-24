"""Bake terrain that agrees with the installed world's native path bounds."""

import argparse
from collections import defaultdict
from functools import lru_cache
import math
import mmap
from pathlib import Path
import re
import shutil
import struct
import zlib

from audit_howling_submap_coverage import CELL, FloorIndex
from bake_howling_submap_collision import floor, scenery, world_table, write_mesh
from bake_north_flank_pilot import component_roots
from integrate_shed_bake import parse
from wdb_pathds import UnsupportedGraphFormat, graph_records, read_graph
from wdb_terrain import chunk_directory, read_tile


STEP = 4
TILE = 480
ATLAS_ORIGIN = 96
BOUNDS_EPSILON = .02
WATER_LAYER = bytes.fromhex("ac531f9e674641d11032c4875fb8ed4c03000000")
WATER_FRAME = bytes.fromhex("f451afd336445840a3b56d8366cc24a502000000")


def tile_name(key):
    return "%d-%d" % key


def water_references(world):
    width, offset, count, _ = world_table(world, "water_descriptor")
    if width != 16:
        raise ValueError("Invalid water descriptor directory")
    return [guid for guid, *_ in struct.iter_unpack("<16sIII",world[offset:offset+28*count])]


def water_ceiling(chunk, key, references):
    ceiling = -math.inf
    x,z = ((i-ATLAS_ORIGIN)*TILE for i in key)
    for guid in references:
        at = chunk.find(guid)
        while at >= 0:
            if (at < len(WATER_LAYER) or at+153 > len(chunk) or
                    chunk[at-len(WATER_LAYER):at] != WATER_LAYER or
                    chunk[at+16:at+16+len(WATER_FRAME)] != WATER_FRAME):
                return None
            # The layer owns a padded grid. Its height bounds precede the 16-bit samples.
            transform = struct.unpack_from("<10f",chunk,at+65)
            ox,oy,oz,step,version,cols,rows,lo,hi = struct.unpack_from("<4f3I2f",chunk,at+117)
            base_y = transform[8]
            if (transform != (1,1,1,0,0,0,1,x,base_y,z) or not math.isfinite(base_y) or
                    oy != 0 or version != 1 or
                    not 3 < rows == cols <= 131 or step <= 0 or
                    ox != -step or oz != -step or (rows-3)*step != TILE or
                    not math.isfinite(lo) or not math.isfinite(hi) or lo > hi or
                    at+153+rows*cols*2 > len(chunk)):
                return None
            ceiling = max(ceiling,base_y+hi)
            at = chunk.find(guid,at+16)
    return ceiling


def terrain_mesh(terrain, nodes, structure=None, minimum_y=-math.inf, structure_tolerance=1):
    x, z, grid_step, heights = terrain
    cells = TILE // STEP

    @lru_cache(None)
    def height(i, j):
        col, row = i*STEP/grid_step, j*STEP/grid_step
        a, b = min(63, int(col)), min(63, int(row))
        u, v = col-a, row-b
        index = 65*b+a
        if u+v <= 1:
            return (1-u-v)*heights[index] + u*heights[index+1] + v*heights[index+65]
        return (u+v-1)*heights[index+66] + (1-v)*heights[index+1] + (1-u)*heights[index+65]

    @lru_cache(None)
    def surfaces(i, j):
        points = ((height(i,j),1),)
        if structure:
            points += tuple((y,structure_tolerance) for y in structure.heights(x+i*STEP,z+j*STEP))
        return tuple((y,tolerance) for y,tolerance in points if y > minimum_y)

    supported = defaultdict(set)
    for _, x0, y0, z0, x1, y1, z1 in nodes:
        first_i = max(0,math.ceil((x0-x-BOUNDS_EPSILON)/STEP))
        last_i = min(cells,math.floor((x1-x+BOUNDS_EPSILON)/STEP))
        first_j = max(0,math.ceil((z0-z-BOUNDS_EPSILON)/STEP))
        last_j = min(cells,math.floor((z1-z+BOUNDS_EPSILON)/STEP))
        for j in range(first_j,last_j):
            for i in range(first_i,last_i):
                cell = i,j
                if not structure and cell in supported:
                    continue
                expected = (y0+y1)/2
                points = ((i,j),(i+1,j),(i,j+1),(i+1,j+1))
                chosen = []
                for grid in points:
                    candidates = [y for y,tolerance in surfaces(*grid) if y0-tolerance <= y <= y1+tolerance]
                    if not candidates:
                        break
                    chosen.append(round(min(candidates,key=lambda y: abs(y-expected)),5))
                if len(chosen) == 4:
                    supported[cell].add(tuple(chosen))

    vertices, faces, by_grid = [], [], {}

    def vertex(i, j, y):
        if (i,j,y) not in by_grid:
            vertices.append((x+i*STEP,y,z+j*STEP))
            by_grid[i,j,y] = len(vertices)
        return by_grid[i,j,y]

    for i,j in sorted(supported):
        for a,b,c,d in sorted(supported[i,j]):
            if math.hypot(b-a,c-a) <= .65*STEP:
                faces.append((vertex(i,j,a),vertex(i+1,j,b),vertex(i,j+1,c)))
            if math.hypot(d-c,d-b) <= .65*STEP:
                faces.append((vertex(i+1,j,b),vertex(i+1,j+1,d),vertex(i,j+1,c)))
    return vertices, faces


def varanas_floor(client, *, correct_rotation=False):
    with (client / "fdb/model.fdb").open("rb") as archive:
        _, count = struct.unpack("<II",archive.read(8))
        archive.seek(8+20*count)
        names = archive.read(struct.unpack("<I",archive.read(4))[0]).lower().split(b"\0")
        # The measured Varanas floors align with the inverse actor rotation.
        _, _, _, parts = scenery(client,"world/world","act_varanas","varanas",archive,names,True,
            bounds=(-300,-5880,10185,1980),invert_placement_rotation=correct_rotation)
        _, _, _, bridge = scenery(client,"world/world","bridge_wood","bridge_wood",archive,names,False,
            bounds=(650,-500,1250,850))
    parts.extend(bridge)
    supported = [part for part in parts if not re.search("dummy|baseplate",part[0],re.I)]
    vertices, faces, _, _ = floor(supported)
    return FloorIndex(vertices,faces)


def border(key, vertices, faces):
    x,z = ((i-ATLAS_ORIGIN)*TILE for i in key)
    borders = {0: {x,x+TILE}, 2: {z,z+TILE}}
    edges = defaultdict(list)
    for face, root in zip(faces, component_roots(faces)):
        points = [vertices[i-1] for i in face]
        for a,b in zip(points,points[1:]+points[:1]):
            for axis in (0,2):
                if a[axis] != b[axis] or a[axis] not in borders[axis]:
                    continue
                along = 2-axis
                if a[along] > b[along]:
                    a,b = b,a
                if a[along] != b[along]:
                    edges[(axis,a[axis],a[along],b[along])].append((root,a[1],b[1]))
    return edges


def tile_links(output, old, baked):
    all_tiles = old | baked.keys()

    @lru_cache(8)
    def edges(key):
        if key in baked:
            return baked[key]
        path = output / "tiles" / (tile_name(key) + ".lua")
        return border(key,*parse(path.read_bytes()))

    pairs = set()
    for a in baked:
        x,z = a
        for b in ((x-1,z),(x+1,z),(x,z-1),(x,z+1)):
            if b in all_tiles:
                pairs.add(tuple(sorted((a,b))))
    for a,b in sorted(pairs):
        before, after = edges(a), edges(b)
        connected = set()
        for edge in sorted(before.keys() & after.keys()):
            for root_a, low_a, high_a in before[edge]:
                for root_b, low_b, high_b in after[edge]:
                    if (root_a,root_b) in connected or abs(low_a-low_b) > .02 or abs(high_a-high_b) > .02:
                        continue
                    connected.add((root_a,root_b))
                    yield (f'{{"{tile_name(a)}/{root_a}","{tile_name(b)}/{root_b}",'
                           "{" + ",".join(map(str,edge)) + "}},\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("world", type=Path)
    parser.add_argument("output", type=Path)
    coverage = parser.add_mutually_exclusive_group(required=True)
    coverage.add_argument("--bounds", type=int, nargs=4, action="append",
                        metavar=("X0","Z0","X1","Z1"), help="repeat for adjoining map extents")
    coverage.add_argument("--all-native", action="store_true",
                          help="stage all graph-backed terrain in this WDB, using its decoded world coordinates")
    parser.add_argument("--base", type=Path, help="preserve verified tiles and transfers from this atlas")
    parser.add_argument("--replace", action="append", default=[], metavar="TILE",
                        help="rebake one existing tile and regenerate its seams")
    parser.add_argument("--varanas-client", type=Path, help="include the installed city and road structures")
    parser.add_argument("--correct-varanas-rotation", action="store_true",
                        help="stage the city actor rotation that matches the Varanas surveys")
    parser.add_argument("--structure-tolerance", type=float, default=1, help="native height margin for structure samples")
    args = parser.parse_args()
    if not 1 <= args.structure_tolerance <= 8:
        parser.error("Expected a structure margin from one to eight units")
    if args.correct_varanas_rotation and not args.varanas_client:
        parser.error("--correct-varanas-rotation requires --varanas-client")
    wanted = set()
    for x0,z0,x1,z1 in args.bounds or ():
        if not (x0 < x1 and z0 < z1):
            parser.error("Expected increasing bounds")
        wanted.update((x,z) for x in range(x0//TILE+ATLAS_ORIGIN,(x1-1)//TILE+ATLAS_ORIGIN+1)
                      for z in range(z0//TILE+ATLAS_ORIGIN,(z1-1)//TILE+ATLAS_ORIGIN+1))
    if args.all_native and (args.base or args.varanas_client):
        parser.error("--all-native stages a separate atlas without a base or Varanas structures")
    manifest = 'return {tiles={\n},seams={\n}}\n'
    if any(not re.fullmatch(r"\d+-\d+",name) for name in args.replace):
        parser.error("Expected replaced tile names such as 94-92")
    replaced = {tuple(map(int,name.split("-"))) for name in args.replace}
    if args.base:
        manifest = (args.base / "manifest.lua").read_text()
    else:
        if replaced:
            parser.error("--replace requires a base atlas")
    tile_rows, tail = manifest.split("},seams={",1)
    old = {tuple(map(int,match)) for match in re.findall(r'\["(\d+)-(\d+)"\]=true',tile_rows)}
    if not replaced <= old & wanted:
        parser.error("Each replaced tile must exist in the base and fit the requested bounds")
    if args.base:
        ignored = [tile_name(key)+ext for key in replaced for ext in (".lua",".luac")]
        shutil.copytree(args.base,args.output,ignore=shutil.ignore_patterns(*ignored))
    else:
        (args.output / "tiles").mkdir(parents=True)
    for key in replaced:
        name = tile_name(key)
        tile_rows = tile_rows.replace(f'["{name}"]=true,\n',"")
        tail = "".join(line for line in tail.splitlines(keepends=True)
                       if not (line.startswith('{"') and f'"{name}/' in line))
    old -= replaced
    baked, wet, unsupported, total_faces = {}, 0, 0, 0
    structure = varanas_floor(args.varanas_client, correct_rotation=args.correct_varanas_rotation) if args.varanas_client else None
    structure_tiles = {(x*CELL//TILE+96,z*CELL//TILE+96) for x,z in structure.bins} if structure else set()
    with args.world.open("rb") as source, mmap.mmap(source.fileno(),0,access=mmap.ACCESS_READ) as world:
        graphs, terrain = graph_records(world), chunk_directory(world)
        water = water_references(world)
        candidates = (set(terrain) if args.all_native else wanted) - old
        seen = set()
        for source_key in sorted(candidates):
            x,z = source_key
            graph = x << 9 | z
            if source_key not in terrain or graph not in graphs:
                continue
            grid = read_tile(world, terrain, source_key)
            key = tuple(int(coord//TILE)+ATLAS_ORIGIN for coord in grid[:2])
            if (any(coord % TILE for coord in grid[:2]) or key in seen or
                    (not args.all_native and key != source_key)):
                raise ValueError(f"Unexpected world coordinates for WDB chunk {source_key}: {grid[:2]}")
            seen.add(key)
            offset, length = terrain[source_key]
            chunk = zlib.decompressobj().decompress(world[offset:offset+length])
            ceiling = water_ceiling(chunk,key,water)
            local_structure = structure if key in structure_tiles else None
            if ceiling is None:
                wet += 1
                continue
            try:
                nodes = read_graph(world,graph,graphs[graph])["nodes"]
            except UnsupportedGraphFormat:
                if not args.all_native:
                    raise
                unsupported += 1
                continue
            vertices, faces = terrain_mesh(grid,nodes,local_structure,ceiling+.25,
                args.structure_tolerance)
            if faces:
                write_mesh(args.output / "tiles" / (tile_name(key)+".lua"),vertices,faces)
                baked[key] = border(key,vertices,faces)
                total_faces += len(faces)
    if not baked or not replaced <= baked.keys():
        raise ValueError("No new terrain agrees with native path bounds")
    new_tiles = "".join(f'["{tile_name(key)}"]=true,\n' for key in sorted(baked))
    new_links = list(tile_links(args.output,old,baked))
    (args.output / "manifest.lua").write_text(
        tile_rows + new_tiles + "},seams={\n" + "".join(new_links) + tail.lstrip("\n"),
        encoding="ascii",
    )
    print(f"Added {len(baked)} dry tiles, {total_faces} faces and {len(new_links)} seams. "
          f"Deferred {wet} tiles with unknown water layouts.")
    if unsupported:
        print(f"Deferred {unsupported} tiles with unsupported native graph formats.")


if __name__ == "__main__":
    main()
