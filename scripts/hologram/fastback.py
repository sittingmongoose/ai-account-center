from math import cos, exp, pi, sin

import bpy

BODY = "paint", 0x526F89
SMOKE = "glass", 0x172E41
BLACK = "plastic", 0x101722
VOID = "dull", 0x06090E
SEAL = "rubber", 0x14181F
STEEL = "metal", 0x6E7984
ALLOY = "metal", 0xB5C3CC
SATIN = "chrome", 0xC0CCD3
WHITE = "lamp", 0xE3F6FF
RED = "lamp", 0xFF1924
AXLES = 1.435, -1.415
HUB = .346
TRACK = .799
ARCH = .393
ENDS = -2.37, 2.37


def mix(a, b, u):
    return a + (b - a) * u


def curve(x, knots):
    if x <= knots[0][0]:
        return knots[0][1]
    for i in range(1, len(knots)):
        b, y = knots[i]
        if x <= b:
            a, v = knots[i - 1]
            c, w = knots[max(i - 2, 0)]
            d, z = knots[min(i + 1, len(knots) - 1)]
            u = (x - a) / (b - a)
            return mix(v, y, u * u * (3 - 2 * u)) + (b - a) * u * (1 - u) * (
                (1 - u) * (y - w) / (b - c) - u * (z - v) / (d - a)
            )
    return knots[-1][1]


def samples(n):
    return [i / n for i in range(n + 1)]


class Panel:
    def __init__(self, name, finish, tag=0):
        self.name = name
        self.finish = finish
        self.tag = tag
        self.points = {}
        self.faces = []

    def face(self, vertices, reverse=False):
        face = tuple(dict.fromkeys(
            self.points.setdefault(tuple(round(v, 6) for v in p), len(self.points))
            for p in vertices
        ))
        if len(face) >= 3:
            self.faces.append(face[::-1] if reverse else face)

    def grid(self, rows, reverse=False):
        for a, b in zip(rows, rows[1:]):
            for j in range(len(a) - 1):
                self.face((a[j], b[j], b[j + 1], a[j + 1]), reverse)

    def finish_mesh(self, angle=.72):
        mesh = bpy.data.meshes.new(self.name)
        mesh.from_pydata(list(self.points), [], self.faces, shade_flat=False)
        mesh.update()
        mesh.set_sharp_from_angle(angle=angle)
        if any(p[2] == 0 for p in self.points):
            normals = []
            for loop in mesh.loops:
                n = loop.normal.copy()
                if mesh.vertices[loop.vertex_index].co.z == 0:
                    n.z = 0
                normals.append(n.normalized())
            mesh.normals_split_custom_set(normals)
        obj = bpy.data.objects.new(self.name, mesh)
        obj['surface'], obj['paint'] = self.finish
        obj['tag'] = self.tag
        bpy.context.collection.objects.link(obj)


def belt(x):
    return curve(x, ((-2.37, .906), (-2.18, .939), (-1.56, .963),
                     (-.6, .921), (.64, .869), (1.44, .855),
                     (1.92, .821), (2.23, .765), (2.37, .722)))


def width(x):
    return curve(x, ((-2.37, .844), (-2.22, .907), (-1.49, .928),
                     (-.37, .897), (.84, .907), (1.51, .926),
                     (2.19, .898), (2.37, .838)))


def edge(x):
    return width(x) - .097


def flare(x):
    return exp(-((min(abs(x - axle) for axle in AXLES)) / .49) ** 2)


def skin(x, h):
    height = belt(x)
    waist = height - .085
    return width(x) + curve(h, (
        (.145, -.061), (.182, -.027), (.219, -.023), (.265, -.032),
        (.43, -.009), (.563, .004), (waist - .047, -.003),
        (waist, .009), (height - .061, .006),
        (height - .03, -.019), (height - .009, -.054), (height, -.097),
    )) + .018 * flare(x) * min(1, max(0, (height - h) / .064))


def lower(x):
    return .151 + .044 * max(0, (-x - 1.83) / .54) ** 2


def end_shift(x, h, z):
    a = abs(z) / .85
    if x > 0:
        rake = curve(h, ((.15, .076), (.184, .047), (.24, .056), (.38, .013),
                         (.48, 0), (.53, .006), (.66, .037), (.73, .066)))
        return -(.0132 + .068 * a ** 2 + .12 * a ** 6 + rake)
    rake = curve(h, ((.195, .128), (.275, .083), (.397, .02), (.49, 0),
                     (.585, .018), (.653, .046), (.806, .041), (.89, .015)))
    return .017383 + .059 * a ** 2 + .122 * a ** 6 + rake


