"""Export native v2 pathfinding node bounds from selected Runes of Magic world tiles."""

import argparse
import json
import math
import mmap
import struct
import zlib
from pathlib import Path


WORLD_GUID = bytes.fromhex("b4b99c310046b94c22206da31ddf59d0")
GRAPH_GUID = bytes.fromhex("58f327b55741535d42cdb3aecc762021")
NODE = struct.Struct("<I6f")
BOUNDS = struct.Struct("<6f")


class UnsupportedGraphFormat(ValueError):
    pass


def graph_records(world):
    if world[:16] != WORLD_GUID:
        raise ValueError("unrecognized WDB signature")
    _, count, capacity = struct.unpack_from("<III", world, 16)
    if not 1 <= count <= capacity or 28 + count * 272 > len(world):
        raise ValueError("invalid WDB directory size")
    for index in range(count):
        offset = 28 + 272 * index
        name = world[offset:offset + 256].split(b"\0", 1)[0]
        if name != b"pathds_graphs":
            continue
        key_size, start, rows, slots = struct.unpack_from("<4I", world, offset + 256)
        if key_size != 4 or rows > slots or start + 16 * slots > len(world):
            raise ValueError("invalid pathds_graphs directory")
        records = {}
        for key, offset, size, _ in struct.iter_unpack("<4I", world[start:start + 16 * rows]):
            if key in records or not size or offset + size > len(world):
                raise ValueError(f"invalid graph record {key:#x}")
            records[key] = (offset, size)
        return records
    raise ValueError("missing pathds_graphs directory")


def read_graph(world, graph_key, record):
    offset, size = record
    graph = world[offset:offset + size]
    if graph[:2] == b"x\x9c":
        stream = zlib.decompressobj()
        compressed = graph
        graph = stream.decompress(compressed, 4 * 1024 * 1024)
        if stream.unconsumed_tail or not (
            stream.eof or compressed.endswith(b"\0\0\xff\xff")
        ):
            raise ValueError(f"incomplete graph payload {graph_key:#x}")
    if graph[:16] != GRAPH_GUID or struct.unpack_from("<I", graph, 16)[0] != 2:
        raise UnsupportedGraphFormat(f"unsupported graph format {graph_key:#x}")

    # Most v2 records have an empty property container at offset 49.
    # One installed record omits its final field and starts four bytes earlier.
    for header in (49, 45):
        key, count = struct.unpack_from("<2I", graph, header)
        start = header + 8
        end = start + count * NODE.size
        if key == graph_key and end + BOUNDS.size == len(graph):
            break
    else:
        raise ValueError(f"invalid node table {graph_key:#x}")

    bounds = BOUNDS.unpack_from(graph, end)
    nodes = []
    for node_id, *box in NODE.iter_unpack(graph[start:end]):
        if not (
            all(map(math.isfinite, box))
            and all(box[i] <= box[i + 3] for i in range(3))
        ):
            raise ValueError(f"invalid node bounds {graph_key:#x}/{node_id}")
        nodes.append([node_id, *box])
    return {"key": f"{graph_key:#x}", "bounds": bounds, "nodes": nodes}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("world", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("graph", nargs="+", type=lambda text: int(text, 0))
    args = parser.parse_args()
    try:
        with args.world.open("rb") as source, mmap.mmap(
            source.fileno(), 0, access=mmap.ACCESS_READ
        ) as world:
            records = graph_records(world)
            graphs = [read_graph(world, key, records[key]) for key in dict.fromkeys(args.graph)]
        with args.output.open("x", encoding="utf-8") as output:
            json.dump(
                {
                    "format": "wdb-pathds-node-bounds-v2",
                    "axes": "minX,minY,minZ,maxX,maxY,maxZ",
                    "nodeFields": "id,minX,minY,minZ,maxX,maxY,maxZ",
                    "graphs": graphs,
                },
                output,
                allow_nan=False,
            )
            output.write("\n")
    except (OSError, ValueError, KeyError, struct.error, zlib.error) as error:
        parser.exit(1, f"{error}\n")
    print(f"{len(graphs)} graphs, {sum(len(graph['nodes']) for graph in graphs)} nodes")


if __name__ == "__main__":
    main()
