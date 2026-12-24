"""Package the shed and vase-box carve with the provisional Howling Mountains bake."""

import argparse
import csv
import json
from pathlib import Path
import re
import zipfile

from repair_logar_tree import lua_point, project


GROUND = "tiles/97-78.lua"
CARVE = "tiles/96-78.lua"
SHED = "areas/logar-shed.lua"


def parse(data):
    vertices, faces = data.split(b"triangles={")
    return (
        [tuple(map(float, p)) for p in re.findall(rb"X=([^,]+),Y=([^,]+),Z=([^}]+)", vertices)],
        [tuple(map(int, f)) for f in re.findall(rb"\{(\d+),(\d+),(\d+)\}", faces)],
    )


def sample(row):
    return tuple(float(row[axis]) for axis in "xyz")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("pilot", type=Path)
    parser.add_argument("survey", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()

    with args.survey.open(newline="") as trace:
        rows = list(csv.DictReader(trace))
    shed = (args.pilot / "shed-floor.lua").read_bytes()
    carve = (args.pilot / "96-78-vase-box.lua").read_bytes()
    with zipfile.ZipFile(args.archive) as base:
        ground = base.read(GROUND)
        outdoor_mesh, shed_mesh = parse(ground), parse(shed)
        doorstep = sample(rows[9])
        outside = project(*outdoor_mesh, sample(rows[0]), .5)
        outdoor_portal = project(*outdoor_mesh, doorstep, .5)
        shed_portal = project(*shed_mesh, doorstep, .5)
        inside = project(*shed_mesh, sample(rows[12]), .5)
        if not all((outside, outdoor_portal, shed_portal, inside)):
            raise ValueError("Expected doorway trace did not project to both surfaces")
        if abs(outdoor_portal[1] - shed_portal[1]) > .02:
            raise ValueError("Doorway transfer elevations disagree")
        connection = {"from": GROUND, "to": SHED, "from_xyz": outdoor_portal,
                      "to_xyz": shed_portal, "bidirectional": True}

        args.output.mkdir()
        path = args.output / "howling-map-sheet-shed.zip"
        with zipfile.ZipFile(path, "x", zipfile.ZIP_DEFLATED, 1) as archive:
            for name in base.namelist():
                archive.writestr(name, carve if name == CARVE else base.read(name))
            archive.writestr(SHED, shed)
            archive.writestr("areas/logar-shed-transfer.json", json.dumps(connection, indent=2))

    # Load the exact packaged members for the two queries without modifying the bake.
    with zipfile.ZipFile(path) as archive:
        (args.output / "outdoor.lua").write_bytes(archive.read(GROUND))
        (args.output / "shed.lua").write_bytes(archive.read(SHED))
    with (args.output / "verify_transfer.lua").open("x", encoding="ascii") as test:
        test.write('dofile("navigation.lua")\nlocal ground,shed=dofile(arg[1]),dofile(arg[2])\n')
        test.write("local outside, groundPortal, shedPortal, inside = "
                   + ", ".join(map(lua_point, (outside, outdoor_portal, shed_portal, inside))) + "\n")
        test.write("""
local function check(mesh, a, b)
    local path, reason = findNavigationPath(mesh, a, b)
    assert(path and path[#path] == b, reason)
end
assert(groundPortal.X == shedPortal.X and groundPortal.Z == shedPortal.Z)
assert(math.abs(groundPortal.Y - shedPortal.Y) < .02)
check(ground, outside, groundPortal)
check(shed, shedPortal, inside)
check(shed, inside, shedPortal)
check(ground, groundPortal, outside)
print("Four doorway transfer legs passed")
""")


if __name__ == "__main__":
    main()