def outer(x, h, z):
    return x + end_shift(x, h, z) * max(0, (abs(x) - 1.87) / .50) ** 2


def side(x, h, s, offset=0):
    z = skin(x, h)
    return outer(x, h, z), h, s * (z + offset)


def hood(x, u, s, lift=0):
    z = edge(x) * u
    h = belt(x) + (1 - u * u) * curve(x, (
        (-2.37, .015), (-2.31, .029), (-2.23, .017), (-1.84, .032),
        (1, .038), (1.74, -.008), (2.18, .004), (2.37, .006),
    ))
    h += flare(x) * .019 * exp(-((u - .84) / .12) ** 2) * (1 - u) * 6
    return outer(x, h, z), h + lift, s * z


def arch_path(axle):
    return [(axle - .409, lower(axle - .409)), (axle - .399, .249)] + [
        (axle - ARCH * cos(pi * t), HUB + ARCH * sin(pi * t))
        for t in samples(18)
    ] + [(axle + .399, .249), (axle + .409, lower(axle + .409))]


def levels(x, h):
    top = belt(x)
    crease = top - .085
    return [h] + [y for y in (.182, .219, .265, .43, .563, crease - .047)
                  if h + .007 < y < crease - .011] + [
        crease, top - .061, top - .030, top - .009, top
    ]


def stitch(panel, a, b, reverse):
    i = j = 0
    while i < len(a) - 1 or j < len(b) - 1:
        ai = a[i + 1][1] if i + 1 < len(a) else 9
        bj = b[j + 1][1] if j + 1 < len(b) else 9
        di = ai < bj + .037
        dj = bj < ai + .037
        panel.face([a[i], b[j], b[j + dj], a[i + di]], reverse)
        i += di
        j += dj


TREADS = (0, .31, .56, .705, .744, .825, .92, 1)


def shell(s):
    rear, front = [arch_path(x) for x in reversed(AXLES)]
    line = [(x, lower(x)) for x in (-2.37, -2.337, -2.28, -2.18, -2.04, -1.93)]
    line += rear + [(x, lower(x)) for x in (-.96, -.87, -.68, -.41, -.13, .16,
                                              .43, .64, .83, .95)] + front
    line += [(x, lower(x)) for x in (1.93, 2.03, 2.13, 2.22, 2.29, 2.34, 2.37)]
    body = Panel('Drawn wings and bonnet', BODY)
    rows = [[side(x, y, s) for y in levels(x, bottom)] for x, bottom in line]
    for a, b in zip(rows, rows[1:]):
        stitch(body, a, b, s < 0)
    for (a, _), (b, _) in zip(line, line[1:]):
        profile = (1, 0) if a >= -1.61 and b <= .95 else TREADS[::-1]
        body.grid([[hood(x, u, s) for u in profile] for x in (a, b)], s < 0)
    body.finish_mesh(.81)
    wells = Panel('Wheel tubs and undertray', VOID)
    wells.grid([[side(x, y, s), (outer(x, y, skin(x, y)), y, .61 * s),
                 (outer(x, y, skin(x, y)), lower(x), .61 * s),
                 (outer(x, y, skin(x, y)), lower(x), 0)] for x, y in line], s > 0)
    wells.finish_mesh()
    rim = Panel('Rolled wheel arch hems', BODY)
    for arch in (rear, front):
        strips = []
        for i, (x, y) in enumerate(arch):
            a = pi * min(1, max(0, (i - 2) / 18))
            strips.append([side(x - r * cos(a), y + r * sin(a), s, d)
                           for r, d in ((-.006, -.021), (-.006, .002),
                                        (.002, .01), (.021, .008), (.038, .0008))])
        rim.grid(strips, s < 0)
    rim.finish_mesh(.94)
    cut = Panel('Hood shut lines', SEAL)
    for xx in ((-2.34, -2.29, -2.22, -2.13, -2.03, -1.93, -1.82, -1.74),
               (1.015, 1.11, 1.21, 1.36, 1.52, 1.68, 1.84, 1.93, 2.03, 2.13, 2.22, 2.29)):
        cut.grid([[hood(x, (.74 if x > 0 else .92) + delta, s, .0019)
                   for delta in (.006, -.006)] for x in xx], s < 0)
        end = xx[-1] if xx[0] > 0 else xx[0]
        cut.grid([[hood(end + dx, u, s, .003) for dx in (-.004, .004)]
                  for u in ((0, .24, .52, .744) if end > 0 else TREADS[:-1])], s < 0)
    cut.finish_mesh()


