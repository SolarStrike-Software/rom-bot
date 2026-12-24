"""Compare a builder output with the staged atlas and a repeat build."""

import argparse
import hashlib
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from integrate_shed_bake import parse

FLOORS = ("terrain-refined/fungus-garden.lua", "terrain-refined/millers-ranch-integrated.lua")
MAX_SHIFT = 0.00002  # Covers binary floating-point rounding of five-decimal terrain samples.
DRAWBRIDGE = "silverspring-north-drawbridge"
DRAWBRIDGE_FILE = f"world/areas/{DRAWBRIDGE}.lua"
DRAWBRIDGE_TAG = f',["{DRAWBRIDGE}"]='.encode()
COORDINATE = rb"(?<=[XYZ]=)-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?"


def atlas_files(path):
    return {"catalog.lua", "world/manifest.lua", *FLOORS,
            *(p.relative_to(path).as_posix() for part in ("tiles", "areas")
              for p in (path / "world" / part).glob("*.lua"))}


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").digest()


def split_drawbridge(manifest):
    baseline, tag, bridge = manifest.rpartition(DRAWBRIDGE_TAG)
    if not tag:
        raise ValueError("Missing northern drawbridge in world manifest")
    return baseline + b"}}\n", bridge


def compare(reference, actual, repeat=None, drawbridge_reference=None):
    names = atlas_files(reference)
    if drawbridge_reference:
        names.add(DRAWBRIDGE_FILE)
    if names != atlas_files(actual) or len(list((actual / "world/tiles").glob("*.lua"))) != 1204:
        raise ValueError("Unexpected atlas file coverage")
    if repeat and names != atlas_files(repeat):
        raise ValueError("Repeat build produced different atlas coverage")

    max_shift = vertices = triangles = 0
    for name in sorted(names):
        result = actual / name
        if repeat and digest(result) != digest(repeat / name):
            raise ValueError(f"Repeat build differs: {name}")

        source = reference / name
        if drawbridge_reference and name == DRAWBRIDGE_FILE:
            source = drawbridge_reference / "areas" / Path(name).name
        expected = source.read_bytes().replace(b"\r\n", b"\n")
        generated = result.read_bytes().replace(b"\r\n", b"\n")
        if drawbridge_reference and name == "world/manifest.lua":
            pilot = (drawbridge_reference / "manifest.lua").read_bytes().replace(b"\r\n", b"\n")
            pilot_baseline, expected_bridge = split_drawbridge(pilot)
            generated, actual_bridge = split_drawbridge(generated)
            if pilot_baseline != expected:
                raise ValueError("Drawbridge pilot was staged from a different world manifest")
            if re.sub(COORDINATE, b"#", expected_bridge) != re.sub(COORDINATE, b"#", actual_bridge):
                raise ValueError("Northern drawbridge area metadata differs")
            if any(abs(float(a) - float(b)) > MAX_SHIFT for a, b in
                   zip(re.findall(COORDINATE, expected_bridge), re.findall(COORDINATE, actual_bridge))):
                raise ValueError("Northern drawbridge landing coordinates differ")
        if b"vertices={" not in expected or b"triangles={" not in expected:
            if expected != generated:
                raise ValueError(f"Atlas metadata differs: {name}")
            continue
        ref_vertices, ref_faces = parse(expected)
        new_vertices, new_faces = parse(generated)
        if len(ref_vertices) != len(new_vertices) or ref_faces != new_faces:
            raise ValueError(f"Mesh topology differs: {name}")
        if not ref_vertices or not ref_faces:
            raise ValueError(f"Empty reference mesh: {name}")
        shift = max(abs(old - new) for a, b in zip(ref_vertices, new_vertices) for old, new in zip(a, b))
        if shift > MAX_SHIFT:
            raise ValueError(f"Geometry differs: {name}, displacement {shift}")
        max_shift = max(max_shift, shift)
        vertices += len(new_vertices)
        triangles += len(new_faces)

    manifest = (actual / "world/manifest.lua").read_text()
    seams = manifest.split("},seams={", 1)[1].split("\n},", 1)[0]
    seam_count = sum(row.startswith("{") for row in seams.splitlines())
    print(f"{len(names)} files, 1204 tiles, {vertices} vertices, {triangles} faces, "
          f"{seam_count} seam entries")
    print(f"Reference topology and metadata match; max coordinate difference {max_shift:.9g}")
    if repeat:
        print("All repeat-build file SHA-256 hashes match")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("actual", type=Path)
    parser.add_argument("--repeat", type=Path)
    parser.add_argument("--drawbridge-reference", type=Path, help="World directory from the independent drawbridge bake")
    args = parser.parse_args()
    compare(args.reference, args.actual, args.repeat, args.drawbridge_reference)
