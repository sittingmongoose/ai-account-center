export const mast = [0, 1.74, 0],
  hub = [-7.48, 0.98, 0.24],
  materials = { paint: 0, glass: 1, metal: 2, rubber: 3, beacon: 4, port: 5, starboard: 6, lamp: 7, blade: 8 };
export function rescueCraft(T) {
  const M = Math,
    PI = M.PI,
    sin = M.sin,
    cos = M.cos;
  const lin = (h) =>
    [16, 8, 0].map((s) => {
      const c = ((h >> s) & 255) / 255;
      return c <= 0.04045 ? c / 12.92 : M.pow((c + 0.055) / 1.055, 2.4);
    });
  const [VE, VD, YE, WH, GL, DK, ST, MT, BK, BL, EX, IN, SE, RD, GN, LM, HM, OR] = [
    0xfa380b, 0xa92408, 0xffbd0d, 0xf7f9f1, 0x16406b, 0x161a20, 0x7a8492, 0x2b3038, 0x0b0c0e, 0x191d22,
    0x4a3b31, 0x20262f, 0x35424f, 0xff2413, 0x17e05c, 0xffe9b0, 0xe9edf2, 0xd8541e,
  ].map(lin);
  const p = [],
    f = [],
    j = [],
    ix = [];
  const v = (x, y, z, c, m, a = 0, b = 0) => (
    p.push(x, y, z),
    f.push(c[0], c[1], c[2], m),
    j.push(a, b),
    p.length / 3 - 1
  );
  const q = (a, b, c, d) => ix.push(a, b, c, a, c, d);
  const fan = (r) => {
    for (let k = 1; k < r.length - 1; k++) ix.push(r[0], r[k], r[k + 1]);
  };
  const loft = (rs, c0 = 0, c1 = 0) => {
    for (let s = 0; s < rs.length - 1; s++) {
      const A = rs[s],
        B = rs[s + 1],
        n = A.length;
      for (let k = 0; k < n; k++) q(A[k], A[(k + 1) % n], B[(k + 1) % n], B[k]);
    }
    if (c0) fan(rs[0]);
    if (c1) fan([...rs[rs.length - 1]].reverse());
  };
  const shp = (t) => (t < 0 ? -1 : 1) * M.pow(M.abs(t), 0.79);
  const rp = (x, cy, cz, h, w, a) => [x, cy + shp(sin(a)) * h, cz + shp(cos(a)) * w];
  const sections = [
    [3.22, -0.395, 0.049, 0.118],
    [3.195, -0.38, 0.148, 0.35],
    [3.136, -0.353, 0.281, 0.571],
    [3.005, -0.305, 0.432, 0.777],
    [2.828, -0.236, 0.57, 0.903],
    [2.605, -0.149, 0.718, 1.008],
    [2.365, -0.049, 0.854, 1.079],
    [2.089, 0.001, 0.952, 1.124],
    [1.75, 0.039, 1.022, 1.141],
    [1.4, 0.063, 1.052, 1.145],
    [0.7, 0.068, 1.068, 1.142],
    [-0.06, 0.068, 1.073, 1.139],
    [-0.835, 0.077, 1.059, 1.116],
    [-1.207, 0.122, 0.998, 1.045],
    [-1.484, 0.167, 0.917, 0.948],
    [-1.792, 0.211, 0.781, 0.789],
    [-2.198, 0.26, 0.604, 0.593],
    [-2.67, 0.313, 0.446, 0.429],
    [-3.282, 0.375, 0.351, 0.339],
    [-4.6, 0.459, 0.279, 0.272],
    [-5.79, 0.538, 0.225, 0.212],
    [-6.8, 0.595, 0.192, 0.172],
    [-7.52, 0.62, 0.162, 0.135],
  ];
  const tube = (pts, rs, c, m, a = 0, b = 0, seg = 6) => {
    const rings = pts.map((P, pi) => {
      const A = pts[M.max(0, pi - 1)],
        B = pts[M.min(pts.length - 1, pi + 1)];
      let tx = B[0] - A[0],
        ty = B[1] - A[1],
        tz = B[2] - A[2];
      const tl = M.hypot(tx, ty, tz) || 1;
      tx /= tl;
      ty /= tl;
      tz /= tl;
      const rf = M.abs(ty) < 0.9 ? [0, 1, 0] : [1, 0, 0];
      let u = [rf[1] * tz - rf[2] * ty, rf[2] * tx - rf[0] * tz, rf[0] * ty - rf[1] * tx];
      const ul = M.hypot(u[0], u[1], u[2]) || 1;
      u = [u[0] / ul, u[1] / ul, u[2] / ul];
      const w = [ty * u[2] - tz * u[1], tz * u[0] - tx * u[2], tx * u[1] - ty * u[0]];
      const r = Array.isArray(rs) ? rs[pi] : rs,
        ring = [];
      for (let k = 0; k < seg; k++) {
        const an = (k / seg) * 2 * PI,
          ca = cos(an) * r,
          sa = sin(an) * r;
        ring.push(
          v(
            P[0] + u[0] * ca + w[0] * sa,
            P[1] + u[1] * ca + w[1] * sa,
            P[2] + u[2] * ca + w[2] * sa,
            c,
            m,
            a,
            b,
          ),
        );
      }
      return ring;
    });
    loft(rings, 1, 1);
  };
  const obox = (C, U, V, W, c, m, a = 0, b = 0) => {
    const id = [];
    for (const su of [-1, 1])
      for (const sv of [-1, 1])
        for (const sw of [-1, 1])
          id.push(
            v(
              C[0] + su * U[0] + sv * V[0] + sw * W[0],
              C[1] + su * U[1] + sv * V[1] + sw * W[1],
              C[2] + su * U[2] + sv * V[2] + sw * W[2],
              c,
              m,
              a,
              b,
            ),
          );
    for (const F of [
      [0, 1, 3, 2],
      [4, 6, 7, 5],
      [0, 4, 5, 1],
      [2, 3, 7, 6],
      [0, 2, 6, 4],
      [1, 5, 7, 3],
    ])
      q(id[F[0]], id[F[1]], id[F[2]], id[F[3]]);
  };
  const box = (x, y, z, hx, hy, hz, c, m, a = 0, b = 0) =>
    obox([x, y, z], [hx, 0, 0], [0, hy, 0], [0, 0, hz], c, m, a, b);
  const foil = (secs, a) => {
    const rs = secs.map((S) => {
      const C = S[0],
        CH = S[1],
        TH = S[2],
        c = S[3],
        m = S[4],
        r = S[5];
      return [
        [-1, 0],
        [-0.55, 0.75],
        [0.3, 1],
        [1, 0],
        [0.3, -1],
        [-0.55, -0.75],
      ].map((o) =>
        v(
          C[0] + CH[0] * o[0] + TH[0] * o[1],
          C[1] + CH[1] * o[0] + TH[1] * o[1],
          C[2] + CH[2] * o[0] + TH[2] * o[1],
          c,
          m,
          a,
          r,
        ),
      );
    });
    loft(rs, 1, 1);
  };
  const extr = (poly, hz, cf) => {
    const n = poly.length;
    for (const sg of [1, -1]) {
      const ids = poly.map((P) => {
        const d = cf(P);
        return v(P[0], P[1], sg * hz, d[0], d[1]);
      });
      fan(sg > 0 ? ids : [...ids].reverse());
    }
    for (let k = 0; k < n; k++) {
      const A = poly[k],
        B = poly[(k + 1) % n],
        d = cf(A),
        e = (P, z) => v(P[0], P[1], z, d[0], d[1]);
      q(e(A, -hz), e(A, hz), e(B, hz), e(B, -hz));
    }
  };

  const ellipsoid = (x, y, z, h, w, l, c, m, n = 8) => {
    const bands = [-0.46, -0.22, 0.04, 0.29, 0.476].map((t) => {
      const ring = [];
      for (let i = 0; i < n; i++) {
        const a = (i / n) * 2 * PI;
        ring.push(v(x + h * cos(PI * t) * cos(a), y + w * sin(PI * t), z + l * cos(PI * t) * sin(a), c, m));
      }
      return ring;
    });
    loft(bands.reverse(), 1, 1);
  };
  const rings = sections.map(([x, y, h, w]) =>
    Array.from({ length: 20 }, (_, i) => v(...rp(x, y, 0, h, w, i * 0.1 * PI), VE, 9)),
  );
  loft(rings, 1, 1);
  const shellFaces = ix.length;
  const shellPoints = p.length;
  for (const side of [1, -1]) {
    for (const x of [-0.755, 1.034]) {
      const y = x > 0 ? -0.244 : -0.205;
      const z = x > 0 ? 1.135 : 1.104;
      box(x, y, z * side, 0.133, 0.032, 0.048, DK, 2);
      box(x, y + 0.021, (z + 0.04) * side, 0.105, 0.022, 0.031, ST, 2);
    }
    for (const [x, y, z] of [
      [1.84, -0.13, 1.122],
      [0.209, -0.053, 1.157],
      [0.209, 0.458, 1.105],
      [-1.212, -0.16, 1.003],
    ]) {
      box(x, y, z * side, 0.042, 0.062, 0.041, VD, 2);
    }
    const pods = [
      [1.76, -0.605, 0.05, 0.052, 0.887],
      [1.61, -0.591, 0.096, 0.128, 0.969],
      [1.45, -0.588, 0.125, 0.164, 1.009],
      [1.09, -0.579, 0.155, 0.166, 1.046],
      [-0.21, -0.543, 0.154, 0.174, 1.057],
      [-1.012, -0.472, 0.153, 0.149, 1.035],
      [-1.42, -0.382, 0.076, 0.148, 0.905],
      [-1.638, -0.258, 0.038, 0.075, 0.738],
    ];
    loft(
      pods.map(([x, y, h, w, z]) =>
        Array.from({ length: 8 }, (_, i) =>
          v(...rp(x, y, z * side, h, w, i * 0.25 * PI), x > 1.5 ? WH : VE, 0),
        ),
      ),
      1,
      1,
    );
    ellipsoid(1.451, -0.584, 1.177 * side, 0.129, 0.069, 0.064, side > 0 ? GN : RD, side > 0 ? 6 : 5, 6);
    tube(
      [
        [-1.01, -0.75, side * 0.93],
        [-0.991, -1.066, side * 1.122],
        [-0.942, -1.113, side * 1.172],
        [1.133, -1.113, side * 1.172],
        [1.163, -1.036, side * 1.031],
        [1.09, -0.74, side * 0.83],
      ],
      0.034,
      ST,
      2,
      0,
      0,
      5,
    );
    for (const x of [-0.856, 0.813]) box(x, -1.107, 1.09 * side, 0.244, 0.039, 0.143, DK, 3);
  }
  const nacelle = [
    [1.28, 0.979, 0.083, 0.351],
    [1.15, 1.03, 0.186, 0.503],
    [0.78, 1.085, 0.307, 0.674],
    [0.357, 1.079, 0.354, 0.681],
    [-0.83, 1.042, 0.387, 0.626],
    [-1.343, 1.013, 0.35, 0.574],
    [-1.908, 0.877, 0.251, 0.43],
    [-2.198, 0.715, 0.143, 0.284],
    [-2.345, 0.672, 0.073, 0.193],
  ];
  loft(
    nacelle.map(([x, y, h, w]) =>
      Array.from({ length: 12 }, (_, i) => v(...rp(x, y, 0, h, w, (i * PI) / 6), i >= 6 ? VE : WH, 0)),
    ),
    1,
    1,
  );
  for (const side of [1, -1]) {
    const z = side * 0.527;
    tube(
      [
        [0.3, 1.16, z],
        [0.671, 1.174, z],
        [1.006, 1.25, side * 0.544],
      ],
      [0.182, 0.188, 0.16],
      WH,
      0,
      0,
      0,
      8,
    );
    tube(
      [
        [0.996, 1.249, side * 0.544],
        [1.019, 1.258, side * 0.546],
      ],
      [0.131, 0.125],
      DK,
      2,
      0,
      0,
      8,
    );
    tube(
      [
        [-0.987, 1.227, 0.42 * side],
        [-1.507, 1.22, 0.524 * side],
        [-1.99, 1.202, 0.53 * side],
      ],
      [0.149, 0.158, 0.141],
      EX,
      2,
      0,
      0,
      8,
    );
    tube(
      [
        [-1.988, 1.202, 0.53 * side],
        [-2.004, 1.201, 0.53 * side],
      ],
      0.119,
      BK,
      3,
      0,
      0,
      8,
    );
    for (let i = 0; i < 6; i++)
      box(-0.943 + i * 0.154, 1.162, (0.608 + i * 0.009) * side, 0.035, 0.095, 0.036, MT, 2);
    box(-1.18, 0.871, 0.736 * side, 0.292, 0.046, 0.14, VE, 0);
  }
  tube(
    [
      [0, 1.22, 0],
      [0, 1.5, 0],
    ],
    [0.19, 0.13],
    WH,
    0,
  );
  tube(
    [
      [0, 1.48, 0],
      [0, 1.56, 0],
    ],
    0.22,
    MT,
    2,
  );
  tube(
    [
      [0, 1.56, 0],
      [0, 1.62, 0],
    ],
    0.2,
    ST,
    2,
    1,
  );
  tube(
    [
      [0, 1.5, 0],
      [0, 1.74, 0],
    ],
    0.045,
    MT,
    2,
    1,
  );
  tube(
    [
      [0, 1.64, 0],
      [0, 1.8, 0],
    ],
    0.15,
    MT,
    2,
    1,
  );
  tube(
    [
      [0, 1.8, 0],
      [0, 1.86, 0],
    ],
    [0.15, 0.03],
    VE,
    0,
    1,
  );
  tube(
    [
      [-1.62, 1.28, 0],
      [-1.62, 1.4, 0],
    ],
    [0.05, 0.025],
    RD,
    4,
  );
  const BSEC = [
    [0.4, 0.16, 0.055, -0.12, 0, MT],
    [0.95, 0.19, 0.045, -0.1, 0, BL],
    [2.3, 0.195, 0.036, -0.07, 0.01, BL],
    [3.9, 0.18, 0.03, -0.04, 0.05, BL],
    [4.8, 0.16, 0.026, -0.02, 0.11, BL],
    [4.86, 0.155, 0.025, -0.02, 0.12, YE],
    [5.3, 0.085, 0.02, 0, 0.3, YE],
  ];
  for (let b = 0; b < 4; b++) {
    const ph = 0.45 + (b * PI) / 2,
      sd = [cos(ph), 0, sin(ph)],
      tg = [-sin(ph), 0, cos(ph)];
    obox(
      [sd[0] * 0.3, 1.74, sd[2] * 0.3],
      [sd[0] * 0.17, 0, sd[2] * 0.17],
      [0, 0.075, 0],
      [tg[0] * 0.07, 0, tg[2] * 0.07],
      MT,
      2,
      1,
      0.3,
    );
    tube(
      [
        [sd[0] * 0.1 + tg[0] * 0.16, 1.6, sd[2] * 0.1 + tg[2] * 0.16],
        [sd[0] * 0.34 + tg[0] * 0.06, 1.72, sd[2] * 0.34 + tg[2] * 0.06],
      ],
      0.014,
      ST,
      2,
      1,
      0.25,
      4,
    );
    foil(
      BSEC.map((S) => {
        const ct = cos(S[3]),
          st = sin(S[3]);
        return [
          [sd[0] * S[0] - tg[0] * S[4], 1.74 + S[0] * 0.03, sd[2] * S[0] - tg[2] * S[4]],
          [tg[0] * ct * S[1], st * S[1], tg[2] * ct * S[1]],
          [-tg[0] * st * S[2], ct * S[2], -tg[2] * st * S[2]],
          S[5],
          8,
          S[0],
        ];
      }),
      1,
    );
  }
  extr(
    [
      [-6.5, 0.55],
      [-6.98, 1.32],
      [-7.3, 1.7],
      [-7.7, 1.68],
      [-7.95, 1.32],
      [-7.9, 0.45],
      [-7.6, -0.02],
      [-7.22, 0.24],
      [-6.85, 0.4],
    ],
    0.085,
    (P) => (P[1] > 1.42 ? [YE, 0] : [VE, 0]),
  );
  extr(
    [
      [-7.05, 0.32],
      [-7.52, -0.3],
      [-7.84, -0.26],
      [-7.82, 0.34],
    ],
    0.05,
    () => [VD, 0],
  );
  foil(
    [
      [-1.02, 0.24, YE],
      [-0.5, 0.29, VE],
      [0, 0.3, VE],
      [0.5, 0.29, VE],
      [1.02, 0.24, YE],
    ].map((S) => [
      [-5.55 - M.abs(S[0]) * 0.1, 0.6 + M.abs(S[0]) * 0.07, S[0]],
      [-S[1], 0, 0],
      [0, 0.032, 0],
      S[2],
      0,
      0,
    ]),
    0,
  );
  box(-7.586, 1.699, 0, 0.08, 0.042, 0.066, RD, 4);
  tube(
    [
      [-7.84, 0.93, 0],
      [-8.018, 0.922, 0],
    ],
    [0.098, 0.052],
    LM,
    7,
  );
  tube(
    [
      [-7.48, 0.98, 0.05],
      [-7.48, 0.98, 0.3],
    ],
    0.075,
    MT,
    2,
    2,
  );
  tube(
    [
      [-7.48, 0.98, 0.3],
      [-7.48, 0.98, 0.38],
    ],
    [0.075, 0.02],
    VE,
    0,
    2,
  );
  tube(
    [
      [-7.48, 0.98, -0.08],
      [-7.48, 0.98, -0.16],
    ],
    [0.06, 0.05],
    MT,
    2,
    2,
  );
  const TSEC = [
    [0.12, 0.088, 0.03, BL],
    [0.45, 0.098, 0.025, BL],
    [0.74, 0.088, 0.021, BL],
    [0.78, 0.085, 0.02, YE],
    [0.88, 0.05, 0.017, YE],
  ];
  for (let b = 0; b < 4; b++) {
    const ph = PI / 4 + (b * PI) / 2,
      sd = [cos(ph), sin(ph), 0],
      tg = [-sin(ph), cos(ph), 0],
      cp = cos(0.42),
      sp = sin(0.42);
    foil(
      TSEC.map((S) => [
        [hub[0] + sd[0] * S[0], hub[1] + sd[1] * S[0], hub[2]],
        [tg[0] * sp * S[1], tg[1] * sp * S[1], cp * S[1]],
        [tg[0] * cp * S[2], tg[1] * cp * S[2], -sp * S[2]],
        S[3],
        8,
        S[0],
      ]),
      2,
    );
  }
  for (const s of [1, -1]) {
    tube(
      [
        [2.6, -1.06, s * 0.96],
        [2.18, -1.4, s * 0.96],
        [1.3, -1.5, s * 0.96],
        [0, -1.52, s * 0.96],
        [-1.2, -1.5, s * 0.96],
        [-1.85, -1.36, s * 0.96],
        [-2.08, -1.12, s * 0.96],
      ],
      0.055,
      BK,
      3,
    );
    tube(
      [
        [1.12, -0.55, s * 0.83],
        [1.1, -1.46, s * 0.96],
      ],
      0.048,
      MT,
      2,
    );
    tube(
      [
        [-0.95, -0.54, s * 0.84],
        [-0.98, -1.46, s * 0.96],
      ],
      0.048,
      MT,
      2,
    );
    tube(
      [
        [1.12, -0.52, s * 0.72],
        [1.11, -0.78, s * 0.84],
      ],
      0.07,
      VE,
      0,
    );
    tube(
      [
        [-0.95, -0.5, s * 0.74],
        [-0.96, -0.76, s * 0.86],
      ],
      0.07,
      VE,
      0,
    );
  }
  for (const cx of [1.11, -0.97])
    tube(
      [
        [cx, -1.08, -0.9],
        [cx, -1.08, 0.9],
      ],
      0.046,
      ST,
      2,
    );
  box(0.5, 0.84, 1.09, 0.12, 0.081, 0.365, VE, 0);
  tube(
    [
      [0.5, 0.98, 1.0],
      [0.5, 0.86, 1.26],
    ],
    0.024,
    MT,
    2,
  );
  tube(
    [
      [0.36, 0.74, 1.3],
      [0.64, 0.74, 1.3],
    ],
    0.11,
    MT,
    2,
    0,
    0,
    8,
  );
  for (const hx of [0.36, 0.64])
    tube(
      [
        [hx - 0.02, 0.74, 1.3],
        [hx + 0.02, 0.74, 1.3],
      ],
      0.135,
      YE,
      0,
      0,
      0,
      8,
    );
  tube(
    [
      [0.5, 0.64, 1.34],
      [0.5, 0.2, 1.36],
    ],
    0.011,
    ST,
    2,
    0,
    0,
    4,
  );
  box(0.5, 0.13, 1.36, 0.05, 0.08, 0.05, YE, 0);

  tube(
    [
      [-0.2, -0.95, 0],
      [-0.2, -1.1, 0],
    ],
    [0.045, 0.02],
    RD,
    4,
  );

  tube(
    [
      [1.955, -0.674, 0],
      [1.955, -1.103, 0],
    ],
    [0.174, 0.101],
    ST,
    2,
  );
  ellipsoid(1.973, -1.184, 0, 0.226, 0.204, 0.212, DK, 2);
  tube(
    [
      [2.102, -1.213, 0],
      [2.181, -1.234, 0],
    ],
    0.128,
    ST,
    2,
    0,
    0,
    8,
  );
  tube(
    [
      [2.185, -1.235, 0],
      [2.19, -1.236, 0],
    ],
    0.104,
    GL,
    1,
    0,
    0,
    8,
  );
  for (const side of [-1, 1]) {
    tube(
      [
        [2.868, -0.573, 0.445 * side],
        [3.096, -0.556, 0.474 * side],
      ],
      [0.143, 0.092],
      DK,
      2,
      0,
      0,
      8,
    );
    tube(
      [
        [3.092, -0.556, 0.474 * side],
        [3.108, -0.551, 0.474 * side],
      ],
      [0.079, 0.069],
      LM,
      7,
      0,
      0,
      8,
    );
  }
  tube(
    [
      [2.27, -0.772, 0.124],
      [2.806, -1.103, 0.134],
    ],
    0.024,
    BK,
    3,
    0,
    0,
    5,
  );
  tube(
    [
      [-3.37, 0.162, 0],
      [-3.568, -0.32, 0],
    ],
    [0.04, 0.02],
    DK,
    2,
    0,
    0,
    4,
  );
  tube(
    [
      [-2.296, 0.666, 0],
      [-2.772, 1.126, 0],
    ],
    [0.049, 0.023],
    DK,
    2,
    0,
    0,
    4,
  );
  box(0.2, -0.662, 0, 1.637, 0.048, 0.821, IN, 3);
  box(-1.206, 0.036, 0, 0.062, 0.752, 0.9, IN, 3);
  box(-0.571, -0.397, -0.205, 0.617, 0.092, 0.491, OR, 3);
  box(-0.522, -0.43, 0.54, 0.463, 0.066, 0.215, SE, 3);
  loft(
    [
      [2.591, -0.141, 0.091, 0.424],
      [2.319, -0.091, 0.142, 0.704],
      [2.029, -0.088, 0.195, 0.731],
      [1.861, -0.081, 0.197, 0.725],
    ].map(([x, y, h, w]) => Array.from({ length: 8 }, (_, i) => v(...rp(x, y, 0, h, w, (i * PI) / 4), DK, 3))),
    1,
    1,
  );
  box(1.862, 0.112, 0, 0.067, 0.032, 0.622, BK, 3);
  box(1.853, -0.052, 0, 0.039, 0.105, 0.274, MT, 2);
  for (const side of [1, -1]) {
    const seat = side * 0.494;
    const fore = side > 0 ? 1.068 : 1.194;
    tube(
      [
        [fore - 0.032, 0.286, seat - 0.174],
        [fore + 0.161, 0.116, seat - 0.165],
        [fore + 0.22, -0.179, seat - 0.149],
      ],
      0.03,
      YE,
      3,
      0,
      0,
      4,
    );
    tube(
      [
        [fore - 0.032, 0.286, seat + 0.174],
        [fore + 0.161, 0.116, seat + 0.165],
        [fore + 0.22, -0.179, seat + 0.149],
      ],
      0.03,
      YE,
      3,
      0,
      0,
      4,
    );
    box(fore, -0.39, seat, 0.312, 0.15, 0.286, SE, 3);
    box(fore - 0.252, 0.055, seat, 0.102, 0.386, 0.286, SE, 3);
    box(fore - 0.254, 0.54, seat, 0.079, 0.154, 0.191, SE, 3);
    ellipsoid(fore, 0.017, seat, 0.219, 0.369, 0.29, OR, 3, 7);
    tube(
      [
        [fore, 0.24, seat],
        [fore + 0.048, 0.46, seat],
      ],
      0.123,
      IN,
      3,
    );
    ellipsoid(fore + 0.046, 0.512, seat, 0.202, 0.232, 0.221, HM, 0);
    ellipsoid(fore + 0.171, 0.517, seat, 0.133, 0.141, 0.191, BK, 3, 7);
    tube(
      [
        [fore + 0.066, 0.167, seat + side * 0.177],
        [fore + 0.29, 0.005, seat + side * 0.208],
        [fore + 0.496, 0.102, seat + side * 0.068],
      ],
      0.085,
      OR,
      3,
      0,
      0,
      5,
    );
    tube(
      [
        [fore + 0.47, -0.49, seat + 0.058 * side],
        [fore + 0.516, 0.153, seat + 0.064 * side],
      ],
      0.032,
      MT,
      2,
      0,
      0,
      5,
    );
    tube(
      [
        [fore + 0.038, 0.503, seat + side * 0.211],
        [fore + 0.06, 0.501, seat + side * 0.252],
      ],
      0.086,
      MT,
      2,
      0,
      0,
      6,
    );
  }

  const g = new T.BufferGeometry();
  g.setAttribute('position', new T.Float32BufferAttribute(p, 3));
  g.setIndex(ix);
  g.computeVertexNormals();
  g.setAttribute('finish', new T.Float32BufferAttribute(f, 4));
  g.setAttribute('joint', new T.Float32BufferAttribute(j, 2));
  const coat = new T.BufferGeometry();
  const shell = ix.slice(0, shellFaces);
  const coordinates = p.slice(0, shellPoints);
  const normals = Array.from(g.attributes.normal.array.subarray(0, shellPoints));
  const glazing = Array((shellPoints / 3) * 2).fill(0);
  for (const k of [1, 2]) {
    const [x, y, z] = k === 1 ? mast : hub;
    const ring = coordinates.length / 3;
    const radius = k === 1 ? 5.44 : 0.93;
    for (let i = 0; i < 32; i++) {
      const a = (i * PI) / 16;
      for (const r of [0.12, radius]) {
        coordinates.push(x + r * cos(a), k === 1 ? y + 0.03 * r : y + r * sin(a), k === 1 ? z + r * sin(a) : z);
        normals.push(0, k === 1 ? 1 : 0, k === 1 ? 0 : 1);
        glazing.push(k, r);
      }
      const first = ring + i * 2,
        next = ring + ((i + 1) % 32) * 2;
      shell.push(first, first + 1, next, next, next + 1, first + 1);
    }
  }
  coat.setAttribute('position', new T.Float32BufferAttribute(coordinates, 3));
  coat.setAttribute('normal', new T.Float32BufferAttribute(normals, 3));
  coat.setAttribute('joint', new T.Float32BufferAttribute(glazing, 2));
  coat.setIndex(shell);
  return { craft: g, coat };
}