def rail(x):
    return curve(x, (
        (-1.882, belt(-1.882)), (-1.72, .983), (-1.42, 1.08),
        (-.956, 1.272), (-.708, 1.35), (-.47, 1.386), (-.208, 1.394),
        (.031, 1.375), (.205, 1.325), (.48, 1.19), (.9, .938),
        (1.09, belt(1.09)),
    ))


def post(x, y, s, lift=0):
    t = (y - belt(x)) / max(.02, rail(x) - belt(x))
    z = edge(x) - (y - belt(x)) * (.265 + .19 * t)
    return x, y, s * (z + lift)


def crown(x, u, s, lift=0):
    y = rail(x)
    z = abs(post(x, y, s)[2])
    bow = (1 - u * u)
    dx = curve(x, ((-1.882, -.092), (-.824, -.132), (-.24, 0),
                   (.24, .115), (1.09, .183)))
    camber = curve(x, ((-1.882, .012), (-1.36, .056), (-.24, .056),
                       (.235, .059), (.9, .054), (1.09, .007)))
    return x + bow * dx, y + camber * bow + lift, s * z * u


def greenhouse(s):
    roof = Panel('Roof and flying buttresses', BODY)
    windows = Panel('Solar glass', SMOKE)
    frames = Panel('Frit and blackout pillars', BLACK)
    bright = Panel('Daylight opening satin blades', SATIN)
    stations = [-1.882, -1.8, -1.72, -1.61, -1.51, -1.42, -1.35,
                -1.29, -1.22, -1.08, -.956, -.824, -.79, -.708,
                -.55, -.38, -.23, -.134, -.047, .031, .127, .19, .217,
                .32, .48, .63, .794, .9, .96, 1.014, 1.09]
    for a, b in zip(stations, stations[1:]):
        rows = []
        rails = []
        for x in (a, b):
            full = rail(x)
            base = belt(x)
            low = base + curve(x, ((-1.51, .027), (-1.35, .034), (-.824, .019),
                                   (.63, .019), (.9, .017)))
            high = full - curve(x, ((-1.51, .026), (-1.29, .036), (-.55, .032),
                                    (.48, .036), (.794, .042), (.9, .023)))
            if -1.51 <= x <= .9:
                rails.append([post(x, y, s, d) for y, d in (
                    (base, 0), (low - .009, 0), (low, .002), (low + .012, 0),
                    (mix(low, high, .51), 0), (high - .012, 0), (high, .002),
                    (high + .009, 0), (full, 0)
                )])
            else:
                rails.append([post(x, mix(base, full, t), s) for t in samples(8)])
            rows.append([crown(x, u, s) for u in (1, .956, .913, .878, .73, .52, .27, 0)])
        for j in range(7):
            finish = roof
            if j >= 2 and (-1.72 <= a < -.79 or .19 <= a < 1.014):
                finish = windows if j > 2 and (-1.61 <= a < -.824 or .217 <= a < .96) else frames
            finish.grid([row[j:j + 2] for row in rows], s < 0)
        for j in range(8):
            finish = roof
            if -1.51 <= a < .9:
                if j in (1, 6):
                    finish = bright
                elif 2 <= j <= 5:
                    finish = frames
                    if j in (3, 4) and (-1.42 <= a < -1.29 or -1.22 <= a < -.134 or -.047 <= a < .794):
                        finish = windows
            finish.grid([row[j:j + 2] for row in rails], s < 0)
    for panel in (roof, windows, frames, bright):
        panel.finish_mesh()
    wipers = Panel('Parked blades', SEAL)
    wipers.grid([[crown(.88 - .042 * t + d, .04 + .724 * t, s, .005)
                  for d in (-.012, .012)] for t in samples(6)], s < 0)
    wipers.grid([[crown(.964 - .104 * t + d, .676 - .379 * t, s, .009)
                  for d in (-.009, .009)] for t in samples(4)], s < 0)
    wipers.finish_mesh()
    high_stop = Panel('High mounted stop lamp', RED)
    high_stop.grid([[crown(x, u, s, .004) for x in (-.891, -.863)]
                    for u in (0, .13, .26)], s < 0)
    high_stop.finish_mesh()


