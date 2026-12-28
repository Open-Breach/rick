#!/usr/bin/env python3
"""Writes owl.stl, the sample 3D model of the README's screenshot.

An original low-poly owl made for this repository (specs/readme.md,
"Screenshot"), the animal of release 0.7.0: convex blocks put together, in
millimetres, Z up, facing the 3D previewer's default view, which looks
along Y, and sitting on a branch.
Run it to regenerate the file beside it; the output is the same bytes
every time.

    python3 assets/readme/owl.py
"""

import itertools
import math
import pathlib
import struct

EPS = 1e-6


def sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def cross(a, b):
    return (
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    )


def dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def unit(a):
    length = math.sqrt(dot(a, a))
    return (a[0] / length, a[1] / length, a[2] / length)


def hull(points):
    """The triangles of the convex hull of `points`, facing outward."""
    faces = {}
    for i, j, k in itertools.combinations(range(len(points)), 3):
        normal = cross(sub(points[j], points[i]), sub(points[k], points[i]))
        if dot(normal, normal) < EPS:
            continue
        normal = unit(normal)
        sides = [dot(normal, sub(p, points[i])) for p in points]
        if max(sides) > EPS and min(sides) < -EPS:
            continue
        if max(sides) > EPS:
            normal = (-normal[0], -normal[1], -normal[2])
        on_plane = tuple(n for n, side in enumerate(sides) if abs(side) <= EPS)
        faces[on_plane] = normal
    triangles = []
    for on_plane, normal in sorted(faces.items()):
        corners = [points[n] for n in on_plane]
        centre = tuple(sum(c[axis] for c in corners) / len(corners) for axis in range(3))
        u = unit(sub(corners[0], centre))
        v = cross(normal, u)
        corners.sort(key=lambda c: math.atan2(dot(sub(c, centre), v), dot(sub(c, centre), u)))
        for n in range(1, len(corners) - 1):
            triangles.append((normal, corners[0], corners[n], corners[n + 1]))
    return triangles


def box(centre, half, chamfer=0.0):
    """A box, its twelve edges cut at 45 degrees when `chamfer` is set."""
    points = set()
    for sx, sy, sz in itertools.product((-1, 1), repeat=3):
        if chamfer == 0.0:
            points.add((sx * half[0], sy * half[1], sz * half[2]))
            continue
        for axis in range(3):
            corner = [sx * (half[0] - chamfer), sy * (half[1] - chamfer), sz * (half[2] - chamfer)]
            corner[axis] = (sx, sy, sz)[axis] * half[axis]
            points.add(tuple(corner))
    return [(x + centre[0], y + centre[1], z + centre[2]) for x, y, z in sorted(points)]


def frustum(base, base_half, top, top_half):
    """A tapered block between two rectangles parallel to the ground."""
    points = []
    for centre, half in ((base, base_half), (top, top_half)):
        for sx, sy in itertools.product((-1, 1), repeat=2):
            points.append((centre[0] + sx * half[0], centre[1] + sy * half[1], centre[2]))
    return points


def prism(centre, radius, half_depth, sides, axis):
    """A regular prism whose axis is X (0) or Y (1)."""
    points = []
    for n in range(sides):
        angle = math.tau * (n + 0.5) / sides
        a, b = radius * math.cos(angle), radius * math.sin(angle)
        for depth in (-half_depth, half_depth):
            offset = (depth, a, b) if axis == 0 else (a, depth, b)
            points.append((centre[0] + offset[0], centre[1] + offset[1], centre[2] + offset[2]))
    return points


def ball(centre, radius):
    """An icosahedron."""
    phi = (1 + math.sqrt(5)) / 2
    scale = radius / math.sqrt(1 + phi * phi)
    points = []
    for a, b in itertools.product((-1, 1), (-phi, phi)):
        for x, y, z in ((0, a, b), (a, b, 0), (b, 0, a)):
            points.append((centre[0] + x * scale, centre[1] + y * scale, centre[2] + z * scale))
    return points


def owl():
    parts = [
        # The body: round at the belly, narrower at the branch and the neck.
        frustum((0, 0, 8), (8, 7), (0, 0, 20), (14, 12)),
        frustum((0, 0, 20), (14, 12), (0, 1, 33), (11, 10)),
        # The breast, a lighter curve in front of it.
        prism((0, -10, 20), 8.5, 3.5, 8, 1),
        # The head, wider than the neck and cut at every edge.
        box((0, 0, 42), (15, 12, 10.5), 5.0),
        # The tail, hanging down behind the branch.
        frustum((0, 13, -4), (5, 1.5), (0, 8, 16), (7, 3)),
        # The branch it sits on, longer to one side.
        prism((3, 0, 4), 4.2, 27, 7, 0),
        frustum((21, 0, 6), (2.2, 2.2), (26, 0, 17), (1.2, 1.2)),
        # The beak, pointing down and out.
        frustum((0, -16.5, 35), (0.7, 0.7), (0, -12.5, 41), (2.6, 2.0)),
    ]
    for side in (-1, 1):
        # The eyes: a flat disc of feathers, the eye and its pupil.
        parts.append(prism((side * 6.6, -12, 43.5), 6.6, 1.4, 10, 1))
        parts.append(prism((side * 6.2, -13.8, 43.5), 4.2, 1.0, 10, 1))
        parts.append(ball((side * 5.8, -14.8, 43.5), 2.3))
        # The ear tufts, leaning outward.
        parts.append(frustum((side * 9.5, -2, 50), (4.0, 3.0), (side * 14, -1, 60), (0.6, 0.6)))
        # The wings, folded along the body and pointed at the back.
        parts.append(frustum((side * 12, 8, 9), (1.2, 2.5), (side * 14.5, 1, 31), (2.4, 8.5)))
        # Three toes of each foot around the branch.
        for toe in (-1, 0, 1):
            parts.append(box((side * 5 + toe * 2.4, -4.2, 6), (0.9, 1.8, 3.2), 0.6))
    # Centred on the origin, which the default view looks at, and on the
    # ground.
    corners = [p for part in parts for p in part]
    low = [min(p[axis] for p in corners) for axis in range(3)]
    high = [max(p[axis] for p in corners) for axis in range(3)]
    shift = ((low[0] + high[0]) / 2, (low[1] + high[1]) / 2, low[2])
    triangles = []
    for part in parts:
        triangles.extend(hull([sub(p, shift) for p in part]))
    return triangles


def main():
    triangles = owl()
    header = b"owl: an original low-poly model made for Rick (Apache-2.0)"
    data = bytearray(header.ljust(80, b" "))
    data += struct.pack("<I", len(triangles))
    for normal, a, b, c in triangles:
        data += struct.pack("<12fH", *normal, *a, *b, *c, 0)
    path = pathlib.Path(__file__).with_name("owl.stl")
    path.write_bytes(data)
    print(f"{path}: {len(triangles)} triangles, {len(data)} bytes")


if __name__ == "__main__":
    main()
