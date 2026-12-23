from math import atan2, cos, hypot, pi, sin, tau
from random import Random

import bpy
from mathutils import Vector


IRON = 0x292932
GUNMETAL = 0x41404A
BRASS = 0xCE9144
BRONZE = 0x8F5D32
COPPER = 0x854634
VERDIGRIS = 0x3E595C
OAK = 0x693824
TEAK = 0x99502A
TRIM = 0xF5DFBC
MORTAR = 0xE4D6C1
LIME = (0xEEDDCA, 0xF8E8D4, 0xE9DBC8, 0xF5E4C9, 0xEDDFC9, 0xE5D5BC)
SLATE = (0x4F3530, 0x563934, 0x734538, 0x663B30, 0x674134, 0x50332B)
GRANITE = (0x807877, 0x998C81, 0x776F6C, 0xAAA095, 0x928277)
AMBER = (0xFFB762, 0xFFC36B, 0xFFAC4D)
PAIR = (-1, 1)
RECT = ((-1, -1), (1, -1), (1, 1), (-1, 1))
DECK = 4.88
COTTAGE = (-2.5, .28)
GABLE = 1.13


def polar(a, y, r):
    return sin(a)*r, y, cos(a)*r


def radius(y):
    return .875-.058*y


class Beacon:
    def __init__(self):
        self.rng = Random(1874)
        self.parts = {}
        self.frame('Tower')

    def frame(self, name, x=0, z=0, angle=0, on_shaft=False):
        self.name = name
        self.on_shaft = on_shaft
        self.x, self.z = x, z
        self.c, self.s = cos(angle), sin(angle)

    def loft(self, rings, color, surface='metal', smooth=False, loop=False, tag=0):
        points, faces, curved = self.parts.setdefault((self.name, color, surface, tag), ([], [], []))
        base = len(points)
        n = len(rings[0])
        for ring in rings:
            for x, y, z in ring:
                if self.on_shaft:
                    z += radius(y)
                points.append((self.x+self.c*x+self.s*z, y, self.z-self.s*x+self.c*z))
        last = len(points)-n
        if not loop:
            faces.extend((tuple(reversed(range(base, base+n))), tuple(range(last, last+n))))
        for start in range(base, last+int(loop)*n, n):
            end = base if start == last else start+n
            if smooth:
                curved.extend(range(len(faces), len(faces)+n))
            for i in range(n):
                j = (i+1) % n
                faces.append((start+i, start+j, end+j, end+i))

    def link(self):
        for (name, color, surface, tag), (points, faces, curved) in self.parts.items():
            mesh = bpy.data.meshes.new(f'{name} {surface} {color:06x}')
            mesh.from_pydata(points, [], faces)
            for index in curved:
                mesh.polygons[index].use_smooth = True
            mesh.update()
            obj = bpy.data.objects.new(mesh.name, mesh)
            obj['paint'] = color
            obj['surface'] = surface
            obj['tag'] = tag
            bpy.context.collection.objects.link(obj)

    def box(self, x, y, z, w, h, d, color, surface='wood'):
        self.loft([[(x+s*w/2, y+t*h/2, z+u*d/2) for s, t in RECT] for u in PAIR], color, surface)

    def bar(self, p, q, w, d, color, surface='metal'):
        a, b = Vector(p), Vector(q)
        axis = (b-a).normalized()
        vector = Vector((0, 1, 0)) if abs(axis.y) < .995 else Vector((0, 0, 1))
        u = vector.cross(axis).normalized()*w/2
        v = axis.cross(u).normalized()*d/2
        self.loft([[end+s*u+t*v for s, t in RECT] for end in (a, b)], color, surface)

    def lathe(self, profile, color, n=32, surface='metal', x=0, z=0, smooth=True, tag=0):
        self.loft([[(x+r*sin(i*tau/n), y, z+r*cos(i*tau/n)) for i in range(n)]
                   for y, r in profile], color, surface, smooth, tag=tag)

    def hoop(self, y, r, h, w, color, n=40, surface='metal'):
        self.loft([[polar(a*tau/n, y+s*h/2, r+t*w/2) for s, t in RECT]
                   for a in range(n)], color, surface, loop=True)

    def sector(self, a, b, bottom, top, inside, outside, color, surface='metal', count=1):
        self.loft([[polar(a+(b-a)*i/count, y, r)
                    for y, r in ((bottom, inside), (top, inside), (top, outside), (bottom, outside))]
                   for i in range(count+1)], color, surface)

    def masonry(self):
        self.lathe([(0, .91), (.135, .91), (.19, .87)], 0x8B8176, 48, 'stone')
        self.lathe([(.168, .885), (.202, .897), (.245, .875)], TRIM, 48, 'stone')
        courses = []
        for i in range(29):
            y = .21+i*(4.56/28)
            courses.append((y, radius(y)-self.rng.uniform(0, .002)))
        self.lathe(courses, MORTAR, 64, 'stone', tag=3)
        self.lathe([(4.713, .605), (4.754, .64), (4.785, .64)], TRIM, 48, 'stone')
        self.lathe([(4.77, .629), (4.82, .678), (DECK, .678)], IRON, 48)

    def window(self, x, y, z, w, h, stone=False):
        trim = TRIM if stone else 0xE6C79D
        self.box(x, y, z-.027, w+.086, h+.09, .098, 0x564238)
        self.box(x, y, z+.024, w, h, .017, self.rng.choice(AMBER), 'lamp')
        for s in PAIR:
            self.box(x+s*(w/2+.015), y, z+.028, .032, h+.065, .052, OAK)
            self.box(x+s*(w/2+.042), y, z+.02, .024, h+.09, .068, trim, 'stone' if stone else 'wood')
            self.box(x, y+s*(h/2+.014), z+.031, w+.032, .03, .048, OAK)
            self.box(x, y+s*(h/2+.041), z+.02, w+.144, .034, .111, trim, 'stone' if stone else 'wood')
        if stone:
            self.loft([[(x+s*w*.17, y+h/2+.024, depth) for s in PAIR]
                       + [(x-s*w*.214, y+h/2+.085, depth) for s in PAIR]
                       for depth in (z-.037, z+.084)], 0xCEB18D, 'stone')
        self.box(x, y, z+.039, .014, h, .02, BRONZE, 'metal')
        self.box(x, y+.039, z+.04, w, .016, .024, OAK)
        self.box(x, y-h/2-.061, z+.03, w+.11, .022, .079, 0x9D7F64, 'stone')

    def door(self, z):
        self.box(0, .383, z-.025, .44, .746, .13, 0x3E2721)
        self.box(0, .392, z+.04, .324, .66, .025, TEAK)
        for s in PAIR:
            self.box(s*.19, .405, z+.05, .043, .698, .074, TRIM)
            self.box(s*.08, .227, z+.055, .115, .241, .02, OAK)
            self.box(s*.08, .227, z+.068, .089, .207, .015, TEAK)
            self.box(s*.075, .55, z+.056, .124, .242, .016, 0xFFAF52, 'lamp')
            self.box(0, .55+s*.047, z+.068, .297, .014, .012, OAK)
        self.box(0, .773, z+.045, .491, .057, .128, TRIM)
        self.box(.132, .377, z+.077, .028, .071, .024, BRASS, 'metal')
        self.box(0, .043, z+.095, .497, .086, .251, 0xADA194, 'stone')

    def apertures(self):
        self.frame('Tower', angle=-.68, on_shaft=True)
        self.door(.007)
        for a, y in ((.56, 1.94), (.6, 3.96), (2.5, 1.32), (3.77, 2.96), (4.23, 3.65)):
            self.frame('Tower', angle=a, on_shaft=True)
            self.window(0, y, -.009, .201, .442, True)

    def stairs(self):
        self.frame('Stair')
        count = 60
        rise = DECK/count
        start, end = -4.857, 3.99
        run = (end-start)/count
        for i in range(count):
            a = start+run*i
            y = rise*(i+1)
            r = radius(y)
            self.sector(a, a+run+.003, y-.043, y, r-.038, r+.356, GUNMETAL)
            self.sector(a-.005, a+.018, y-.025, y+.005, r+.012, r+.36, BRONZE)
            if i % 3 == 2:
                self.bar(polar(a, y-.224, r-.004), polar(a, y-.03, r+.324), .032, .036, IRON)
            x, _, z = polar(a, y, r+.329)
            if i % 2 == 0:
                self.box(x, y+.159, z, .029, .42, .029, IRON, 'paint')
                self.lathe([(y-.014, .026), (y+.037, .026)], BRONZE, 6, x=x, z=z)
            else:
                self.lathe([(y-.05, .011), (y+.369, .011)], IRON, 6, x=x, z=z)
        for offset, radius_offset, h, depth, color in (
            (-.043, .313, .076, .033, IRON), (.2, .329, .018, .017, GUNMETAL),
            (.372, .329, .027, .03, BRASS)
        ):
            self.loft([[polar(start+i*run, (i+1)*rise+offset+s*h/2,
                              radius((i+1)*rise)+radius_offset+t*depth/2) for s, t in RECT]
                       for i in range(count+1)], color)
        self.bar(polar(end, DECK-.042, .914), polar(end, DECK+.46, .914), .031, .031, IRON)
        self.bar(polar(end, DECK+.45, .914), polar(end, DECK+.45, 1.038), .031, .031, BRASS)

    def gallery(self):
        self.frame('Gallery')
        self.sector(3.99, tau+2.46, DECK-.097, DECK, .631, 1.073, IRON, count=32)
        self.sector(2.46, 3.99, DECK-.097, DECK, .988, 1.073, IRON, count=11)
        self.hoop(DECK-.089, 1.076, .033, .038, BRONZE, 48)
        self.hoop(DECK-.014, 1.072, .036, .051, GUNMETAL, 48)
        for i in range(24):
            a = (i+.5)*tau/24
            x, _, z = polar(a, DECK, 1.046)
            self.box(x, 5.082, z, .034, .432, .034, IRON, 'paint')
            self.lathe([(5.244, .024), (5.303, .024)], BRASS, 6, x=x, z=z)
            if i % 2 == 0 and not 2.05 < a < 4.18:
                self.bar(polar(a, 4.471, .582), polar(a, 4.819, 1.027), .058, .063, IRON)
                self.bar(polar(a, 4.431, .612), polar(a, 4.79, .612), .082, .056, BRONZE)
        self.hoop(5.076, 1.046, .023, .024, GUNMETAL, 48)
        self.hoop(5.288, 1.046, .033, .039, BRASS, 48)

    def lantern(self):
        self.frame('Lantern')
        self.lathe([(4.869, .725), (4.93, .725), (4.974, .681), (5.325, .681)], IRON, 36)
        self.lathe([(4.944, .696), (4.992, .696)], BRONZE, 36)
        self.lathe([(5.302, .712), (5.365, .722), (5.39, .684)], COPPER, 36)
        self.lathe([(5.35, .729), (5.372, .729)], BRASS, 36)
        for i in range(12):
            a = (i+.5)*tau/12
            x, _, z = polar(a, 0, .65)
            self.box(x, 5.795, z, .048, .87, .056, IRON, 'paint')
            self.bar(polar(a, 5.43, .663), polar(a, 6.18, .663), .014, .014, BRASS)
            self.lathe([(5.374, .045), (5.442, .035)], BRASS, 8, x=x, z=z)
            self.lathe([(6.139, .031), (6.21, .052)], BRONZE, 8, x=x, z=z)
            self.bar(polar(a, 4.976, .682), polar(a, 5.32, .682), .03, .036, GUNMETAL)
            self.sector(a+.036, a+tau/12-.036, 5.387, 5.49, .637, .654, 0xBD7535, 'glass')
            self.sector(a+.036, a+tau/12-.036, 6.095, 6.186, .637, .654, 0xFFBA69, 'glass')
        self.hoop(5.492, .649, .019, .028, BRONZE, 24)
        self.hoop(6.096, .649, .019, .028, BRASS, 24)
        self.lathe([(5.382, .228), (5.443, .228), (5.487, .151), (5.531, .151)], BRONZE, 20)
        self.lathe([(6.053, .175), (6.1, .175), (6.15, .12), (6.22, .12)], BRASS, 20)
        self.lathe([(6.17, .686), (6.212, .777), (6.242, .814)], BRONZE, 36)
        self.lathe([(6.222, .822), (6.252, .822)], BRASS, 36)
        dome = [(6.244, .803), (6.295, .692), (6.439, .603), (6.59, .455),
                (6.697, .23), (6.74, .098)]
        self.lathe(dome, VERDIGRIS, 36)
        for i in range(12):
            a = (i+.5)*tau/12
            self.loft([[polar(a+s*.012/r, y+t*.012, r+t*.009) for s, t in RECT]
                       for y, r in reversed(dome)], COPPER)
        self.lathe([(6.708, .154), (6.755, .154), (6.773, .074), (6.826, .074)], COPPER, 12, 'paint')
        self.lathe([(6.779, .079), (6.818, .096), (6.85, .072),
                    (6.876, .031)], GUNMETAL, 12, 'paint')
        self.lathe([(6.855, .043), (6.899, .022), (6.95, .007)], BRASS, 12)

    def optic(self):
        self.frame('Optic')
        self.lathe([(5.505, .185), (5.58, .264), (5.729, .308), (5.851, .308),
                    (6, .264), (6.075, .185)], 0xFFCE69, 24, 'lamp', tag=1)
        for i in range(4):
            y = .083+i*.052
            r = (.324, .311, .295, .262)[i]
            for s in PAIR:
                self.lathe([(5.79+s*y-.025, r-.049), (5.79+s*y, r),
                            (5.79+s*y+.025, r-.049)], 0xFFF3BB, 20, 'lamp', tag=1)
        for i in range(4):
            self.frame('Optic', angle=i*pi/2)
            for r, z, color in ((.21, .306, 0xEB8536), (.184, .33, 0xFFB545),
                                (.143, .347, 0xFFD671), (.101, .36, 0xFFE997), (.064, .366, 0xFFFBD6)):
                self.loft([[(rr*cos(j*tau/24), 5.79+rr*sin(j*tau/24), depth) for j in range(24)]
                           for depth, rr in ((z-.052, r), (z-.019, r), (z, r-.018))],
                          color, 'lamp', True, tag=1)

    def clapboards(self, depth, length, gable):
        for row in range(17 if gable else 10):
            low = .128+row*.069
            high = low+.067
            self.loft([[(s*min(length, (1.33-y)/.837), y, z)
                        for s, y in ((-1, low), (1, low), (1, high), (-1, high))]
                       for z in (depth-.044, depth+.015)], self.rng.choice(LIME), 'wood')
            self.box(0, low+.006, depth+.016, min(length, (1.33-low)/.837)*2, .011,
                     .009, TRIM)
        for s in PAIR:
            self.box(s*(length-.017), .47, depth+.017, .054, .707, .041, TRIM)
        self.box(0, .135, depth+.021, 2*length+.024, .046, .051, 0xAD9984)

    def cottage(self):
        self.frame('Cottage', *COTTAGE, GABLE)
        self.box(0, .076, 0, 1.204, .152, 2.02, 0x655B56, 'stone')
        self.loft([[(-.57, .129, z), (.57, .129, z), (.57, .851, z),
                    (0, 1.327, z), (-.57, .851, z)] for z in (-.974, .974)], 0xAD9A86, 'wood')
        for side in range(4):
            self.frame('Cottage', *COTTAGE, GABLE+side*pi/2)
            gable = side % 2 == 0
            depth, length, count = (.98, .582, 6) if gable else (.576, .987, 10)
            for i in range(count):
                self.box(((2*i+1)/count-1)*length, .057, depth+.022, 2*length/count-.005,
                         .112, .06, self.rng.choice(GRANITE), 'stone')
            self.clapboards(depth, length, gable)
            if gable:
                if side == 0:
                    self.door(1.003)
                    self.box(.343, .618, 1.03, .056, .189, .079, IRON, 'metal')
                    self.lantern_post(.343, .518, 1.105)
                else:
                    self.window(0, .47, depth+.023, .274, .377)
                self.box(0, 1.019, depth+.029, .193, .227, .036, TRIM)
                self.box(0, 1.019, depth+.049, .15, .197, .033, 0x30242A)
                for k in range(6):
                    self.box(0, .938+.031*k, depth+.069, .133, .014, .029, OAK)
            else:
                for s in PAIR:
                    self.window(s*.456, .466, depth+.02, .219, .371)
                self.box(0, .792, depth+.03, 2.079, .048, .079, OAK)
                for i in range(8):
                    self.box(-.91+i*.26, .753, depth+.041, .047, .054, .059, 0xAE754E)
        self.frame('Cottage', *COTTAGE, GABLE)
        self.roof()
        self.fit_cottage()

    def fit_cottage(self):
        c, s = cos(GABLE), sin(GABLE)
        cx, cz = COTTAGE
        meshes = [verts for (name, *_), (verts, _, _) in self.parts.items() if name == 'Cottage']
        for verts in meshes:
            verts[:] = [(c*(x-cx)-s*(z-cz), y, s*(x-cx)+c*(z-cz)) for x, y, z in verts]
        u, _, v = zip(*(p for verts in meshes for p in verts))
        sx, sz = 1.3/(max(u)-min(u)), 2.15/(max(v)-min(v))
        ox, oz = (max(u)+min(u))/2, (max(v)+min(v))/2
        for verts in meshes:
            for i, (x, y, z) in enumerate(verts):
                x, z = (x-ox)*sx, (z-oz)*sz
                verts[i] = (cx+c*x+s*z, y, cz-s*x+c*z)

    def roof(self):
        for s in PAIR:
            self.loft([[(s*x, 1.331-.837*x+dy, z*s)
                        for x, dy in ((0, -.041), (.65, -.041), (.65, .019), (0, .019))]
                       for z in (-1.065, 1.065)], 0x422B27, 'wood')
            for t in PAIR:
                self.bar((s*.65, .765, t*1.063), (0, 1.31, t*1.063), .038, .058, OAK, 'wood')
                self.bar((s*.604, .788, t*1.029), (0, 1.294, t*1.029), .028, .034, TRIM, 'wood')
            for row in range(9):
                left = -1.075
                while left < 1.074:
                    right = left+self.rng.uniform(.12, .183)
                    if row % 2 and left == -1.075:
                        right = left+.07
                    if right > .994:
                        right = 1.075
                    edge = .65*(row+1)/9
                    rise = self.rng.uniform(.031, .041)
                    self.loft([[(s*x, 1.331-.837*x+dy, z*s)
                                for x, dy in ((edge-.076, .007), (edge, .007),
                                              (edge, rise), (edge-.076, .023))]
                               for z in (left+.001, right-.001)], self.rng.choice(SLATE), 'stone')
                    left = right
        for i in range(12):
            self.loft([[(-.056, 1.339, z), (0, 1.306, z), (.056, 1.339, z), (0, 1.394, z)]
                       for z in (-1.075+2.15*i/12, -1.078+2.15*(i+1)/12)],
                      self.rng.choice(SLATE), 'stone')
        x, z = -.278, -.586
        self.box(x, 1.217, z, .183, .37, .22, MORTAR, 'stone')
        for i in range(6):
            for s in PAIR:
                a, b = (0, s*.058) if i % 2 == 0 else (s*.048, 0)
                self.box(x+a, 1.093+.054*i, z+b, .19 if not a else .092, .05,
                         .112 if b else .228, self.rng.choice((0x9C5038, 0xB26142, 0x91432D)), 'stone')
        self.box(x, 1.411, z, .252, .045, .286, 0x88503C, 'stone')
        self.box(x, 1.438, z, .219, .02, .256, 0xBD8060, 'stone')
        self.box(x, 1.446, z, .149, .008, .186, IRON, 'stone')

    def lantern_post(self, x, y, z):
        self.lathe([(y, .053), (y+.036, .069)], IRON, 8, x=x, z=z)
        self.lathe([(y+.029, .055), (y+.158, .067)], 0xFFC973, 8, 'lamp', x, z)
        for k in range(4):
            dx, _, dz = polar((k+.5)*pi/2, 0, .061)
            self.box(x+dx, y+.097, z+dz, .01, .132, .01, BRONZE, 'metal')
        self.lathe([(y+.153, .081), (y+.176, .081), (y+.214, .021), (y+.232, .015)],
                   COPPER, 8, x=x, z=z)

    def walkway(self):
        self.frame('Walk')
        center = [(-3.45, 1.12), (-3.206, 1.18), (-2.743, 1.357), (-2.333, 1.521),
                  (-2.035, 1.565), (-1.602, 1.479), (-1.128, 1.148)]
        center.extend((1.125*sin(a), 1.125*cos(a)) for a in (-.68, -.38, -.06, .26, .58, .9, 1.2, 1.43))
        sections = []
        for i, (x, z) in enumerate(center):
            x0, z0 = center[max(i-1, 0)]
            x1, z1 = center[min(i+1, len(center)-1)]
            scale = .192/hypot(x1-x0, z1-z0)
            sections.append([Vector((x-s*(z1-z0)*scale, 0, z+s*(x1-x0)*scale)) for s in PAIR])
        for (a, b), (c, d) in zip(sections, sections[1:]):
            self.loft([[(p.x, y, p.z) for p, y in ((l, 0), (l, .034), (r, .034), (r, 0))]
                       for l, r in ((a, b), (c, d))], 0x5B514B, 'stone')
            n = max(2, round((a+b-c-d).length/.217))
            for j in range(n):
                h = self.rng.uniform(.044, .051)
                self.loft([[(p.x, y, p.z) for p, y in ((l, .017), (l, h), (r, h), (r, .017))]
                           for f in ((j+.016)/n, (j+.984)/n)
                           for l, r in [(a.lerp(c, f), b.lerp(d, f))]], self.rng.choice(GRANITE), 'stone')
        self.frame('Walk', *COTTAGE, GABLE)
        self.loft([[(x+s*.22, y, z) for s, y in ((-1, 0), (1, 0), (1, .038), (-1, .038))]
                   for x, z in ((0, 1.021), (-.241, 1.712))], 0x5B514B, 'stone')
        for j in range(6):
            self.loft([[(-.04*f+s*.22, y, 1.021+.115*f)
                        for s, y in ((-1, .024), (1, .024), (1, .062), (-1, .062))]
                       for f in (j+.012, j+.988)], self.rng.choice(GRANITE), 'stone')
        self.frame('Walk')
        self.guardrail([b for a, b in sections], (0, 12))
        self.guardrail([a for a, b in sections[:5]], ())

    def guardrail(self, path, lamps):
        handrail = []
        for i, base in enumerate(path):
            tangent = (path[min(i+1, len(path)-1)]-path[max(0, i-1)]).normalized()
            outside = Vector((-tangent.z, 0, tangent.x))
            handrail.append([base+t*.014*outside+Vector((0, .38+s*.013, 0)) for s, t in RECT])
            x, _, z = base
            self.box(x, .194, z, .04, .388, .04, IRON, 'paint')
            self.lathe([(.033, .043), (.098, .032)], BRONZE, 6, x=x, z=z)
            self.lathe([(.37, .034), (.406, .034)], BRASS, 6, x=x, z=z)
            if i in lamps:
                self.lathe([(.375, .043), (.714, .026)], IRON, 6, 'paint', x, z)
                self.lantern_post(x, .68, z)
            if i:
                for h, w, color in ((.16, .014, GUNMETAL), (.259, .015, IRON)):
                    offset = Vector((0, h, 0))
                    self.bar(path[i-1]+offset, base+offset, w, w, color)
        self.loft(handrail, BRASS if lamps else IRON, 'metal' if lamps else 'paint')


def build():
    beacon = Beacon()
    beacon.masonry()
    beacon.apertures()
    beacon.stairs()
    beacon.gallery()
    beacon.lantern()
    beacon.optic()
    beacon.cottage()
    beacon.walkway()
    beacon.link()