def doors(s):
    shut = Panel('Four door reveals', VOID)
    for path in (
        [(-1.245, belt(-1.245)), (-1.245, .945), (-1.241, .925), (-1.24, .906), (-1.234, .871), (-1.22, .841), (-1.182, .782),
         (-1.09, .693), (-1.001, .595), (-.94, .498), (-.912, .425),
         (-.877, .302), (-.849, .259), (-.8, .241)],
        [(-.09, belt(-.09)), (-.09, .884), (-.092, .865), (-.094, .84), (-.097, .809), (-.102, .792), (-.105, .753),
         (-.108, .681), (-.117, .555), (-.126, .425), (-.147, .316), (-.178, .241)],
        [(.866, belt(.866)), (.868, .854), (.874, .834), (.877, .816), (.882, .799), (.884, .784), (.893, .756),
         (.904, .695), (.925, .568), (.935, .426), (.927, .309), (.9, .255), (.866, .241)]
    ):
        shut.grid([[side(x + dx, y, s, .0038) for dx in (-.004, .004)]
                   for x, y in path], s < 0)
    shut.grid([[side(x, .241 + dy, s, .004) for dy in (-.004, .004)]
               for x in (-.8, -.59, -.38, -.178, .11, .47, .72, .866)], s < 0)
    shut.finish_mesh()
    skirt = Panel('Pinched rocker caps', BLACK)
    skirt.grid([[side(x, y, s, dz) for y, dz in ((.132, -.03), (.144, .016),
                                                    (.168, .014), (.193, .001))]
                for x in (-.998, -.923, -.68, -.34, .21, .54, .84, .976, 1.016)], s < 0)
    skirt.finish_mesh()
    inlay = Panel('Rocker inlay', STEEL)
    inlay.grid([[side(x, h, s, .018), side(x, h + .009, s, .018)]
                for x, h in ((-.967, .173), (-.82, .153), (-.59, .15),
                             (-.14, .149), (.31, .15), (.725, .154), (.947, .169))], s < 0)
    inlay.finish_mesh()
    if s > 0:
        fuel = Panel('Fuel filler door', BLACK)
        fuel.grid([[side(-1.876 + r * cos(t * 2 * pi), .685 + r * sin(t * 2 * pi), s, .004)
                    for r in (.088, .083)] for t in samples(20)])
        fuel.finish_mesh()
    pocket = Panel('Grip recesses', BLACK)
    bar = Panel('Flush door handles', SATIN)
    for x in (-.978, .071):
        y = belt(x) - .116
        for panel, r, h, d in ((pocket, .094, .021, .005), (bar, .08, .011, .012)):
            panel.grid([[side(x + r * t, y + k * h * w - .004 * t, s, d + f)
                         for k, f in ((-1, 0), (-.6, .004), (.6, .004), (1, 0))]
                        for t, w in ((-1, .35), (-.89, 1), (.83, 1), (1, .34))], s < 0)
    pocket.finish_mesh()
    bar.finish_mesh()


def mirrors(s):
    housing = Panel('Mirror upper shells', BODY)
    base = Panel('Mirror plinths', BLACK)
    lens = Panel('Wing mirror glass', ("chrome", 0x718897))
    repeat = Panel('Indicator lenses', ALLOY)
    stalk = []
    for z, x, y, w, h in ((.762, .76, .918, .084, .045),
                          (.864, .725, .946, .041, .027),
                          (.945, .684, .98, .045, .03)):
        stalk.append([(x + w * cos(t * 2 * pi), y + h * sin(t * 2 * pi), s * z)
                      for t in samples(6)])
    base.grid(stalk, s > 0)
    rings = []
    for z, x, y, w, h in ((.868, .684, .987, .042, .027),
                          (.902, .681, .999, .074, .057),
                          (.98, .659, 1.007, .079, .062),
                          (1.05, .633, 1.013, .064, .055),
                          (1.079, .624, 1.012, .038, .039),
                          (1.087, .622, 1.012, 0, 0)):
        rings.append([(x + dx * w, y + dy * h, s * z) for dx, dy in (
            (1, 0), (.86, .54), (.48, .881), (-.54, 1), (-.88, .76),
            (-1, .62), (-1.06, -.52), (-.87, -.72), (-.42, -.99),
            (.46, -.832), (.94, -.173), (1, 0)
        )])
    for i in range(11):
        panel = housing if i < 4 else lens if i == 5 else repeat if i == 10 else base
        panel.grid([row[i:i + 2] for row in rings], s > 0)
    base.face(rings[0], s > 0)
    for panel in (housing, base, lens, repeat):
        panel.finish_mesh()


