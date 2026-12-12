from math import cos, pi, sin, tau

import bpy
from mathutils import Vector


def build():
    X, Y, Z = (Vector(v) for v in ((1, 0, 0), (0, 1, 0), (0, 0, 1)))
    steel, chine, deck = 0x193342, 0x274954, 0x506668
    rust, oxide, boot = 0x872E22, 0xB14429, 0x612D26
    red, scarlet, shade = 0xE34819, 0xF66125, 0xAD321B
    cream, white, sand = 0xF3E6CC, 0xFFFAEB, 0xC7B99B
    yellow = 0xF7B83E
    rim, shadow, iron = 0x39454B, 0x111F26, 0x24323A
    inox, alloy = (0xBAD0D1, "chrome"), (0x819092, "chrome")
    tire, worn, tread = (0x191D21, "rubber"), (0x313337, "rubber"), (0x22272A, "rubber")
    gasket = (0x10191F, "rubber")
    glass, blue = (0x17415A, "glass"), (0x23566B, "glass")
    rope, line = (0xC49055, "dull"), (0xE2BC7D, "dull")
    worklight, beacon = (0xFFE5AB, "lamp"), (0xFF922C, "lamp")
    groups = {}

    def add(paint, vertices, faces, smooth=False):
        if isinstance(paint, int):
            paint = (paint, "metal")
        points, polygons, shading = groups.setdefault(paint, ([], [], []))
        start = len(points)
        points.extend(vertices)
        for face in faces:
            polygons.append(tuple(start + i for i in face))
            shading.append(smooth)

    def skin(paint, rings, smooth=True, caps=False, loop=False):
        n = len(rings[0])
        strips = len(rings) - (not loop)
        faces = []
        for i in range(strips):
            a, b = i * n, (i + 1) % len(rings) * n
            for j in range(n):
                k = (j + 1) % n
                faces.append((a + j, a + k, b + k, b + j))
        add(paint, [v for ring in rings for v in ring], faces, smooth)
        if caps:
            add(paint, rings[0], [range(n - 1, -1, -1)])
            add(paint, rings[-1], [range(n)])

    def circle(center, axis, radius, count):
        u = axis.cross(Z if abs(axis.z) < .92 else X).normalized() * radius
        v = axis.cross(u)
        return [center + u * cos(i * tau / count) + v * sin(i * tau / count)
                for i in range(count)]

    def lathe(color, center, axis, profile, count=12, loop=False):
        rings = [circle(Vector(center) + axis * h, axis, r, count) for h, r in profile]
        skin(color, rings, caps=not loop, loop=loop)

    def pin(color, a, b, radius, count=7, top=None):
        a, b = Vector(a), Vector(b)
        axis = (b - a).normalized()
        skin(color, [circle(a, axis, radius, count),
                     circle(b, axis, radius if top is None else top, count)], caps=True)

    def tube(color, path, radius, count=6, loop=False):
        path = list(map(Vector, path))
        tangents = [(b - a).normalized() for a, b in zip(path, path[1:])]
        if loop:
            tangents.append((path[0] - path[-1]).normalized())
        else:
            tangents = [tangents[0], *tangents, tangents[-1]]
        rings = []
        u = tangents[0].orthogonal().normalized()
        for i, p in enumerate(path):
            a = tangents[i - 1] if loop else tangents[i]
            b = tangents[i] if loop else tangents[i + 1]
            axis = (a + b).normalized()
            v = axis.cross(u).normalized()
            u = v.cross(axis)
            rings.append([p + radius * (u * cos(j * tau / count) + v * sin(j * tau / count))
                          for j in range(count)])
        skin(color, rings, caps=not loop, loop=loop)

    def octagon(x, y, z, length, beam, corner):
        a, b = length * .5, beam * .5
        c = min(a * .95, b * .95, corner)
        return [Vector((x + dx, y, z + dz)) for dx, dz in
                ((-a, b-c), (-a+c, b), (a-c, b), (a, b-c),
                 (a, -b+c), (a-c, -b), (-a+c, -b), (-a, -b+c))]

    def box(color, x, y, z, length, height, beam, cut=0, bevel=0):
        if not cut:
            rings = [[(x + i * length / 2, h, z + j * beam / 2)
                      for i, j in ((-1, 1), (1, 1), (1, -1), (-1, -1))]
                     for h in (y-height/2, y+height/2)]
        else:
            levels = [(-height/2, 0), (height/2, 0)]
            if bevel:
                levels = [(-height/2, bevel), (-height/2+bevel, 0),
                          (height/2-bevel, 0), (height/2, bevel)]
            rings = [octagon(x, y+h, z, length-2*d, beam-2*d, cut-d*.5)
                     for h, d in levels]
        skin(color, rings, False, True)

    def sheer(x):
        return .482 + .042 * (x / 2.2)**2 + .126 * max(0, (x-.58)/1.62)**2

    def end_arc(side, steps, offset=0):
        rx = .61 if side < 0 else 1.20
        return [(side * (2.2-rx + (rx+offset) * cos(i*pi/steps)),
                 .81 * sin(i*pi/steps)) for i in range(-steps//2, steps//2+1)]

    stern, bow = end_arc(-1, 16), end_arc(1, 20)
    stations = [-1.36, -.92, -.47, 0, .49, .84]
    contour = stern + [(x, .81) for x in stations] + bow[::-1] + [
        (x, -.81) for x in stations[::-1]]

    def strake(dx, dz, rise, curved=True):
        return [(x * (1 + dx/2.2), rise + (sheer(x) if curved else 0),
                 z * (1 + dz/.81)) for x, z in contour]

    keel = strake(-.42, -.42, -.37, False)
    wl = strake(-.12, -.097, .08, False)
    knuckle = strake(-.042, -.024, .315, False)
    lip = strake(0, 0, 0)
    skin(rust, [keel, strake(-.3, -.23, -.29, False),
                strake(-.18, -.14, -.14, False), strake(-.135, -.105, -.014, False)])
    add(rust, keel, [range(len(keel)-1, -1, -1)])
    skin(oxide, [strake(-.135, -.105, -.014, False), wl])
    skin(boot, [wl, strake(-.114, -.093, .098, False)])
    skin(steel, [strake(-.114, -.093, .098, False),
                 strake(-.078, -.055, .196, False), knuckle, lip])
    skin(chine, [lip, strake(-.014, -.004, .15)])
    skin(steel, [strake(-.014, -.004, .15), strake(-.016, -.006, .185)])
    skin(scarlet, [strake(-.016, -.006, .185), strake(-.018, -.007, .214),
                   strake(-.022, -.012, .222)])
    skin(red, [strake(-.022, -.012, .222), strake(-.095, -.05, .222)], False)
    skin(shade, [strake(-.095, -.05, .222), strake(-.092, -.048, .19)])
    inner = strake(-.089, -.041, .005)
    skin(rim, [strake(-.092, -.048, .19), inner])
    center = strake(-.38, -.2, .49, False)
    skin(deck, [inner, center])
    add(deck, center, [range(len(center))])
    tube(tire, strake(.01, .015, -.026), .052, 8, True)

    for end in (-1, 1):
        arc = end_arc(end, 20, .0568)
        for h, r in ((.087, .115), (-.107, .093)):
            track = [Vector((x, sheer(x)+h, z)) for x, z in arc]
            tube(tread if h > 0 else tire, track, r, 12)
            for i in (2, 6, 10, 14, 18):
                p, d = track[i], (track[i+1]-track[i-1]).normalized()
                lathe(worn, p, d, [(-.022, r*.97), (-.016, r+.004),
                                    (.016, r+.004), (.022, r*.97)], 10)
            for i in (3, 8, 12, 16):
                tangent = (track[i+1] - track[i-1]).normalized()
                outward = end * Y.cross(tangent).normalized()
                p = track[i]+outward*r*.98 + Y*(.02*sin(i+h*11))
                pin(worn, p-tangent*.044, p+tangent*.062, .006, 5)
        tube(iron, [(x, sheer(x)-.26, z) for x, z in arc[2:-2]], .052, 7)
        for i, (x, z) in enumerate(arc[2:-2]):
            p = Vector((x, sheer(x)-.146, z))
            radius = .058 if end == -1 else .075
            lathe(tread if i % 3 == 1 else tire, p, Y,
                  [(-.173, radius*.75), (-.149, radius), (.02, radius)], 8)
        for x, z in (arc[0], arc[-1]):
            pin(gasket, (x, sheer(x)+.087, z), (x-end*.009, sheer(x)+.087, z), .068, 10)

    for s in (-1, 1):
        for i, x in enumerate((-1.38, -.78, -.15, .47, 1.105)):
            y, z = .347 + .021*cos(6*x), .847*s
            axis = Z*s
            p = Vector((x, y, z))
            r = (1.0, .91, 1.03, .94, 1.01)[i]
            profile = [(-.071, .103), (-.076, .167), (-.044, .219),
                       (.043, .219), (.073, .19), (.08, .148),
                       (.069, .111), (.052, .096), (-.053, .096)]
            lathe(tread if i % 2 else tire, p, axis, [(h, radius*r) for h, radius in profile], 16, True)
            lathe(worn, p, axis, [(.076, .159*r), (.082, .157*r), (.081, .149*r)], 16, True)
            for j in range(5):
                a = .73*i+j*tau/5
                tangent = X*sin(a)-Y*cos(a)
                center = p+axis*.076+(X*cos(a)+Y*sin(a))*.179*r
                pin(worn, center-.021*tangent, center+.015*tangent, .004, 3)
            for side in (-1, 1):
                anchor = Vector((x+side*.138, sheer(x)+.168, s*.81))
                tube(alloy, [anchor, p+axis*.062+Vector((side*.069, .21*r, 0)),
                             p+axis*.092+Vector((side*.043, .17*r, 0)),
                             p+axis*.091+Vector((side*.033, .125*r, 0)),
                             p+Vector((side*.022, .086*r, 0))], .011, 5)
                pin(iron, anchor-axis*.02, anchor+axis*.028, .029)
        for x in (-1.075, -.47, .16, .78):
            box(shadow, x, sheer(x)+.058, .809*s, .207, .073, .012, .006)
            box(sand, x, sheer(x)+.109, .809*s, .187, .009, .014)
            for j in (-1, 1):
                pin(iron, (x+.14*j, .49, s*.695), (x+.14*j, sheer(x)+.19, s*.767), .018, 5)
        for j in range(7):
            h = .052+j*.038
            if h < .098:
                edge = .713+(h-.08)*.222
            elif h < .196:
                edge = .717+(h-.098)*.388
            else:
                edge = .755+(h-.196)*.261
            width = .072 if j % 2 else .039
            box(cream, -.492+width/2, h, s*edge, width, .009, .009)

    box(shade, .094, .54, 0, 1.81, .131, 1.095, .115, .012)
    box(red, .104, .849, 0, 1.746, .546, 1.034, .106, .014)
    box(scarlet, .092, 1.09, 0, 1.828, .051, 1.11, .104)
    box(shade, .159, 1.121, 0, 1.76, .046, 1.274, .16)
    box(cream, .159, 1.157, 0, 1.815, .057, 1.325, .184, .01)
    box(deck, .159, 1.186, 0, 1.746, .012, 1.25, .166)

    for s in (-1, 1):
        for x in (.191, .449, .707):
            p = Vector((x, .892, .516*s))
            pin(shade, p, p+.015*s*Z, .091, 12)
            pin(inox, p+.014*s*Z, p+.027*s*Z, .076, 12)
            pin(glass, p+.026*s*Z, p+.03*s*Z, .06, 12)
            box(scarlet, x, .989, .539*s, .195, .015, .051)
        box(shade, -.158, .823, .526*s, .287, .444, .024)
        box(scarlet, -.158, .823, .543*s, .261, .42, .022)
        box(gasket, -.158, .924, .557*s, .147, .138, .012)
        box(blue, -.158, .924, .564*s, .122, .115, .009)
        for y in (.671, .801, .974):
            box(inox, -.288, y, .561*s, .043, .022, .021)
        pin(inox, (-.096, .798, .547*s), (-.096, .798, .579*s), .016)
        pin(inox, (-.096, .798, .579*s), (-.031, .798, .579*s), .013)
        box(shade, -.503, .823, .524*s, .277, .329, .049)
        box(iron, -.503, .823, .55*s, .235, .289, .013)
        for j in range(7):
            box(rim, -.503, .705+j*.038, .565*s, .232, .017, .029)
        pin(cream, (.015, 1.036, .546*s), (.81, 1.036, .546*s), .013)
        for x in (.015, .81):
            pin(cream, (x, 1.036, .509*s), (x, 1.036, .554*s), .014)

    def bridge(h, scale):
        return octagon(.281, h, 0, 1.115*scale, 1.075*scale, .182*scale)

    skin(cream, [bridge(1.19, .952), bridge(1.34, .973)], False, True)
    skin(red, [bridge(1.318, .978), bridge(1.356, 1.0)], False)
    low, high = bridge(1.356, 1.0), bridge(1.761, 1.144)
    skin(cream, [low, high], False)
    for side, panes in enumerate((1, 4, 1, 3, 1, 4, 1, 3)):
        j = (side+1) % 8
        tangent = low[j]-low[side]
        normal = tangent.cross(high[side]-low[side]).normalized()

        def window(u, v, d):
            return low[side].lerp(low[j], u).lerp(high[side].lerp(high[j], u), v) + normal*d

        for k in range(panes):
            for color, gap, top, depth in ((gasket, .011, .04, .004), (inox, .019, .06, .006),
                                           (glass if side % 2 else blue, .023, .073, .009)):
                a, b = k/panes + gap/tangent.length, (k+1)/panes - gap/tangent.length
                c, d = .016/tangent.length, .046
                corners = [(a, top+d), (a+c, top), (b-c, top), (b, top+d),
                           (b, 1-top-d), (b-c, 1-top), (a+c, 1-top), (a, 1-top-d)]
                add(color, [window(u, v, depth) for u, v in corners], [range(8)])
            if side in (3, 7) or (side in (1, 5) and k == 2):
                u = (k+.5)/panes
                pin(iron, window(u, .978, .018), window(u-.062, .368, .018), .007, 5)
                pin(gasket, window(u-.079, .222, .022), window(u-.033, .728, .022), .009, 5)

    box(iron, .281, 1.766, 0, 1.391, .042, 1.309, .223)
    box(cream, .281, 1.817, 0, 1.461, .075, 1.37, .234, .014)
    box(white, .281, 1.856, 0, 1.394, .018, 1.308, .22)
    box(sand, .298, 1.874, 0, .344, .039, .404, .055)
    box(cream, .298, 1.903, 0, .326, .029, .386, .055)
    for s in (-1, 1):
        box(iron, .65, 1.889, .565*s, .219, .062, .139, .025)
        pin(0x32FF89 if s > 0 else 0xEE2D1B, (.66, 1.918, .565*s),
            (.66, 1.936, .565*s), .057, 10)
        pin((0x37FF96 if s > 0 else 0xFF3823, "lamp"), (.66, 1.935, .565*s),
            (.66, 2.005, .565*s), .053, 10)
        pin(iron, (.66, 2.005, .565*s), (.66, 2.02, .565*s), .056, 10)
        pin(inox, (.82, 1.85, .327*s), (.82, 1.965, .327*s), .023)
        pin(iron, (.759, 1.983, .327*s), (.908, 1.983, .327*s), .073, 10, .084)
        pin(worklight, (.908, 1.983, .327*s), (.916, 1.983, .327*s), .068, 10)

    def rail(path, height, paint=cream):
        path = list(map(Vector, path))
        for p in path:
            pin(paint, p, p+Y*height, .012, 5)
        for fraction in (.49, 1):
            tube(paint, [p+Y*height*fraction for p in path], .011 if fraction == 1 else .008, 6)

    for s in (-1, 1):
        rail([(-.613, 1.184, .628*s), (-.362, 1.184, .628*s), (-.08, 1.184, .628*s),
              (.207, 1.184, .628*s), (.488, 1.184, .628*s), (.829, 1.184, .628*s),
              (1.031, 1.184, .413*s), (1.031, 1.184, .154*s)], .176)
        rail([(x, sheer(x)+.214, .775*s) for x in (-1.52, -1.247, -.989, -.724, -.436)], .144)
        rail([(x, sheer(x)+.214, .775*s) for x in (.114, .437, .76, 1.04)], .144)
        ring = Vector((-.434, 1.284, .665*s))
        for i in range(4):
            start = i*pi/2+.158
            for color, a, b, radius, steps in ((white, start-.316, start, .026, 2),
                                                (0xFF571C, start, start+pi/2-.316, .025, 6)):
                tube(color, [ring+.117*(X*cos(t)+Y*sin(t))
                             for t in [a+(b-a)*j/steps for j in range(steps+1)]], radius, 7)
        for x in (-.49, -.381):
            box(alloy, x, 1.184, .649*s, .027, .079, .061)

    for s in (-1, 1):
        z = .406*s

        def funnel(h, length, beam):
            return octagon(-.7-.245*(h-1.09), h, z, length, beam, .057)

        skin(shade, [funnel(.532, .472, .37), funnel(.991, .442, .348)], False, True)
        skin(red, [funnel(.991, .442, .348), funnel(1.562, .368, .288)], False, True)
        skin(cream, [funnel(1.562, .368, .288), funnel(1.636, .358, .279)], False)
        skin(iron, [funnel(1.636, .358, .279), funnel(1.832, .336, .266),
                    funnel(1.859, .313, .245)], False, True)
        box(iron, -.791, 1.39, .56*s, .201, .224, .018)
        for i in range(5):
            box(rim, -.771-i*.01, 1.307+i*.04, .572*s, .177, .014, .03)
        for x, height, r in ((-.962, 2.039, .075), (-.814, 1.96, .052)):
            a, b = Vector((x, 1.848, z)), Vector((x-.061, height, z))
            axis = (b-a).normalized()
            pin(iron, a, b, r, 10)
            lathe(rim, b, axis, [(-.021, r), (-.02, r+.006), (0, r+.005),
                                  (0, r-.01), (-.028, r-.01)], 10, True)
            pin(gasket, b-.002*axis, b+.001*axis, r-.011, 10)


    box(iron, -.165, 1.9, 0, .188, .092, .35, .037)
    skin(cream, [octagon(-.165, 1.936, 0, .158, .301, .029),
                 octagon(-.28, 2.33, 0, .094, .103, .021)], False, True)
    box(sand, -.239, 2.263, 0, .238, .039, .438, .052)
    box(cream, -.22, 2.291, 0, .246, .025, .45, .043)
    pin(iron, (-.28, 2.28, 0), (-.31, 2.815, 0), .041, 9, .021)
    for h, span, x in ((2.416, .433, -.288), (2.638, .272, -.3)):
        box(cream, x, h, 0, .066, .036, span*2, .016)
        for s in (-1, 1):
            pin(iron, (x, h-.124, 0), (x, h-.01, s*span*.8), .012, 5)
            pin(inox, (x, h+.014, s*span*.96), (x, h+.186, s*span*.96), .008, 5, .005)
            p = Vector((x, h+.017, s*span*.737))
            pin(iron, p, p+.036*Y, .032)
            pin(worklight if h < 2.5 else beacon, p+.036*Y, p+.079*Y, .027)
    lathe(iron, (-.31, 2.796, 0), Y, [(-.032, .029), (0, .05), (.025, .05)], 10)
    lathe(worklight, (-.31, 2.82, 0), Y, [(0, .043), (.061, .043), (.075, .031)], 10)
    box(sand, .295, 2.11, 0, .165, .114, .16, .037)
    pin(cream, (.295, 1.897, 0), (.295, 2.059, 0), .058, 8)
    pin(alloy, (.295, 2.159, 0), (.295, 2.203, 0), .05, 8)
    box(white, .295, 2.225, 0, .095, .06, .614, .02, .007)
    for s in (-1, 1):
        p = Vector((-.114, 1.857, .448*s))
        pin(iron, p, p+.09*Y, .026)
        pin(inox, p+.09*Y, p+.457*Y-.071*X, .009, 6, .005)
        pin(alloy, p, (-.287, 2.399, .282*s), .006, 5)
        lathe(cream, (.37, 1.86, .434*s), Y,
              [(0, .035), (.047, .044), (.061, .077), (.139, .067), (.164, .039)], 10)
        for h in (2.062, 2.159):
            pin(rim, (-.204, h, .062*s), (-.211, h, .206*s), .02, 6)
            pin(inox, (-.258, h, .207*s), (-.032, h, .207*s), .02, 9, .056)
            pin(shadow, (-.032, h, .207*s), (-.03, h, .207*s), .046, 9)

    for end, x, y in ((-1, -1.274, .755), (1, 1.367, .778)):
        box(iron, x, .539, 0, .542, .107, .866, .064, .012)
        box(shade, x, .603, 0, .504, .049, .831, .055)
        pin(iron, (x, y, -.475), (x, y, .475), .061, 10)
        pin(rope, (x, y, -.219), (x, y, .219), .135, 16)
        for j in range(11):
            z = (j-5)*.038
            lathe(line if j%3 else rope, (x, y, z), Z,
                  [(-.02, .134), (-.013, .144), (.01, .144), (.019, .134)], 12, True)
        bx = 1.73 if end == 1 else -1.714
        for s in (-1, 1):
            p = Vector((x, y, 0))
            axis = s*Z
            lathe(red, p, axis, [(.211, .173), (.218, .196), (.239, .196), (.247, .176)], 14)
            skin(iron, [octagon(x, .61, .302*s, .389, .087, .022),
                        octagon(x, y+.083, .302*s, .173, .087, .022)], False, True)
            lathe(scarlet, p, axis, [(.348, .12), (.407, .12), (.432, .092)], 10)
            pin(alloy, p+axis*.43, p+axis*.484, .058, 9)
            pin(iron, p+axis*.483, p+axis*.489, .032, 8)
            base = Vector((bx, .509, .318*s))
            box(iron, bx, .57, .318*s, .259, .117, .193, .027)
            lathe(steel, base, Y, [(.097, .089), (.131, .071), (.29, .071), (.317, .087)], 10)
            pin(yellow, base+.313*Y, base+.339*Y, .089, 10)
            pin(inox, base+.338*Y, base+.346*Y, .064, 10)
            p = Vector((1.95*end, sheer(1.95*end)+.184, .165*s))
            pin(iron, p-.176*Y, p+Y*.21, .049, 9)
            pin(alloy, p+.034*Y, p+Y*.182, .062, 9)
            pin(yellow, p+Y*.201, p+Y*.23, .055, 9)
        top = sheer(1.95*end)+.399
        pin(iron, (1.95*end, top, -.183), (1.95*end, top, .183), .04, 10)
        pin(alloy, (1.95*end, top, -.11), (1.95*end, top, .11), .044, 10)
        wrap = [(bx + end*.094*cos(i*pi/6), .707-i*.005, -.318-.094*sin(i*pi/6))
                for i in range(11)]
        tube(line, [(x, y+.133, 0), (1.61*end, y+.088, .024),
                    (1.88*end, top-.103, .062), (1.985*end, top-.112, .067),
                    (2.054*end, top-.135, .043), (2.081*end, top-.15, -.026),
                    (2.017*end, top-.184, -.066), (1.908*end, top-.176, -.078),
                    (bx+.1*end, .753, -.219), *wrap], .021, 7)

    for s in (-1, 1):
        pin(cream, (-1.026, .49, .166*s), (-.781, 1.179, .166*s), .019, 6)
        pin(cream, (-.78, 1.171, .166*s), (-.78, 1.36, .166*s), .013, 5)
        pin(cream, (-.78, 1.36, .166*s), (-.443, 1.36, .166*s), .013, 5)
        pin(cream, (-.443, 1.36, .166*s), (-.443, 1.18, .166*s), .013, 5)
        for x in (-1.62, 1.407):
            pos = Vector((x, .49, .539*s))
            pin(iron, pos, pos+Y*.24, .051, 9)
            pin(iron, pos-X*.079+Y*.235, pos+X*.079+Y*.235, .031, 8)
            pin(sand, pos+Y*.253, pos+Y*.277, .045, 9)
    for i in range(6):
        box(alloy, -1.0+.041*i, .576+.111*i, 0, .067, .021, .335)
    box(shade, .984, .845, 0, .021, .33, .678)
    box(rim, .994, .845, 0, .014, .304, .656)
    for i in range(6):
        box(iron, 1.009, .719+.048*i, 0, .037, .028, .632)
    for s in (-1, 1):
        box(scarlet, 1.029, .85, s*.155, .022, .3, .018)

    for (paint, surface), (points, faces, shading) in groups.items():
        name = f"Tug {surface} {paint:06x}"
        mesh = bpy.data.meshes.new(name)
        mesh.from_pydata(points, [], faces)
        mesh.polygons.foreach_set("use_smooth", shading)
        mesh.update()
        obj = bpy.data.objects.new(name, mesh)
        obj["paint"], obj["surface"] = paint, surface
        bpy.context.collection.objects.link(obj)
