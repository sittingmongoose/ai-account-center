from math import cos, pi, sin, sqrt, tau
from random import Random

import bpy
from mathutils import Vector


FIR = (0x8C4C2C, 0x935534, 0x814529, 0xA05C35, 0x884B31, 0x97502D)
LARCH = (0xC17A45, 0xAF6739, 0xC88348, 0xBC713D)
STONE = (0x948C81, 0x777475, 0x938377, 0x887E77, 0x736963, 0xA39B8D, 0x807B79)
PANES = (0xFFAF53, 0xFFC46A, 0xFFA247, 0xFFCF7B)
OAK = 0x5C311F
BARK = 0x48281D
SHADOW = 0x301F1B
IVORY = 0xEFCE92
IRON = 0x302E32
BRASS = 0xD59442
SNOW = 0xF7FBFF
PAIR = (-1, 1)
RECT = ((-1, -1), (1, -1), (1, 1), (-1, 1))


def chamfer(w, h, cut):
    return [(x * a, y * b) for x, y in RECT
            for a, b in (((w, h-cut), (w-cut, h)) if x == y else ((w-cut, h), (w, h-cut)))]


class Chalet:
    def __init__(self):
        self.rng = Random(1827)
        self.choice = self.rng.choice
        self.vary = self.rng.uniform
        self.parts = {}
        self.side = 0

    def mesh(self, points, faces, color, finish='wood', tag=0, smooth=False):
        vertices, polygons = self.parts.setdefault((color, finish, tag, smooth), ([], []))
        offset = len(vertices)
        for x, y, z in points:
            if self.side == 1:
                x, z = z, -x
            elif self.side == 2:
                x, z = -x, -z
            elif self.side == 3:
                x, z = -z, x
            vertices.append((x, y, z))
        polygons.extend(tuple(i + offset for i in face) for face in faces)

    def link(self):
        for (paint, surface, tag, smooth), (verts, faces) in self.parts.items():
            name = f'Chalet {surface} {paint:06x} {tag}'
            mesh = bpy.data.meshes.new(name)
            mesh.from_pydata(verts, [], faces, shade_flat=not smooth)
            mesh.update()
            obj = bpy.data.objects.new(name, mesh)
            obj['paint'] = paint
            obj['surface'] = surface
            if surface == 'snow':
                obj['tag'] = tag
            bpy.context.collection.objects.link(obj)

    def loft(self, rings, color, finish='wood', tag=0, smooth=False):
        n = len(rings[0])
        last = n*(len(rings)-1)
        faces = [tuple(reversed(range(n))), tuple(range(last, last+n))]
        for start in range(0, last, n):
            for i in range(n):
                a, b = start+i, start+(i+1) % n
                faces.append((a, b, b+n, a+n))
        self.mesh([p for ring in rings for p in ring], faces, color, finish, tag, smooth)

    def box(self, x, y, z, w, h, d, color, finish='wood', cut=0):
        profile = chamfer(w/2, h/2, cut) if cut else [(a*w/2, b*h/2) for a, b in RECT]
        self.loft([[(x+a, y+b, z+c*d/2) for a, b in profile] for c in PAIR], color, finish)

    def bar(self, start, end, width, depth, color, finish='wood'):
        a, b = Vector(start), Vector(end)
        axis = (b-a).normalized()
        normal = Vector((0, 0, 1)) if abs(axis.z) < .99 else Vector((1, 0, 0))
        u = normal.cross(axis).normalized()*width/2
        v = axis.cross(u).normalized()*depth/2
        self.loft([[p+s*u+t*v for s, t in RECT] for p in (a, b)], color, finish)

    def lathe(self, x, z, profile, color, finish, n=8, smooth=False):
        self.loft([[(x+cos(i*tau/n)*r, y, z-sin(i*tau/n)*r) for i in range(n)]
                   for y, r in profile], color, finish, smooth=smooth)

    def snow(self, x, y, z, w, d, height, tag):
        rings = []
        shape = chamfer(w*.5, d*.5, min(w, d)*.23)
        layers = ((.88, -.3), (1, .5), (.77, .89), (.35, 1.04))
        if tag >= 179:
            layers = ((.94, -.33), (1, .44), (.48, 1.02))
        for scale, rise in layers:
            rings.append([(x+a*scale, y+height*rise*self.vary(.85, 1.12), z-b*scale)
                          for a, b in shape])
        self.loft(rings, SNOW, 'snow', tag, True)

    def stonework(self, center, z, base, w, rows, h, span):
        for j in range(rows):
            left = center-w/2
            stop = center+w/2
            while stop-left > .00001:
                width = span*self.vary(.65, 1.35)
                if left == center-w/2 and j % 2:
                    width *= .57
                if stop-left < width+span*.48:
                    width = stop-left
                profile = chamfer(width/2-.005, h/2-.005, .025)
                shape = [(left+width/2+a+self.vary(-.008, .008),
                          base+h*(j+.5)+b+self.vary(-.008, .008)) for a, b in profile]
                front = z+self.vary(.021, .046)
                self.loft([[(x, y, depth) for x, y in shape] for depth in (z-.084, front)],
                          self.choice(STONE), 'stone')
                left += width

    def walls(self):
        self.box(0, .337, 0, 5.22, .674, 4.82, 0x564F4B, 'stone')
        self.box(0, 1.7, 0, 5.02, 2.14, 4.62, BARK)
        self.loft([[(-2.51, 2.72, z), (2.51, 2.72, z), (0, 4.16, z)]
                   for z in (-2.31, 2.31)], BARK)
        for side in range(4):
            self.side = side
            half, z = (2.36, 2.55) if side % 2 else (2.55, 2.36)
            self.stonework(0, z+.05, 0, half*2+.16, 3, .22, .49)
            self.box(0, .68, z, 2*half+.21, .1, .21, OAK, cut=.018)
            for j in range(11 if side % 2 else 18):
                y = .816+.192*j
                end = .225 if (j+side) % 2 else .105
                width = min(half+end, (4.205-y)/.56)
                self.box(0, y, z-.057, width*2, .186 if side % 2 else .19, .123, self.choice(FIR))
                self.box(0, y+.074, z+.006, width*2-.004, .022 if side % 2 else .024, .018,
                         self.choice(LARCH))
                if width > half:
                    for s in PAIR:
                        self.box(s*(half-.057), y, z+(.106 if end > .2 else .223),
                                 .118, .164, .018, self.choice(LARCH))
            self.box(0, 2.267, z, 2*half+.42, .164, .234, OAK)
            self.box(0, 2.355, z, 2*half+.45, .036, .25, self.choice(LARCH))
            for s in PAIR:
                self.box((half-.107)*s, 1.455, z+.022, .14, 1.47, .14, OAK, cut=.015)
                self.box((half-.107)*s, 1.455, z+.094, .045, 1.47, .012, self.choice(LARCH))
        self.side = 0

    def roof_snow(self):
        nx, nz = 32, 28
        points, faces = [], []
        for j in range(nz+1):
            for i in range(nx+1):
                x, z = (i-nx/2)*.19, (j-nz/2)*.214+.18
                y = 4.721-.56*sqrt(x*x+.016)
                y += .031*sin(z*2+x)+.024*cos(x*3-z*1.4)+.017*sin(z*4.7-x*2.3)
                k = len(points)
                points.append((x, y+self.vary(-.013, .013), z))
                if i and j:
                    faces.append((k-nx-2, k-1, k, k-nx-1))
        stride = nx+1
        border = ([j*stride for j in range(nz)] + [stride*nz+i for i in range(nx)]
                  + [j*stride+nx for j in range(nz, 0, -1)] + list(range(nx, 0, -1)))
        previous = border
        for offset, drop in ((.139, .04), (.197, .149), (.164, .283), (.01, .422)):
            layer = []
            for k in border:
                x, y, z = points[k]
                dx = -1 if k % stride == 0 else int(k % stride == nx)
                dz = -1 if k < stride else int(k >= stride*nz)
                spread = offset*(1+.11*sin(6*x+5*z)+.07*cos(11*z-x))
                sag = drop*(1+.12*sin(5*x-4*z)+.08*cos(9*z+2*x))
                layer.append(len(points))
                points.append((x+spread*dx, y-sag-.48*abs(spread*dx), z+spread*dz))
            for i, b in enumerate(previous):
                faces.append((b, previous[i-1], layer[i-1], layer[i]))
            previous = layer
        ridge = len(points)
        points.append((0, 4.138, .18))
        for i, b in enumerate(previous):
            faces.append((b, previous[i-1], ridge))
        self.mesh(points, faces, SNOW, 'snow', 255, True)

    def ice(self, x, y, z):
        h = self.vary(.125, .47)
        radius = self.vary(.019, .044)
        lean = self.vary(-.026, .026)
        rings = []
        for t, r in ((1, .09), (.34, .73), (0, 1.12)):
            rings.append([(x+lean*t+radius*r*cos(i*tau/5), y-t*h, z-radius*r*sin(i*tau/5))
                          for i in range(5)])
        self.loft(rings, self.choice((0xBFE1F1, 0xD7EAF7, 0xACCFE6)), 'glass', smooth=True)

    def roof(self):
        self.box(0, 4.229, .18, .164, .169, 6.266, OAK, cut=.045)
        for s in PAIR:
            self.bar((0, 4.23, .18), (s*3.146, 2.468, .18), .163, 6.084, OAK)
            self.box(s*3.115, 2.423, .18, .126, .236, 6.15, 0x67311C)
            for j in range(12):
                z = -2.764+j*.534
                self.bar((0, 4.083, z), (3.165*s, 2.31, z), .153, .118, self.choice(FIR))
            for j in range(6):
                z = -2.69+j*1.016
                for _ in range(self.rng.randint(3, 7)):
                    self.ice(s*3.15, 2.365, z)
                    z += self.vary(.063, .14)
        for side, z in ((0, 3.23), (2, 2.87)):
            self.side = side
            self.box(0, 4.146, z+.112, .141, .296, .073, LARCH[1], cut=.055)
            self.box(0, 4.156, z+.156, .069, .069, .033, IVORY, cut=.021)
            for x in (0, -1.29, 1.29, -2.48, 2.48):
                y = 3.934-.56*abs(x)
                self.box(x, y, z-.432, .196, .215, 1.08, OAK, cut=.033)
                self.box(x, y, z+.118, .166, .185, .028, self.choice(LARCH), cut=.027)
                self.box(x, y, z+.139, .061, .061, .017, BARK, cut=.017)
            for s in PAIR:
                for drop, width, out, color in ((0, .243, .009, 0x76391F),
                                                (.081, .041, .083, 0xD49052),
                                                (-.041, .035, .082, LARCH[1])):
                    self.bar((0, 4.196-drop, z+out), (3.198*s, 2.405-drop, z+out),
                             width, .147 if not drop else .021, color)
                for k in range(12):
                    x = .214+k*.242
                    self.box(s*x, 4.18-.56*x, z+.09, .043, .043, .02, IVORY)
                for start in (.24, 1.76, 2.69):
                    x = start+self.vary(0, .12)
                    for _ in range(self.rng.randint(2, 4)):
                        self.ice(s*x, 4.125-.56*x, z+.06)
                        x += self.vary(.066, .123)
        self.side = 0
        self.roof_snow()

    def shutter(self, x, y, z, s, w, h, paint):
        angle = self.choice((.055, .115, .228, .397))
        u = Vector((s*cos(angle), 0, sin(angle)))
        v = Vector((-s*sin(angle), 0, cos(angle)))
        hinge = Vector((x, y, z))

        def plank(lo, hi, a, b, depth, height, thickness, color, finish='wood'):
            p = hinge+v*depth
            self.bar(p+u*lo+Vector((0, a, 0)), p+u*hi+Vector((0, b, 0)),
                     height, thickness, color, finish)

        for i in range(3):
            plank(w*i/3, w*(i+1)/3-.008, 0, 0, 0, h, .047, paint[i])
        plank(.041, w-.041, -.342*h, .342*h, .033, .054, .025, paint[1])
        for k in PAIR:
            a = k*h*.365
            plank(-.006, w+.007, a, a, .035, .08, .035, paint[0])
            plank(-.049, w*.48, a, a, .048, .027, .032, IRON, 'metal')

    def window(self, x, y, z, w, h, shutters=True, rows=3):
        self.box(x, y, z+.033, w+.236, h+.239, .076, SHADOW)
        self.box(x, y, z+.081, w, h, .033, self.choice(PANES), 'lamp')
        for s in PAIR:
            self.box(x+s*(w/2+.047), y, z+.097, .094, h+.133, .106, OAK)
            self.box(x, y+s*(h/2+.037), z+.101, w+.16, .074, .107, LARCH[1])
            self.box(x+s*(w/2+.01), y, z+.136, .035, h, .042, IVORY)
        self.box(x, y, z+.132, .048, h, .06, IVORY)
        for j in range(1, rows):
            self.box(x, y+h*(j/rows-.5), z+.122, w, .031, .039, IVORY)
        self.box(x, y+h*.5+.104, z+.11, w+.32, .071, .242, OAK)
        self.box(x, y-h*.5-.094, z+.127, w+.33, .087, .279, LARCH[0], cut=.021)
        if shutters:
            paint = self.choice(((0x285047, 0x3C695A, 0x355E52), (0x8F2D22, 0xAA3D2E, 0x9D3324)))
            for s in PAIR:
                self.shutter(x+s*(w*.5+.091), y, z+.142, s, w*.48, h+.059, paint)
            for s in PAIR:
                self.box(x+s*(w*.5-.077), y-h*.5-.189, z+.092, .082, .133, .196, OAK)
                self.bar((x+s*(w*.5-.077), y-h*.5-.291, z+.01),
                         (x+s*(w*.5-.077), y-h*.5-.134, z+.227), .056, .066, LARCH[1])
            self.snow(x, y-h*.5-.054, z+.222, w+.21, .146, .097, 74)
            self.snow(x, y+h*.5+.139, z+.144, w+.28, .207, .113, 88)

    def windows(self):
        for side in range(4):
            self.side = side
            half, z = (2.36, 2.55) if side % 2 else (2.55, 2.36)
            for s in PAIR:
                if side == 3 and s == -1:
                    continue
                self.window(s*(half-1.115), 1.466, z, .745, .907)
            if side == 2:
                self.window(0, 3.031, z, .702, .751, False, 2)
            if side % 2 == 0:
                for s in PAIR:
                    self.bar((2.31*s, 2.377, z+.065), (1.506*s, 3.179, z+.065),
                             .118, .132, OAK)
                    self.bar((1.506*s, 2.362, z+.061), (1.506*s, 3.214, z+.061),
                             .14, .114, OAK)
                self.box(0, 3.797, z+.051, .151, .604, .132, OAK)
        self.side = 0
        for s in PAIR:
            self.window(s*.364, 3.039, 2.36, .548, 1.033, False)
            self.box(s*.364, 2.51, 2.533, .489, .147, .046, LARCH[0], cut=.018)
        self.box(0, 3.044, 2.544, .063, 1.285, .063, OAK)

    def spindle(self, x, z):
        profile = ((2.45, .061), (2.554, .066), (2.60, .027), (2.678, .065),
                   (2.756, .028), (2.82, .068), (2.893, .064))
        self.loft([[(x+a*r, y, z-b*.031) for a, b in RECT] for y, r in profile],
                  self.choice(LARCH))
        self.box(x, 2.678, z+.033, .052, .052, .014, OAK, cut=.016)

    def balcony(self):
        for x in (-1.57, -.78, .78, 1.57):
            self.box(x, 2.232, 2.727, .123, .16, .907, OAK, cut=.02)
            self.bar((x, 2.096, 2.437), (x, 2.219, 2.947), .1, .108, OAK)
            self.box(x, 2.232, 3.186, .084, .103, .018, LARCH[1], cut=.018)
        for i in range(6):
            self.box(0, 2.338, 2.423+i*.129, 3.579, .079, .125, self.choice(FIR))
        for y, h, d, color in ((2.327, .148, .106, OAK), (2.36, .024, .115, IVORY),
                               (2.433, .089, .109, LARCH[1]), (2.927, .107, .147, OAK)):
            self.box(0, y, 3.12, 3.582, h, d, color)
        for x in (-1.692, -.564, .564, 1.692):
            self.box(x, 2.68, 3.12, .128, .704, .142, OAK)
            self.box(x, 2.683, 3.195, .094, .093, .027, IVORY, cut=.026)
            self.box(x, 3.042, 3.12, .179, .06, .184, LARCH[0])
            for y in (2.522, 2.849):
                self.box(x, y, 3.12, .147, .046, .152, LARCH[1])
            self.snow(x, 3.07, 3.12, .193, .198, .082, 55)
        for j in range(3):
            for i in range(6):
                self.spindle(-1.692+(j+(i+1)/7)*1.128, 3.12)
        for s in PAIR:
            self.box(s*1.692, 2.927, 2.758, .14, .105, .788, OAK)
            self.box(s*1.692, 2.432, 2.758, .104, .092, .788, LARCH[1])
            self.side = s % 4
            for i in range(4):
                self.spindle(-s*(2.5+.15*i), 1.692)
            self.side = 0
            self.snow(s*1.692, 2.977, 2.751, .165, .723, .09, 64)
        self.snow(0, 2.973, 3.12, 3.521, .178, .114, 82)

    def lantern(self, x):
        z = 2.736
        self.box(x, 2.043, 2.692, .065, .329, .071, IRON, 'metal')
        self.box(x, 1.893, 2.728, .046, .041, .176, BRASS, 'metal')
        self.bar((x, 2.177, 2.503), (x, 1.939, 2.692), .022, .022, BRASS, 'metal')
        self.lathe(x, z, [(1.437, .031), (1.466, .115), (1.526, .115)], BRASS, 'metal')
        self.lathe(x, z, [(1.515, .07), (1.746, .108)], 0xFFD678, 'lamp')
        self.lathe(x, z, [(1.741, .143), (1.776, .145), (1.842, .047), (1.9, .026)],
                   BRASS, 'metal')
        for a, b in RECT:
            self.bar((x+a*.052, 1.515, z+b*.052), (x+a*.077, 1.749, z+b*.077),
                     .015, .017, IRON, 'metal')

    def entrance(self):
        self.box(0, 1.239, 2.448, 1.098, 1.772, .131, SHADOW)
        for i in range(7):
            self.box((i-3)*.132, 1.24, 2.524, .126, 1.697, .047, self.choice(FIR))
        for s in PAIR:
            self.box(s*.529, 1.239, 2.521, .126, 1.779, .163, OAK)
            self.box(s*.497, 1.239, 2.605, .035, 1.779, .019, LARCH[0])
            self.lantern(.717*s)
        self.box(0, 2.101, 2.511, 1.269, .13, .213, OAK, cut=.018)
        self.box(0, 1.624, 2.565, .582, .559, .086, OAK, cut=.035)
        self.box(0, 1.624, 2.615, .467, .435, .023, 0xFFB14B, 'lamp')
        for i in (-1, 1):
            self.box(i*.077, 1.624, 2.641, .026, .443, .031, LARCH[2])
        self.box(0, 1.624, 2.64, .48, .033, .029, LARCH[2])
        for y in (.569, 1.189):
            self.box(0, y, 2.579, .898, .113, .061, LARCH[1], cut=.02)
            self.box(-.32, y, 2.619, .392, .054, .024, IRON, 'metal', .023)
        self.bar((-.351, .606, 2.57), (.35, 1.151, 2.57), .109, .056, LARCH[0])
        self.box(.361, 1.111, 2.601, .081, .187, .058, IRON, 'metal', .028)
        self.box(.307, 1.138, 2.66, .17, .041, .069, BRASS, 'metal', .017)
        for i in range(3):
            h, w, d = .132*(i+1), 1.83-i*.165, 1.241-i*.302
            self.box(0, h/2, 2.356+d/2, w, h, d, STONE[4], 'stone')
            self.box(0, h-.033, 2.387+d/2, w+.063, .083, d, STONE[5-i], 'stone', .034)
            for s in PAIR:
                self.snow(s*(w/2-.141), h, 2.251+d, .387, .327, .095, 64)

    def hearth(self):
        self.side = 2
        self.box(0, .793, 2.521, 1.299, 1.586, .431, 0x544E4C, 'stone')
        self.stonework(0, 2.732, 0, 1.337, 7, .228, .392)
        for s in PAIR:
            for j in range(7):
                self.box(.62*s, .114+j*.228, 2.52, .112, .214, .387,
                         self.choice(STONE), 'stone', .019)
        for i in range(4):
            self.box(0, 1.675+.162*i, 2.509-.036*i, 1.41-.153*i, .169, .54-i*.078,
                     self.choice(STONE), 'stone', .047)
        for s in PAIR:
            self.snow(.607*s, 1.753, 2.545, .214, .486, .124, 98)
        self.snow(0, 2.235, 2.43, .956, .294, .141, 104)
        self.side = 0
        x, z = 1.46, -.76
        self.box(x, 4.023, z, .495, 1.49, .49, 0x635550, 'stone')
        for i, (u, v) in enumerate(((x, z), (-z, x), (-x, -z), (z, -x))):
            self.side = i
            self.stonework(u, v+.233, 3.375, .519, 8, .17, .309)
        self.side = 0
        self.bar((x-.38, 3.755, z), (x+.38, 3.33, z), .105, .772, IRON, 'metal')
        self.box(x, 4.71, z, .67, .098, .656, 0x544743, 'stone', .033)
        self.box(x, 4.803, z, .749, .115, .712, STONE[1], 'stone', .034)
        self.lathe(x, z, [(4.838, .192), (4.99, .174), (5.004, .2), (5.04, .2), (5.04, .145), (4.929, .145)],
                   0x8A4633, 'stone', 12)
        self.lathe(x, z, [(4.923, .146), (4.932, .146)], 0x1F171A, 'dull', 12)
        for s in PAIR:
            self.snow(x+s*.262, 4.855, z, .267, .682, .115, 91)
            self.snow(x, 4.855, z+s*.265, .459, .193, .095, 73)

    def firewood(self):
        self.side = 3
        x = -1.147
        self.box(x, .154, 2.87, 1.697, .138, .718, OAK)
        for s in PAIR:
            self.box(x+.698*s, .056, 2.87, .175, .112, .622, STONE[3], 'stone', .021)
            self.box(x+.787*s, .847, 3.141, .079, 1.565, .092, LARCH[1])
            self.box(x+.787*s, .847, 2.683, .079, 1.565, .092, FIR[0])
        for row in range(7):
            for j in range(8-row % 2):
                u = x+(j-3.5+row % 2*.5)*.18
                y = .307+.149*row+self.vary(-.004, .004)
                r = self.vary(.094, .098)
                theta = self.vary(0, tau)
                end = self.vary(3.115, 3.209)
                arc = [(r*cos(theta+i*pi/4), r*sin(theta+i*pi/4)) for i in range(8)]
                self.loft([[(u+a, y+b, d) for a, b in arc] for d in (2.591, end)],
                          self.choice((BARK, OAK, FIR[2])))
                for k in (0, 4):
                    profile = [(u+a*.848, y+b*.848) for a, b in (arc+arc[:1])[k:k+5]]
                    offset = .004 if k else -.004
                    self.loft([[(a-offset*sin(theta), b+offset*cos(theta), d) for a, b in profile]
                               for d in (end-.006, end+self.vary(.004, .024))], self.choice(LARCH))
        for j in range(6):
            self.bar((x-.769+.304*j, 1.819, 2.514), (x-.769+.304*j, 1.533, 3.349),
                     .294, .092, self.choice(FIR))
        self.box(x, 1.47, 3.321, 1.89, .123, .095, OAK)
        for i in range(3):
            self.snow(x, 1.824-i*.093, 2.688+i*.277, 1.913, .47, .172, 134)
        self.side = 0

    def skis(self):
        for s in PAIR:
            def at(y):
                return Vector((1.534+s*.106+.295*y, y, 3.114-.348*y))

            rings = []
            for y, w, curl in ((0, .071, .016), (.155, .088, 0), (.793, .069, 0),
                               (1.616, .087, 0), (1.758, .091, .042), (1.854, .079, .132),
                               (1.919, .046, .207), (1.939, .017, .236)):
                rings.append([at(y)+Vector((a*w, 0, curl-b*.019)) for a, b in RECT])
            self.loft(rings, 0xBA3022, 'metal')
            for y, h, color in ((.294, .064, IVORY), (.362, .023, IVORY),
                                (1.373, .033, IVORY), (1.478, .13, 0x173E43),
                                (1.585, .043, IVORY)):
                self.bar(at(y-h/2)+Vector((0, 0, .021)), at(y+h/2)+Vector((0, 0, .021)),
                         .152, .012, color, 'metal')
            for y in (.663, 1.027):
                p = at(y)
                self.box(p.x, y, p.z+.045, .121, .134, .079, IRON, 'metal', .026)
                self.box(p.x, y, p.z+.096, .133, .044, .052, 0xACA7A2, 'chrome', .01)
        for s in PAIR:
            a, b = (1.845+s*.095, 0, 3.104), (2.349+s*.052, 1.391, 2.515)
            self.bar(a, b, .024, .024, 0xADA8A1, 'chrome')
            self.lathe(a[0]+.048, a[2]-.062, [(.14, .082), (.158, .082)], IRON, 'metal')
            self.bar(b, (b[0]+.067, 1.575, b[2]-.071), .059, .061, IRON, 'metal')

    def drifts(self):
        for side in range(4):
            self.side = side
            z = 2.55 if side % 2 else 2.36
            for s in PAIR:
                for i in range(4):
                    x = s*(1.037+i*.47)
                    self.snow(x, .018, z+self.vary(.061, .226), self.vary(.72, 1.383),
                              self.vary(.466, .947), self.vary(.188, .428), 179+i*18)
        self.side = 0


def build():
    lodge = Chalet()
    lodge.walls()
    lodge.roof()
    lodge.windows()
    lodge.balcony()
    lodge.entrance()
    lodge.hearth()
    lodge.firewood()
    lodge.skis()
    lodge.drifts()
    lodge.link()