def fascia(x, s):
    bumper = Panel('Compound bumper', BODY)
    rows = []
    for h in levels(x, lower(x)):
        if h == belt(x):
            rows.append([hood(x, u, s) for u in TREADS])
        else:
            rows.append([(outer(x, h, z), h, z * s) for z in
                         (skin(x, h) * u for u in TREADS)])
    bumper.grid(rows, s * x < 0)
    bumper.finish_mesh()
    floor = Panel('Valance return', VOID)
    floor.grid([rows[0], [(rows[0][-1][0], h, z) for _, h, z in rows[0]]], s * x > 0)
    floor.finish_mesh()

    def patch(name, material, bounds, d=.009, relief=0):
        panel = Panel(name, material)
        band = []
        count = max(1, round(max(hi - lo for _, lo, hi in bounds) / .068))
        for z, lo, hi in bounds:
            row = []
            for t in samples(count):
                h = mix(lo, hi, t)
                depth = d + relief * t
                row.append((outer(x, h, z) + (depth if x > 0 else -depth), h, z * s))
            band.append(row)
        panel.grid(band, x * s > 0)
        panel.finish_mesh()

    def strip(name, material, points, thickness, d=.016):
        patch(name, material, [(z, h, h + thickness) for z, h in points], d)

    if x > 0:
        patch('Lower intake lip', STEEL, [(0, .193, .49), (.21, .193, .491), (.376, .197, .494),
              (.497, .211, .478), (.537, .224, .425), (.561, .231, .265)], .005)
        patch('Deep central intake', VOID, [(0, .207, .478), (.21, .207, .48), (.376, .211, .481),
              (.485, .222, .467), (.522, .237, .419), (.55, .242, .267)], .011)
        for i in range(5):
            h = .237 + .046 * i
            strip('Radiator ribs', BLACK if i % 2 else ("metal", 0x303946),
                  [(0, h), (.361, h + .004), (.527 - i * .012, h + .018)], .012, .017)
        for i in range(1, 9):
            z = i * .056
            patch('Intake vanes', BLACK, [(z, .22, .462), (z + .008, .22, .462)], .014)
        patch('Air curtain', VOID, [(.569, .268, .313), (.614, .227, .494),
              (.692, .214, .499), (.746, .234, .487), (.776, .274, .444),
              (.79, .369, .428)], .013)
        for i in range(3):
            h = .272 + .057 * i
            strip('Air curtain blades', STEEL, [(.615, h), (.686, h + .003),
                  (.75, h + .026)], .014, .022)
        patch('Lower splitter', BLACK, [(0, .133, .17), (.32, .136, .17),
              (.537, .144, .184), (.689, .141, .198), (.785, .15, .196),
              (.818, .161, .183)], .023, -.006)
        patch('Dark nose bridge', BLACK, [(0, .574, .623), (.19, .579, .628),
              (.31, .581, .638), (.406, .578, .642)], .008)
        strip('Nose blade', SATIN, [(0, .614), (.176, .619), (.374, .631)], .007)
        patch('Sculpted headlamp binnacles', BLACK, [(.308, .61, .638),
              (.387, .564, .65), (.53, .549, .663), (.661, .56, .684),
              (.744, .583, .696), (.794, .619, .688), (.817, .651, .674)], .014)
        patch('Optical reflector', ("chrome", 0x586779), [(.385, .599, .626),
              (.47, .569, .636), (.59, .575, .649), (.687, .599, .653),
              (.738, .636, .662)], .021)
        for j in range(3):
            z = .439 + j * .085
            y = .592 + .006 * j * j
            patch('Matrix projector', WHITE, [(z, y, y + .02), (z + .012, y - .013, y + .03),
                  (z + .049, y - .012, y + .029), (z + .062, y, y + .018)], .026)
        strip('Daylight signature', WHITE, [(.327, .624), (.396, .634), (.536, .645),
              (.661, .666), (.743, .677), (.795, .669)], .015, .022)
        strip('Light hook', WHITE, [(.616, .567), (.687, .578), (.753, .613),
              (.794, .661)], .013, .024)
        strip('Amber corners', ("lamp", 0xFF922C), [(.786, .641), (.813, .659)], .011, .023)
    else:
        patch('Liftback shadow', BLACK, [(0, .719, .813), (.275, .723, .815),
              (.47, .703, .817), (.602, .692, .839), (.734, .705, .848),
              (.814, .756, .845), (.838, .804, .832)], .012)
        patch('Ruby optics', ("glass", 0x7A0A1A), [(.327, .743, .808), (.47, .714, .815),
              (.612, .706, .83), (.738, .722, .841), (.815, .785, .837)], .019)
        strip('Horizon lamp', RED, [(0, .781), (.264, .783), (.421, .792), (.602, .809),
              (.728, .82), (.811, .812)], .016, .026)
        strip('Gullwing stop light', RED, [(.416, .775), (.566, .728), (.654, .731),
              (.733, .749), (.803, .803)], .018, .03)
        for j in range(5):
            z = .546 + .038 * j
            patch('Prism lenses', RED, [(z, .752 + .003 * j, .782 + .004 * j),
                  (z + .013, .749 + .003 * j, .783 + .004 * j)], .025)
        patch('Number plate surround', BLACK, [(0, .496, .663), (.11, .496, .662), (.237, .5, .661),
              (.3, .525, .647), (.322, .564, .636)], .015)
        patch('Plate', ALLOY, [(0, .528, .631), (.209, .528, .63), (.216, .534, .625)], .021)
        patch('Diffuser apron', BLACK, [(0, .179, .344), (.164, .182, .342), (.333, .185, .34),
              (.524, .193, .376), (.65, .203, .399), (.753, .216, .372),
              (.801, .258, .33)], .018)
        strip('Reflectors', ("glass", 0xAE1022), [(.554, .402), (.67, .417),
              (.754, .414)], .024, .011)
        patch('Bright exhaust outlet', SATIN, [(.463, .257, .292), (.488, .241, .316),
              (.651, .25, .324), (.699, .268, .303)], .033)
        patch('Exhaust inner wall', VOID, [(.48, .266, .288), (.5, .252, .306),
              (.646, .262, .313), (.682, .275, .297)], .039)
        for z in (.119, .279, .388):
            fin = Panel('Diffuser strake', BLACK)
            fin.grid([[(outer(x, h, u) - d, h, s * u) for u, d in
                       ((z, .006), (z, .044), (z + .014, .044), (z + .014, .006))]
                      for h in (.177, .237, .318)], s > 0)
            fin.finish_mesh()


