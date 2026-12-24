"""Inspect Runes of Magic outdoor terrain. This export contains terrain only."""

import argparse
import math
import mmap
import struct
import zlib
from pathlib import Path


WDB_GUID = bytes.fromhex("b4b99c310046b94c22206da31ddf59d0")
CHUNK_GUID = bytes.fromhex("8e1098b9e04326648ca62a9c03ef9a5b")


def chunk_directory(world):
    if world[:16] != WDB_GUID:
        raise ValueError("unrecognized WDB signature")
    _, count, capacity = struct.unpack_from("<III", world, 16)
    if not 1 <= count <= capacity or 16 + count * 272 + 12 > len(world):
        raise ValueError("invalid WDB directory size")
    for index in range(count):
        entry = 16 + index * 272
        name = world[entry + 12:entry + 268].split(b"\0", 1)[0]
        if name == b"chunks":
            offset, rows, slots = struct.unpack_from("<III", world, entry + 272)
            if rows > slots or offset + slots * 16 > len(world):
                raise ValueError("invalid chunks table")
            records = {}
            for key, start, size, _ in struct.iter_unpack(
                "<IIII", world[offset:offset + rows * 16]
            ):
                tile = key >> 16, key & 0xffff
                if not size or start + size > len(world) or tile in records:
                    raise ValueError("invalid chunk entry")
                records[tile] = (start, size)
            return records
    raise ValueError("missing chunks table")


def read_tile(world, records, key):
    start, size = records[key]
    stream = zlib.decompressobj()
    chunk = stream.decompress(world[start:start + size], 4 * 1024 * 1024)
    # The installed client terminates these records with a zlib sync flush.
    if stream.unconsumed_tail or not (
        stream.eof or world[start + size - 4:start + size] == b"\0\0\xff\xff"
    ):
        raise ValueError(f"incomplete compressed tile {key}")
    if chunk[:16] != CHUNK_GUID or len(chunk) < 64:
        raise ValueError(f"unrecognized terrain record {key}")
    cells, step = struct.unpack_from("<If", chunk, 20)
    min_x, min_y, min_z, max_x, max_y, max_z, x, z = struct.unpack_from(
        "<8f", chunk, 32
    )
    if not (
        cells == 64 and step == 7.5 and (x, z) == (min_x, min_z)
        and max_x == x + cells * step and max_z == z + cells * step
    ):
        raise ValueError(f"unrecognized terrain grid {key}")
    heights = struct.unpack_from("<4225f", chunk, 64)
    if not all(math.isfinite(h) and min_y - .01 <= h <= max_y + .01 for h in heights):
        raise ValueError(f"terrain height outside tile bounds {key}")
    return x, z, step, heights


def write_terrain(output, tiles):
    vertices = {}
    faces = []
    for x, z, step, heights in tiles:
        grid = []
        for index, height in enumerate(heights):
            row, column = divmod(index, 65)
            position = x + column * step, z + row * step
            if position not in vertices:
                vertices[position] = len(vertices) + 1, height
            vertex, previous_height = vertices[position]
            if abs(previous_height - height) > .02:
                raise ValueError(f"terrain seam height differs at {position}")
            grid.append(vertex)
        for row in range(64):
            for column in range(64):
                i = row * 65 + column
                a, b, c, d = grid[i], grid[i + 1], grid[i + 65], grid[i + 66]
                faces.extend(((a, c, b), (b, c, d)))

    with output.open("x", encoding="ascii") as obj:
        obj.write("# WDB terrain only. No object collision, zone boundary, or navmesh.\n")
        for (x, z), (_, y) in vertices.items():
            obj.write(f"v {x} {y} {z}\n")
        for a, b, c in faces:
            obj.write(f"f {a} {b} {c}\n")
    return len(vertices), len(faces)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("world", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("tile", metavar="X,Z", nargs="+", help="WDB chunk key halves")
    args = parser.parse_args()
    try:
        keys = list(dict.fromkeys(tuple(map(int, tile.split(","))) for tile in args.tile))
        with args.world.open("rb") as file, mmap.mmap(
            file.fileno(), 0, access=mmap.ACCESS_READ
        ) as world:
            records = chunk_directory(world)
            tiles = [read_tile(world, records, key) for key in keys]
        vertices, faces = write_terrain(args.output, tiles)
    except (OSError, ValueError, KeyError, struct.error, zlib.error) as error:
        parser.exit(1, f"{error}\n")
    print(f"{len(tiles)} tiles, {vertices} vertices, {faces} faces")


if __name__ == "__main__":
    main()
