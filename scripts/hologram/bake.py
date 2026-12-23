import base64
from math import cos, pi, sin, sqrt
from pathlib import Path
from runpy import run_path
import struct
import sys
import bpy
from mathutils.bvhtree import BVHTree


surfaces = ('dull', 'metal', 'chrome', 'rubber', 'glass', 'lamp', 'wood', 'stone', 'plastic', 'snow', 'paint')
distances = {'chalet': 1.2, 'tug': .55, 'fastback': .45, 'beacon': .75}
source = Path(__file__).resolve().parent
destination = source.parents[1] / 'web-dashboard' / 'hologram' / 'worlds' / 'sculptures'
samples = 32
hemisphere = []
for index in range(samples):
    a = index*pi*(3-sqrt(5))
    r = sqrt((index+.5)/samples)
    hemisphere.append((r*cos(a), r*sin(a), sqrt(1-r*r)))


def visibility(tree, p, n, radius):
    tangent = n.orthogonal().normalized()
    bitangent = n.cross(tangent)
    start = p + (.0012*radius)*n
    occlusion = 0
    for x, y, z in hemisphere:
        hit = tree.ray_cast(start, x*tangent+y*bitangent+z*n, radius)[3]
        if hit is not None:
            occlusion += (1-hit/radius)**2
    return min(255, max(0, round(255*(1-occlusion/samples))))


def encode_normal(n):
    x, y, z = n
    scale = max(1e-12, abs(x)+abs(y)+abs(z))
    x /= scale
    y /= scale
    if z < 0:
        x, y = (1 if x >= 0 else -1)*(1-abs(y)), (1 if y >= 0 else -1)*(1-abs(x))
    return round(127*x), round(127*y)


def order_components(name, points, faces, corners, palette):
    parents = list(range(len(points)))

    def find(i):
        while parents[i] != i:
            parents[i] = parents[parents[i]]
            i = parents[i]
        return i

    for a, b, c in faces:
        parents[find(c)] = parents[find(b)] = find(a)
    parts = {}
    for i, (a, b, c) in enumerate(faces):
        parts.setdefault(find(a), []).append(i)
    finishes = list(palette)

    def prominence(indices):
        projected = 0
        for i in indices:
            a, b, c = (points[j] for j in faces[i])
            projected += (b-a).cross(c-a).length
        surface = finishes[corners[indices[0]*3][2]][3]
        weight = 3 if surface in (4, 5, 9, 10) else 1
        return projected*weight/len(indices)**.57

    ordered = []
    limit = {'tug': 9400, 'chalet': 5540, 'fastback': 8700, 'beacon': 12500}[name]
    low = 0
    for indices in sorted(parts.values(), key=prominence, reverse=True):
        for i in indices:
            ordered.extend(corners[i*3:i*3+3])
        if len(ordered) <= limit*3:
            low = len(ordered)
    return ordered, low


def sculpt(name):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    run_path(str(source / (name+'.py')))['build']()
    bpy.context.view_layer.update()
    points, faces, corners, palette = [], [], [], {}
    for obj in sorted(bpy.context.scene.objects, key=lambda o: o.name):
        if obj.type != 'MESH' or len(obj.modifiers):
            raise ValueError(f'Unbaked object {obj.name}')
        transform = obj.matrix_world
        normals = transform.inverted().transposed().to_3x3()
        reverse = transform.to_3x3().determinant() < 0
        mesh = obj.data
        offset = len(points)
        points.extend(transform @ v.co for v in mesh.vertices)
        paint = obj['paint']
        surface = surfaces.index(obj['surface'])
        coat = (paint >> 16, (paint >> 8) & 255, paint & 255, surface, obj.get('tag', 0))
        material = palette.setdefault(coat, len(palette))
        mesh.calc_loop_triangles()
        for tri in mesh.loop_triangles:
            winding = tuple(zip(tri.vertices, tri.loops))
            if reverse:
                winding = winding[::-1]
            face = tuple(offset+i for i, _ in winding)
            a, b, c = [points[i] for i in face]
            if (b-a).cross(c-a).length_squared < 1e-17:
                continue
            faces.append(face)
            for i, loop in winding:
                n = (normals @ mesh.corner_normals[loop].vector).normalized()
                corners.append((offset+i, n, material))
    corners, low = order_components(name, points, faces, corners, palette)
    tree = BVHTree.FromPolygons(points, faces, all_triangles=True)
    vertices, records, indices = {}, bytearray(), bytearray()
    for i, n, material in corners:
        p = points[i]
        key = (*[round(v*4096) for v in p], *encode_normal(n), material)
        index = vertices.get(key)
        if index is None:
            index = vertices[key] = len(vertices)
            ao = visibility(tree, p, n, distances.get(name, .82))
            records.extend(struct.pack('<hhhbbHB', *key, ao))
        indices.extend(struct.pack('<H', index))
    header = struct.pack('<HHI', len(vertices), len(palette), low)
    shades = b''.join(bytes(coat) for coat in palette)
    data = base64.b64encode(header + shades + records + indices).decode('ascii')
    output = destination / (name+'.js')
    output.write_text(f"export const {name} = '{data}';\n")
    print(name, low//3, 'far', len(faces), 'triangles', len(vertices), 'vertices', len(palette), 'finishes', len(data), 'bytes')


destination.mkdir(exist_ok=True)
if '--' in sys.argv:
    for model in sys.argv[sys.argv.index('--') + 1:]:
        sculpt(model)
else:
    for model in sorted(distances):
        sculpt(model)