def corners(s):
    def wrap(name, finish, tip, stations, lift):
        panel = Panel(name, finish)
        end, z, bottom, top, d = tip
        band = [[(outer(end, y, z) + d, y, z * s) for y in (bottom, top)]]
        for x, lo, hi in stations:
            band.append([side(x, h, s, lift) for h in (lo, hi)])
        panel.grid(band, end * s > 0)
        panel.finish_mesh()

    wrap('Swept headlight bezels', BLACK, (2.37, .793, .618, .688, .014), (
        (2.37, .634, .686), (2.34, .647, .688), (2.29, .663, .695),
        (2.22, .675, .702), (2.13, .695, .711), (2.04, .711, .715)
    ), .005)
    wrap('Side markers', ("lamp", 0xFF922C), (2.37, .793, .65, .666, .023), (
        (2.37, .651, .666), (2.34, .66, .673), (2.29, .676, .684),
        (2.22, .685, .692), (2.13, .7, .705)
    ), .011)
    wrap('Rear quarter bezels', BLACK, (-2.37, .811, .756, .845, -.012), (
        (-2.37, .764, .843), (-2.337, .771, .841), (-2.28, .778, .837),
        (-2.18, .79, .834), (-2.04, .81, .838), (-1.93, .835, .84)
    ), .005)
    wrap('Rear quarter lenses', ("glass", 0x880D1D), (-2.37, .811, .785, .837, -.019), (
        (-2.37, .777, .835), (-2.337, .782, .834), (-2.28, .787, .83),
        (-2.18, .801, .829), (-2.04, .818, .833)
    ), .009)
    wrap('Rear quarter lamps', RED, (-2.37, .811, .812, .828, -.026), (
        (-2.37, .807, .823), (-2.337, .803, .819), (-2.28, .805, .821),
        (-2.18, .811, .824), (-2.04, .822, .831), (-1.961, .832, .835)
    ), .013)


