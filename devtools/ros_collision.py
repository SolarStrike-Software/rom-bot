"""Read the indexed collision meshes embedded in supported ROS assets."""

import math
import re
import struct


MODEL = bytes.fromhex("5e3486c7994d16950d0810a248abc959")
COLLISION = bytes.fromhex("fbbcf344e54d73cb35f65b9c7ba04a65")
MESH = bytes.fromhex("4860c6a84741232dc53a0dab002781d4")
MORPH = bytes.fromhex("9c092a3bac491eaf665c3b893bce0172")


def transform(point, placement):
    sx, sy, sz, qx, qy, qz, qw, px, py, pz = placement
    x, y, z = (point[0] * sx, point[1] * sy, point[2] * sz)
    a = 2 * (qy * z - qz * y)
    b = 2 * (qz * x - qx * z)
    c = 2 * (qx * y - qy * x)
    return (
        px + x + qw * a + qy * c - qz * b,
        py + y + qw * b + qz * a - qx * c,
        pz + z + qw * c + qx * b - qy * a,
    )


def model_transform(asset, before):
    node = asset.rfind(MODEL, 0, before)
    if node < 0 or node + 28 > before:
        raise ValueError("mesh without its model header")
    version, name_length = struct.unpack_from("<2I", asset, node + 16)
    wrapper = MODEL + struct.pack("<2I", 0xffffffff, 3)
    if version == 1 and node >= len(wrapper) and asset[node-len(wrapper):node] == wrapper:
        # Older unnamed models store the transform immediately after their version.
        if node + 60 > before:
            raise ValueError("truncated unnamed model transform")
        return b"", struct.unpack_from("<10f", asset, node + 20)
    name_start = node + 24
    transform_start = name_start + name_length + (0 if version == 1 else 4)
    if transform_start + 40 > before:
        raise ValueError("truncated model transform")
    label = asset[name_start:name_start + name_length].split(b"\0", 1)[0]
    return label, struct.unpack_from("<10f", asset, transform_start)


def read_collision_meshes(asset, placement):
    for marker in re.finditer(re.escape(COLLISION), asset):
        start = marker.start()
        if start + 60 > len(asset):
            raise ValueError("truncated collision mesh header")
        label, local = model_transform(asset, start)
        version = struct.unpack_from("<I", asset, start + 16)[0]
        bounds = struct.unpack_from("<6f", asset, start + 20)
        vertex_count, face_count = struct.unpack_from("<2I", asset, start + 44)
        vertex_start = start + 60
        vertex_end = vertex_start + vertex_count * 12
        index_start = vertex_end + face_count * 4  # Per-face flags precede the indices.
        index_end = index_start + face_count * 6
        if version != 1 or not 0 < vertex_count <= 65536 or not face_count or index_end > len(asset):
            raise ValueError("unsupported collision mesh layout")
        points = list(struct.iter_unpack("<3f", asset[vertex_start:vertex_end]))
        faces = list(struct.iter_unpack("<3H", asset[index_start:index_end]))
        if not all(
            math.isfinite(v) and bounds[i] - .05 <= v <= bounds[i + 3] + .05
            for point in points for i, v in enumerate(point)
        ) or any(max(face) >= vertex_count for face in faces):
            raise ValueError("invalid collision vertex or face index")
        yield label, [transform(transform(point, local), placement) for point in points], faces


def read_render_meshes(asset):
    """Read indexed triangle-list geometry for navigation candidates without collision records."""
    for match in re.finditer(re.escape(MESH), asset):
        at = match.start()
        if at + 44 > len(asset):
            raise ValueError("truncated render mesh header")
        marker, version, primitive, fmt, count, triangles, streams = struct.unpack_from("<7I", asset, at + 16)
        if marker != 0xffffffff or version != 3 or primitive != 0 or fmt not in (9, 41) or streams != 1:
            continue
        indices = at + 44
        morph = indices + 6 * triangles
        begin = morph + 36
        end = begin + 12 * count
        if not (0 < count <= 65536 and triangles and end <= len(asset) and asset[morph:morph+16] == MORPH):
            raise ValueError("invalid render mesh counts or morph target")
        vertex_header = struct.unpack_from("<5I", asset, morph + 16)
        if vertex_header[:4] != (0xffffffff, 2, fmt, count) or vertex_header[4] not in (0, 1, 2):
            raise ValueError("invalid render mesh vertex stream")
        label, local = model_transform(asset, at)
        points = list(struct.iter_unpack("<3f", asset[begin:end]))
        faces = list(struct.iter_unpack("<3H", asset[indices:morph]))
        if not all(math.isfinite(v) for p in points for v in p) or any(max(t) >= count for t in faces):
            raise ValueError("invalid render vertex or face index")
        yield label, [transform(p, local) for p in points], faces