def wheel(s, axle, tag):
    def point(r, a, depth):
        return axle + r * cos(a), HUB + r * sin(a), s * (TRACK + depth)

    def turned(name, finish, profile, segments=32):
        panel = Panel(name, finish, tag)
        panel.grid([[point(r, t * 2 * pi, d) for r, d in profile]
                    for t in samples(segments)], s < 0)
        panel.finish_mesh(.97)

    tire = ("rubber", 0x202228)
    turned('Rounded tire shoulders', tire, [
        (.245, -.115), (.305, -.115), (.335, -.104), (.346, -.078),
        (.346, .078), (.337, .104), (.313, .12), (.283, .124), (.253, .117),
    ])
    turned('Sidewall bead', SEAL, [(.303, .123), (.298, .126), (.289, .126)])
    turned('Forged rim', ALLOY, [(.254, .114), (.252, .125), (.239, .125), (.233, .116)])
    turned('Barrel', BLACK, [(.233, .116), (.233, -.115), (.245, -.115)])
    turned('Vented brake rotors', STEEL, [(.19, .043), (.19, .057), (.077, .057)], 24)
    turned('Bell', BLACK, [(.083, .057), (.077, .092), (0, .092)], 16)
    turned('Polished center caps', SATIN, [(.046, .089), (.041, .117), (.034, .118)], 16)
    turned('Hub centers', BLACK, [(.034, .118), (0, .118)], 16)
    bores = Panel('Drilled disc faces', BLACK, tag)
    for i in range(16):
        bx, by, bz = point(.165 if i % 2 else .174, pi * i / 8, .058)
        bores.face([(bx + .005 * cos(j * pi / 2), by + .005 * sin(j * pi / 2), bz)
                    for j in range(4)], s < 0)
    bores.finish_mesh()
    spokes = Panel('Swept twin spokes', ALLOY, tag)
    bevel = Panel('Diamond cut edges', SATIN, tag)
    shadow = Panel('Spoke recesses', ("metal", 0x374352), tag)
    studs = Panel('Wheel bolts', SATIN, tag)
    for i in range(5):
        a = i * 2 * pi / 5
        for k in (-1, 1):
            rows = []
            for r, sweep, divergence, half, d in (
                (.039, -.19, .303, .305, .11), (.107, -.057, .102, .11, .103),
                (.19, .025, .137, .063, .122), (.241, .088, .205, .056, .122)
            ):
                angle = a + sweep + k * divergence
                rows.append([point(r, angle + half * scale, d + lift)
                             for scale, lift in ((-1.24, -.034), (-1, -.004),
                                                 (-.52, 0), (.86, 0), (1.29, -.033))])
            for j, panel in enumerate((shadow, bevel, spokes, shadow)):
                panel.grid([row[j:j + 2] for row in rows], s < 0)
        bx, by, bz = point(.057, a + .06, .114)
        studs.face([(bx + .009 * cos(j * pi / 3), by + .009 * sin(j * pi / 3), bz)
                    for j in range(6)], s < 0)
    for panel in (studs, spokes, bevel, shadow):
        panel.finish_mesh()
    caliper = Panel('Fixed calipers', ("metal", 0xB93321))
    rows = []
    for k, dr in ((-.425, .014), (-.32, 0), (0, -.003), (.32, 0), (.425, .014)):
        a = k + (pi if tag == 1 else 0)
        rows.append([point(r, a, d) for r, d in (
            (.205 - dr, .029), (.205 - dr, .072), (.194 - dr, .084),
            (.144 + dr, .084), (.127 + dr, .074), (.127 + dr, .029)
        )])
    caliper.grid(rows, s < 0)
    caliper.face(rows[0], s < 0)
    caliper.face(rows[-1], s > 0)
    caliper.finish_mesh()


def build():
    for s in (1, -1):
        shell(s)
        greenhouse(s)
        mirrors(s)
        doors(s)
        corners(s)
        for x in ENDS:
            fascia(x, s)
        for tag, axle in enumerate(AXLES, 1):
            wheel(s, axle, tag)
