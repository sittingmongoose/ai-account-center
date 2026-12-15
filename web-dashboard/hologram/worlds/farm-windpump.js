import * as THREE from 'three';
import { prairieWind } from './farm-wind.js';
import { fieldLight } from './farm-light.js';

const AX = -22.3, AZ = 16.2;
const TAU = 2.3, MEAN = 2.0, TAUY = 1.7, CRANK0 = 0.7, PINR = 0.19, RODLEN = 1.75, CDY = 14.48;
const RANGE = Math.hypot(24 - AX, -32 - AZ);
const ROW = .153 * AX + .094 * AZ;
const LANE = (54 * (24 - AX) - 37 * (-32 - AZ)) / RANGE + .061 * RANGE;
const DRIVE = [[1.293, 1.05, .184 * RANGE + .099 * AZ], [3.45, 1.5, .466 * RANGE], [2.58, .72, .466 * RANGE - ROW + Math.PI], [.47, .46, LANE], [.4488, .072, .4]];
const YAWC = [[0.87, 0.16, ROW], [3.45, 0.3, .466 * RANGE - 1.18], [0.4488, 0.06, 0.4]];

const sstep = (x, a, b) => { const u = Math.min(1, Math.max(0, (x - a) / (b - a))); return u * u * (3 - 2 * u); };
function crossAt(phi, yaw = 0) {
  const pin = S(pinAt(phi), SIDE, 0.13).applyAxisAngle(UP, yaw);
  const radial = (pin.x - RODXZ[0]) ** 2 + (pin.z - RODXZ[1]) ** 2;
  return pin.y - Math.sqrt(RODLEN * RODLEN - radial);
}

export function pumpMotion(time) {
  const t = Math.max(0, time || 0), e = Math.exp(-t / TAU), ey = Math.exp(-t / TAUY);
  const L = (k, a, p, tau, ee) => {
    const d = Math.sqrt(1 + (k * tau) ** 2), h = p - Math.atan(k * tau);
    return [a / d * (Math.sin(k * t + h) - Math.sin(h) * ee),
      a / d * ((Math.cos(h) - Math.cos(k * t + h)) / k - Math.sin(h) * tau * (1 - ee))];
  };
  let theta = MEAN * (t - TAU * (1 - e)), omega = MEAN * (1 - e), yaw = 0;
  for (const [k, a, p] of DRIVE) { const [o, th] = L(k, a, p, TAU, e); omega += o; theta += th; }
  for (const [k, a, p] of YAWC) yaw += L(k, a, p, TAUY, ey)[0];
  const crank = theta * 0.375 + CRANK0, cross = crossAt(crank, yaw);
  return {
    theta, omega, yaw,
    furl: 0.42 * sstep(omega, 2.5, 2.95),
    crank, cross, stroke: cross - crossAt(CRANK0),
  };
}

const F = n => Number(n).toFixed(5);
const _f = [24 - AX, -32 - AZ], _r = Math.hypot(..._f), _i = [_f[0] / _r, _f[1] / _r];
const _t = [_i[0] + _i[1] * 0.39, _i[1] - _i[0] * 0.39], _l = Math.hypot(..._t);
const FACE = new THREE.Vector3(-_t[0] / _l, 0, -_t[1] / _l);
const S = (v, d, k) => v.clone().addScaledVector(d, k);
const SIDE = new THREE.Vector3(FACE.z, 0, -FACE.x);
const UP = new THREE.Vector3(0, 1, 0);
const GB = FACE.clone().multiplyScalar(0.05).add(new THREE.Vector3(0, CDY, 0));
const SHAFT = FACE.clone().addScaledVector(UP, .216).normalize();
const RADIAL = new THREE.Vector3().crossVectors(SHAFT,SIDE);
const HUB = S(GB,SHAFT, 1.86);
const CDISC = S(GB,SIDE, 0.47);
const RODXZ = [CDISC.x, CDISC.z];
const pinAt = phi => S(CDISC,FACE, PINR * Math.sin(phi)).add(new THREE.Vector3(0, PINR * Math.cos(phi), 0));
export const pumpSite = {
  x: AX, z: AZ, wheelRadius: 4.16, hubHeight: HUB.y, sunCast: [2.02, 1.01],
  hub: [AX + HUB.x, HUB.y, AZ + HUB.z], axis: SHAFT.toArray(), bearing: FACE.toArray(), crankHeight: CDY,
};

const GALV = 0, IRON = 1, SCARLET = 2, RED = 3, STEEL = 4, WOOD = 5, CONC = 6, WATER = 7, BRASS = 8, SAILK = 9;
const PAL = [
  [[0.4, 0.44, 0.47], 0.38, 0.45], [[0.21, 0.22, 0.24], 0.28, 0.75], [[0.54, 0.085, 0.025], 0.42, 0.2],
  [[0.4, 0.075, 0.03], 0.3, 0.35], [[0.52, 0.53, 0.55], 0.7, 0.12], [[0.29, 0.16, 0.075], 0.06, 0],
  [[0.36, 0.34, 0.3], 0.03, 0], [[0.05, 0.09, 0.11], 1, 0],
  [[0.5, 0.32, 0.1], 0.6, 0.05], [[0.42, 0.46, 0.49], 0.42, 0.3],
];

function buildGeometries() {
  const P = [], N = [], PT = [], CT = [], R = [], I = [], SP = [], SR = [], SI = [];
  const V = (x, y, z) => new THREE.Vector3(x, y, z);
  const rigOf = (part, d) => [part, d?.[0] || 0, d?.[1] || 0, d?.[2] || 0];
  function vert(p, n, kind, rig) {
    const pal = PAL[kind];
    P.push(p.x + AX, p.y, p.z + AZ); N.push(n.x, n.y, n.z);
    PT.push(...pal[0], pal[1]); CT.push(pal[2], kind === WOOD ? 1 : 0); R.push(...rig);
    return P.length / 3 - 1;
  }
  function param(fn, us, vs, kind, part, ref) {
    const idx = [];
    for (const v of vs) {
      const row = [];
      for (const u of us) {
        const e = 0.02;
        const p = fn(u, v);
        const du = fn(u + e, v).sub(fn(u - e, v));
        const dv = fn(u, v + e).sub(fn(u, v - e));
        let n = new THREE.Vector3().crossVectors(dv, du).normalize();
        if (ref && n.dot(ref) < 0) n = n.negate();
        row.push(vert(p, n, typeof kind === 'function' ? kind(u, v) : kind, rigOf(part, [u, v, 0])));
      }
      idx.push(row);
    }
    for (let j = 0; j < vs.length - 1; j++) for (let i = 0; i < us.length - 1; i++)
      I.push(idx[j][i], idx[j][i + 1], idx[j + 1][i + 1], idx[j][i], idx[j + 1][i + 1], idx[j + 1][i]);
  }
  function sVert(p, rig, edge) { SP.push(p.x + AX, p.y, p.z + AZ); SR.push(rig[0], 0, 0, edge); return SP.length / 3 - 1; }
  function sQuad(a, b, c, d, rig, edges = [0, 0, 0, 0]) {
    const cuts = Math.ceil(Math.max(a.distanceTo(d), b.distanceTo(c)) / (rig[0]===2 ? .62 : Math.abs(a.y-d.y) > 1 ? .50 : .84));
    let k;
    for (let i=0; i<=cuts; i++) {
      const f=i/cuts;
      const j=sVert(a.clone().lerp(d,f),rig,edges[0]+f*(edges[3]-edges[0]));
      sVert(b.clone().lerp(c,f),rig,edges[1]+f*(edges[2]-edges[1]));
      if(i) SI.push(k,k+1,j+1,k,j+1,j);
      k=j;
    }
  }
  function sBeam(a, b, w, part) {
    const ax = new THREE.Vector3().subVectors(b, a);
    let perp = V(-ax.z, 0, ax.x);
    if (perp.lengthSq() < 1e-6) perp = V(1, 0, 0);
    perp.normalize().multiplyScalar(w / 2);
    sQuad(a.clone().sub(perp), a.clone().add(perp), b.clone().add(perp), b.clone().sub(perp), rigOf(part), [-1, 1, 1, -1]);
  }
  function sDisc(c, u, uw, v, vw, part) {
    const a = c.clone().addScaledVector(u, -uw / 2).addScaledVector(v, -vw / 2);
    const b = c.clone().addScaledVector(u, uw / 2).addScaledVector(v, -vw / 2);
    const d = c.clone().addScaledVector(u, uw / 2).addScaledVector(v, vw / 2);
    const e = c.clone().addScaledVector(u, -uw / 2).addScaledVector(v, vw / 2);
    sQuad(a, b, d, e, rigOf(part));
  }
  const boxGeo = new THREE.BoxGeometry(1, 1, 1);
  const _nm = new THREE.Matrix3(), _p = new THREE.Vector3(), _n = new THREE.Vector3();
  function addGeo(geo, mat, kind, part, raw = 0) {
    const pos = geo.attributes.position, nor = geo.attributes.normal, pal = PAL[kind];
    _nm.getNormalMatrix(mat);
    const start = P.length / 3;
    for (let i = 0; i < pos.count; i++) {
      _p.fromBufferAttribute(pos, i).applyMatrix4(mat);
      _n.fromBufferAttribute(nor, i).applyMatrix3(_nm).normalize();
      P.push(_p.x + (raw ? 0 : AX), _p.y, _p.z + (raw ? 0 : AZ));
      N.push(_n.x, _n.y, _n.z);
      PT.push(...pal[0], pal[1]); CT.push(pal[2], kind === WOOD ? 1 : 0); R.push(part, 0, 0, 0);
    }
    for (const i of geo.index.array) I.push(start + i);
  }
  const place = (c, quat, sx, sy, sz) => new THREE.Matrix4().compose(c, quat, new THREE.Vector3(sx, sy, sz));
  const yawQ = yaw => new THREE.Quaternion().setFromAxisAngle(UP, yaw);
  const dirQ = dir => new THREE.Quaternion().setFromUnitVectors(UP, dir.clone().normalize());
  function beam(a, b, w, kind, part, cast = 1) {
    const d = new THREE.Vector3().subVectors(b, a);
    addGeo(boxGeo, place(a.clone().add(b).multiplyScalar(0.5), dirQ(d), w, d.length(), w), kind, part);
    if (cast) sBeam(a, b, w * 1.3, part);
  }
  function box(c, sx, sy, sz, kind, part, yaw = 0) {
    addGeo(boxGeo, place(c, yawQ(yaw), sx, sy, sz), kind, part);
  }
  function cyl(c, axis, r, len, seg, kind, part, r2 = r, caps = 1) {
    const geo = new THREE.CylinderGeometry(r2, r, len, seg, 1, !caps);
    addGeo(geo, place(c, dirQ(axis), 1, 1, 1), kind, part);
    geo.dispose();
  }
  const cylBetween = (a, b, r, seg, kind, part) => {
    const d = new THREE.Vector3().subVectors(b, a);
    cyl(a.clone().add(b).multiplyScalar(0.5), d, r, d.length(), seg, kind, part);
  };

  const YB = 0.48, YT = CDY - .93;
  const halfAt = y => 1.55 + (0.52 - 1.55) * (y - YB) / (YT - YB);
  const legAt = (sx, sz, y) => V(sx * halfAt(y), y, sz * halfAt(y));
  const levels = [YB, 2.35, 4.5, 6.65, 8.8, 11.1, YT];
  for (const sx of [-1, 1]) for (const sz of [-1, 1]) {
    beam(legAt(sx, sz, YB), legAt(sx, sz, YT), 0.231, IRON, 0);
    box(V(sx * 1.58, 0.235, sz * 1.58), 0.62, 0.49, 0.62, CONC, 0);
    box(V(sx * 1.58, 0.51, sz * 1.58), 0.38, 0.06, 0.38, IRON, 0, Math.PI / 4);
    box(V(sx * 1.53, 0.67, sz * 1.53), 0.3, 0.26, 0.07, IRON, 0, Math.atan2(sx, sz));
    for (const bx of [-0.12, 0.12]) for (const bz of [-0.12, 0.12])
      box(V(sx * 1.58 + bx, 0.56, sz * 1.58 + bz), 0.065, 0.07, 0.065, STEEL, 0);
  }
  const faces = [[[-1, -1], [1, -1]], [[1, -1], [1, 1]], [[1, 1], [-1, 1]], [[-1, 1], [-1, -1]]];
  for (let b = 0; b < levels.length - 1; b++) {
    const y0 = levels[b], y1 = levels[b + 1];
    for (let f = 0; f < 4; f++) {
      const [a, c] = faces[f];
      beam(legAt(a[0], a[1], y1), legAt(c[0], c[1], y1), 0.105, IRON, 0);
      if ((b + f) % 2) beam(legAt(a[0], a[1], y0), legAt(c[0], c[1], y1), 0.118, GALV, 0);
      else beam(legAt(c[0], c[1], y0), legAt(a[0], a[1], y1), 0.118, GALV, 0);
    }
  }
  box(V(0, YT + 0.08, 0), 0.74, 0.09, 0.74, IRON, 0, Math.PI / 4);
  for (const k of [0.28, -0.28]) beam(V(0, CDY - .43, 0), S(GB.clone().add(V(0, -0.3, 0)), FACE, k), 0.09, IRON, 1, 0);
  for (const [c, a, r, l, sg, k, pt, r2] of [
    [V(0, CDY - .74, 0), UP, 0.38, 0.09, 16, RED, 1], [V(0, CDY - .46, 0), UP, 0.085, 0.5, 10, IRON, 1],
    [GB, FACE, 0.34, 0.92, 16, RED, 1], [S(GB, FACE, -0.5), FACE, 0.27, 0.1, 16, RED, 1],
    [S(GB, FACE, 0.56), FACE, 0.16, 0.22, 12, RED, 1], [S(GB.clone().add(V(0, 0.38, 0)), FACE, 0.08), UP, 0.06, 0.13, 8, BRASS, 1],
    [S(GB, SIDE, -0.37), SIDE, 0.115, 0.14, 10, RED, 1], [S(GB, SIDE, 0.36), SIDE, 0.115, 0.16, 10, RED, 1],
    [S(GB, SHAFT, 1.11), SHAFT, 0.119, 1.56, 8, STEEL, 2], [HUB, SHAFT, 0.21, 0.3, 14, RED, 2],
    [S(HUB, SHAFT, 0.22), SHAFT, 0.21, 0.16, 14, STEEL, 2, 0.07], [S(HUB, SHAFT, 0.32), SHAFT, 0.06, 0.07, 6, IRON, 2],
  ]) cyl(c, a, r, l, sg, k, pt, r2);
  sDisc(GB, FACE, 1.05, UP, 0.72, 1);
  sDisc(HUB, SIDE, 0.5, RADIAL, 0.5, 2);

  const R0 = 0.72, RW = pumpSite.wheelRadius;
  const wheelPt = (ang, r, ax) => S(HUB, SIDE, Math.cos(ang) * r).addScaledVector(RADIAL, Math.sin(ang) * r).addScaledVector(SHAFT, ax);
  function sailPoint(ci, s, q) {
    const r = R0 + (RW - R0) * s, wc = .175 + .86 * s;
    return wheelPt(ci + q * (wc / 2) / r, r, 0.36 * (q * wc / 2) * (1.32 - 0.64 * s) - 0.09 * (1 - q * q) * (0.3 + 0.7 * s));
  }
  for (let i = 0; i < 18; i++) {
    const ci = i * Math.PI / 9 + Math.PI / 2;
    param((s, q) => sailPoint(ci, s, q), [0, .16, .32, .63, .815, 1], [-1, -0.33, 0.33, 1], (s) => s > 0.79 || (s < .5 && i % 3 === 1) ? SCARLET : SAILK, 2, SHAFT);
    sQuad(sailPoint(ci, 0, -1), sailPoint(ci, 0, 1), sailPoint(ci, 1, 1), sailPoint(ci, 1, -1), rigOf(2), [-1, 1, 1, -1]);
  }
  function rim(rad, ax) {
    const seg = 36, rig = rigOf(2), c = S(HUB, SHAFT, ax);
    const ring = new THREE.RingGeometry(rad - 0.05, rad + 0.05, seg, 1);
    addGeo(ring, place(c, new THREE.Quaternion().setFromUnitVectors(V(0, 0, 1), SHAFT), 1, 1, 1), IRON, 2);
    ring.dispose();
    cyl(c, SHAFT, rad + 0.05, 0.1, seg, IRON, 2, rad + 0.05, 0);
    for (let j = 0; j < seg; j++) {
      const a0 = j * Math.PI * 2 / seg, a1 = (j + 1) * Math.PI * 2 / seg;
      sQuad(wheelPt(a0, rad - 0.05, ax), wheelPt(a1, rad - 0.05, ax), wheelPt(a1, rad + 0.05, ax), wheelPt(a0, rad + 0.05, ax), rig);
    }
  }
  rim(.54 * RW, -0.06);
  rim(RW - .08, -.078);
  for (let i = 0; i < 9; i++) {
    const t = i * Math.PI * 2 / 9 + Math.PI / 2;
    const dir = SIDE.clone().multiplyScalar(Math.cos(t)).addScaledVector(RADIAL, Math.sin(t));
    beam(S(HUB,dir, 0.16).addScaledVector(SHAFT, -0.1),
      S(HUB,dir, RW - .09).addScaledVector(SHAFT, -0.1), 0.05, IRON, 2);
  }

  const sheetPt = (u, v) => V(0, CDY - .63 + v * 1.99, 0)
    .addScaledVector(FACE, -(2.7 + u * 1.9))
    .addScaledVector(SIDE, 0.07 * Math.sin(Math.PI * u) * Math.sin(Math.PI * v));
  param(sheetPt, [0, 0.5, 1], [0, 0.5, 1], GALV, 6, SIDE);
  for (const [a, b] of [[[0, 0], [1, 0]], [[0, 1], [1, 1]], [[0, 0], [0, 1]], [[1, 0], [1, 1]]])
    beam(sheetPt(...a), sheetPt(...b), 0.06, SCARLET, 6);
  for (const v of [0.33, 0.66])
    beam(S(sheetPt(0, v),SIDE, -0.04), S(sheetPt(1, v),SIDE, -0.04), 0.045, GALV, 6, 0);
  sQuad(sheetPt(0, 0), sheetPt(1, 0), sheetPt(1, 1), sheetPt(0, 1), rigOf(6));
  beam(S(GB,FACE, -0.3).addScaledVector(SIDE, 0.28), sheetPt(0, 0.5), 0.07, IRON, 6);
  beam(S(GB,FACE, -0.3).addScaledVector(SIDE, -0.28), sheetPt(0, 0.5), 0.07, IRON, 6);
  beam(V(0, CDY - .66, 0), V(0, CDY + .02, 0).addScaledVector(FACE, -1.9), 0.055, IRON, 6);

  const headYaw = Math.atan2(FACE.x, FACE.z);
  cyl(CDISC, SIDE, 0.3, 0.09, 18, RED, 3);
  cyl(S(pinAt(CRANK0),SIDE, 0.13), SIDE, 0.055, 0.2, 8, STEEL, 3);
  const dir0 = FACE.clone().multiplyScalar(Math.sin(CRANK0)).add(V(0, Math.cos(CRANK0), 0));
  box(S(CDISC,dir0, -0.17), 0.1, 0.24, 0.3, IRON, 3, headYaw);
  sDisc(CDISC, FACE, 0.64, UP, 0.64, 3);

  function rawBox(cx, cy, cz, sx, sy, sz, kind) {
    addGeo(boxGeo, place(V(cx, cy, cz), new THREE.Quaternion(), sx, sy, sz), kind, 4, 1);
  }
  rawBox(0, 0.5, 0, 0.08, 0.92, 0.05, WOOD);
  rawBox(0, 0.01, 0, 0.15, 0.09, 0.13, STEEL);
  rawBox(0, 0.99, 0, 0.15, 0.09, 0.13, STEEL);

  const cross0 = crossAt(CRANK0);
  cyl(V(RODXZ[0], (cross0 + 0.95) / 2, RODXZ[1]), UP, 0.045, cross0 - 0.95, 8, STEEL, 5);
  box(V(RODXZ[0], cross0 + 0.03, RODXZ[1]), 0.17, 0.24, 0.17, IRON, 5, headYaw);
  sBeam(V(RODXZ[0], 0.95, RODXZ[1]), V(RODXZ[0], cross0, RODXZ[1]), 0.09, 5);
  for (const y of [9.9, 6.65]) beam(V(halfAt(y) + 0.02, y, RODXZ[1] * 0.4), V(RODXZ[0], y, RODXZ[1]), 0.055, IRON, 0, 0);
  box(V(RODXZ[0], 0.06, RODXZ[1]), 0.52, 0.12, 0.52, IRON, 0);
  cyl(V(RODXZ[0], 0.62, RODXZ[1]), UP, 0.2, 0.95, 14, RED, 0);
  cyl(V(RODXZ[0], 1.12, RODXZ[1]), UP, 0.24, 0.08, 14, RED, 0);
  sDisc(V(RODXZ[0], 0.62, RODXZ[1]), SIDE, 0.44, UP, 1.05, 0);

  const TC = V(2.5, 0, 1.5), yawT = -0.35, gyT = .25;
  const tRot = (lx, lz) => V(TC.x + lx * Math.cos(yawT) + lz * Math.sin(yawT), 0, TC.z - lx * Math.sin(yawT) + lz * Math.cos(yawT));
  const tbox = (lx, ly, lz, sx, sy, sz, kind) => { const c = tRot(lx, lz); c.y = gyT + ly; box(c, sx, sy, sz, kind, 0, yawT); };
  for (const [x, y, z, sx, sy, sz, k] of [
    [0, 0.2, 0, 1.8, 0.09, 0.64, WOOD], [0, 0.42, 0.285, 1.8, 0.44, 0.07, WOOD], [0, 0.42, -0.285, 1.8, 0.44, 0.07, WOOD],
    [0.865, 0.42, 0, 0.07, 0.44, 0.5, WOOD], [-0.865, 0.42, 0, 0.07, 0.44, 0.5, WOOD],
    [0.55, 0.42, 0, 0.07, 0.48, 0.68, IRON], [-0.55, 0.42, 0, 0.07, 0.48, 0.68, IRON], [0, 0.55, 0, 1.64, 0.03, 0.46, WATER],
  ]) tbox(x, y, z, sx, sy, sz, k);
  for (const lx of [-0.7, 0.7]) for (const lz of [-0.22, 0.22]) tbox(lx, 0.08, lz, 0.09, 0.16, 0.09, WOOD);
  const tcorn = (lx, lz) => { const c = tRot(lx, lz); c.y = gyT + 0.64; return c; };
  sQuad(tcorn(-0.9, -0.32), tcorn(0.9, -0.32), tcorn(0.9, 0.32), tcorn(-0.9, 0.32), rigOf(0));
  const spoutEnd = tRot(-0.55, 0); spoutEnd.y = gyT + 0.86;
  cylBetween(V(RODXZ[0] + 0.12, 1.02, RODXZ[1] + 0.05), spoutEnd, 0.055, 8, IRON, 0);
  cylBetween(spoutEnd, spoutEnd.clone().add(V(0, -0.18, 0)), 0.055, 8, IRON, 0);

  boxGeo.dispose();
  const solid = new THREE.BufferGeometry();
  solid.setIndex(I);
  solid.setAttribute('position', new THREE.Float32BufferAttribute(P, 3));
  solid.setAttribute('normal', new THREE.Float32BufferAttribute(N, 3));
  solid.setAttribute('paint', new THREE.Float32BufferAttribute(PT, 4));
  solid.setAttribute('coat', new THREE.Float32BufferAttribute(CT, 2));
  solid.setAttribute('rig', new THREE.Float32BufferAttribute(R, 4));
  const shadow = new THREE.BufferGeometry();
  shadow.setIndex(SI);
  shadow.setAttribute('position', new THREE.Float32BufferAttribute(SP, 3));
  shadow.setAttribute('rig', new THREE.Float32BufferAttribute(SR, 4));
  return { solid, shadow };
}

const driveLines = DRIVE.map(([k, a, p]) => {
  const d = Math.sqrt(1 + (k * TAU) ** 2), h = p - Math.atan(k * TAU), c = a / d;
  return `th+=${F(c)}*((cos(${F(h)})-cos(${F(k)}*t+${F(h)}))/${F(k)}-(${F(Math.sin(h) * TAU)})*e1);om+=${F(c)}*(sin(${F(k)}*t+${F(h)})-(${F(Math.sin(h))})*e);`;
}).join('\n');
const yawLines = YAWC.map(([k, a, p]) => {
  const d = Math.sqrt(1 + (k * TAUY) ** 2), h = p - Math.atan(k * TAUY);
  return `yw+=${F(a / d)}*(sin(${F(k)}*t+${F(h)})-(${F(Math.sin(h))})*ey);`;
}).join('\n');

const rigChunk = `
const vec3 PSHAFT = vec3(${F(SHAFT.x)}, ${F(SHAFT.y)}, ${F(SHAFT.z)});
const vec3 PAXIS = vec3(${F(FACE.x)}, 0., ${F(FACE.z)});
const vec3 PSIDE = vec3(${F(SIDE.x)}, 0., ${F(SIDE.z)});
const vec3 PHUB = vec3(${F(AX + HUB.x)}, ${F(HUB.y)}, ${F(AZ + HUB.z)});
const vec3 PCD = vec3(${F(AX + CDISC.x)}, ${F(CDISC.y)}, ${F(AZ + CDISC.z)});
float pTh, pOm, pYaw, pFurl, pPhi, pDy;
vec3 pPin, pCross;
vec3 pYawP(vec3 p, float a) {
  float c = cos(a), s = sin(a);
  vec2 q = mat2(c, -s, s, c) * (p.xz - vec2(${F(AX)}, ${F(AZ)}));
  return vec3(q.x + ${F(AX)}, p.y, q.y + ${F(AZ)});
}
vec3 pYawV(vec3 v, float a) {
  float c = cos(a), s = sin(a);
  vec2 q = mat2(c, -s, s, c) * v.xz;
  return vec3(q.x, v.y, q.y);
}
vec3 pRot(vec3 p, vec3 ax, float a) {
  float c = cos(a);
  return p * c + cross(ax, p) * sin(a) + ax * dot(ax, p) * (1. - c);
}
void pDrive(float t) {
  float e = exp(-t / ${F(TAU)}), e1 = 1. - e, ey = exp(-t / ${F(TAUY)});
  float th = ${F(MEAN)} * (t - ${F(TAU)} * e1), om = ${F(MEAN)} * e1, yw = 0.;
  ${driveLines}
  ${yawLines}
  pTh = mod(th, 6.2831853); pOm = om; pYaw = yw;
  pFurl = 0.42 * smoothstep(2.5, 2.95, om);
  float phi = mod(th * 0.375, 6.2831853) + ${F(CRANK0)};
  pPhi = phi;
  pPin = pYawP(PCD + PAXIS * (${F(PINR)} * sin(phi)) + vec3(0., ${F(PINR)} * cos(phi), 0.) + PSIDE * 0.13, yw);
  vec2 guide = vec2(${F(AX + RODXZ[0])}, ${F(AZ + RODXZ[1])});
  vec2 radial = pPin.xz - guide;
  float cy = pPin.y - sqrt(${F(RODLEN * RODLEN)} - dot(radial, radial));
  pDy = cy - ${F(crossAt(CRANK0))};
  pCross = vec3(guide.x, cy, guide.y);
}
vec3 pBend(vec3 p, float t) {
  vec3 w = windAt(vec2(${F(AX)}, ${F(AZ)}), t);
  float bend = smoothstep(2., 9., p.y);
  p.xz += w.xy * (0.045 * w.z * bend * bend);
  return p;
}
vec3 pPlace(vec3 p, float part) {
  if (part < 0.5) return p;
  if (part < 1.5) return pYawP(p, pYaw);
  if (part < 2.5) return pYawP(PHUB + pRot(p - PHUB, PSHAFT, pTh), pYaw);
  if (part < 3.5) return pYawP(PCD + pRot(p - PCD, PSIDE, pPhi - ${F(CRANK0)}), pYaw);
  if (part < 5.5) return p + vec3(0., pDy, 0.);
  return pYawP(p, pYaw + pFurl);
}
vec3 pPlaceN(vec3 n, float part) {
  if (part < 0.5 || (part > 4.5 && part < 5.5)) return n;
  if (part < 1.5) return pYawV(n, pYaw);
  if (part < 2.5) return pYawV(pRot(n, PSHAFT, pTh), pYaw);
  if (part < 3.5) return pYawV(pRot(n, PSIDE, pPhi - ${F(CRANK0)}), pYaw);
  return pYawV(n, pYaw + pFurl);
}
`;

const groundChunk = `
float pElev(float x, float z) {
  float d = length(vec2(x, z));
  float bank = smoothstep(12., 45., z) * (1. - smoothstep(57., 106., d));
  float rise = 1.86 + 1.32 * sin(0.094 * x + 0.107 * z) + 0.97 * cos(0.144 * z - 0.051 * x);
  return bank * rise + smoothstep(45., 132., d) * (5.4 + 3.8 * sin(x * 0.047 + z * 0.024) + 2.13 * cos(0.082 * z - 0.025 * x) + 1.6 * sin(0.13 * x + 0.086 * z));
}
float pGround(float x, float z) {
  float l = floor(x / 12.) * 12., b = floor(z / 12.) * 12., u = (x - l) / 12., v = (z - b) / 12.;
  float c = pElev(l + 12., b), a = pElev(l, b + 12.);
  return u + v <= 1. ? (1. - u - v) * pElev(l, b) + u * c + v * a : (u + v - 1.) * pElev(l + 12., b + 12.) + (1. - v) * c + (1. - u) * a;
}
`;

const solidVS = prairieWind + rigChunk + `
attribute vec4 paint;
attribute vec2 coat;
attribute vec4 rig;
varying vec3 vN, vP, vRest, vView;
varying vec4 vPaint;
varying vec2 vCoat;
void main() {
  float t = max(seconds, 0.);
  pDrive(t);
  float part = rig.x;
  vec3 p = position, n = normal;
  if (part > 3.5 && part < 4.5) {
    vec3 ax = pCross - pPin;
    float ln = length(ax);
    vec3 e2 = ax / ln;
    vec3 e1 = normalize(cross(e2, vec3(1., 0., 0.)));
    vec3 e3 = cross(e1, e2);
    p = pPin + e1 * position.x + e2 * (position.y * ln) + e3 * position.z;
    n = normalize(e1 * normal.x + e2 * normal.y + e3 * normal.z);
  } else {
    p = pPlace(p, part);
    n = pPlaceN(n, part);
  }
  p = pBend(p, t);
  vN = n; vP = p; vRest = position; vPaint = paint; vCoat = coat;
  vec4 mv = modelViewMatrix * vec4(p, 1.);
  vView = -mv.xyz * mat3(modelViewMatrix);
  gl_Position = projectionMatrix * mv;
}
`;

const solidFS = `
#define M mediump
uniform float seconds;
varying vec3 vN, vP, vRest, vView;
varying vec4 vPaint;
varying vec2 vCoat;
float phash(vec2 p) { vec3 v = fract(p.xyx * 0.1031); v += dot(v, v.yzx + 33.33); return fract((v.x + v.y) * v.z); }
float pnoise(vec2 p) {
  vec2 cell = floor(p), f = fract(p);
  f *= f * (3. - 2. * f);
  return mix(mix(phash(cell), phash(cell + vec2(1., 0.)), f.x), mix(phash(cell + vec2(0., 1.)), phash(cell + 1.), f.x), f.y);
}
${fieldLight}
void main() {
  vec3 N = normalize(vN);
  if (!gl_FrontFacing) N = -N;
  vec3 E = normalize(vView);
  float n1 = pnoise(vRest.xz * 2.6 + vRest.y * 1.9);
  float n2 = pnoise(vRest.xy * 7.3 + vRest.z * 3.1);
  float fr = pow(1. - clamp(dot(N, E), 0., 1.), 3.);
  M float gloss = vPaint.a;
  vec3 base = vPaint.rgb * (0.86 + 0.24 * n1);
  base *= 1. + vCoat.y * 0.16 * sin(dot(vRest.xz, vec2(31., 9.)) + n2 * 5.);
  float rust = smoothstep(0.62, 0.92, n1 * 0.65 + n2 * 0.35) * vCoat.x;
  base = mix(base, vec3(0.3, 0.12, 0.035), rust);
  if(vPaint.r > .515 && vPaint.g < .1) base *= vec3(1.23,.37,.31);
  if (gloss > 0.9) base = mix(base, vec3(0.35, 0.45, 0.58), fr * 0.7);
  else base *= 0.78 + 0.22 * smoothstep(0., 1.2, vP.y);
  const vec3 S = vec3(-0.787766, 0.512522, -0.341681);
  float sunb = sunbreak(vP.xz, seconds);
  float flash = mod(seconds + 2.1, 17.9);
  float bolt = exp(-14. * abs(flash - 6.)) + 0.4 * exp(-11. * abs(flash - 6.29));
  vec3 boltDir = normalize(vec3(0.35, 0.75, -0.55));
  vec3 L = vec3(0.38, 0.46, 0.6) * (0.85 + 0.5 * N.y) + vec3(2.55, 1.55, 0.72) * max(dot(N, S), 0.) * sunb
    + vec3(0.16, 0.09, 0.03) * max(-N.y, 0.) + bolt * vec3(0.5, 0.65, 1.05) * (0.3 + 0.7 * clamp(dot(N, boltDir), 0., 1.));
  float sp = mix(6., 170., gloss * gloss);
  vec3 c = base * L;
  c += vec3(1.9, 1.25, 0.65) * pow(max(dot(N, normalize(E + S)), 0.), sp) * gloss * sunb;
  c += bolt * vec3(0.6, 0.75, 1.1) * pow(max(dot(N, normalize(E + boltDir)), 0.), 40.) * gloss;
  c += vec3(0.3, 0.38, 0.55) * fr * gloss * 0.6;
  gl_FragColor = vec4(c, 1.);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
}
`;

const shadowVS = prairieWind + rigChunk + groundChunk + `
uniform float reveal;
attribute vec4 rig;
varying float vEdge, vH, vRise;
void main() {
  float t = max(seconds, 0.);
  pDrive(t);
  vec3 p = pBend(pPlace(position, rig.x), t);
  p.y *= reveal;
  vEdge = rig.w;
  vH = p.y;
  vRise = smoothstep(0., .34, p.y - pGround(p.x,p.z));
  vec2 g = vec2(p.x + ${F(pumpSite.sunCast[0])} * p.y, p.z + ${F(pumpSite.sunCast[1])} * p.y);
  gl_Position = projectionMatrix * modelViewMatrix * vec4(g.x, pGround(g.x, g.y) + .074, g.y, 1.);
}
`;

const shadowFS = `
uniform float seconds;
varying float vEdge, vH, vRise;
void main() {
  float flash = mod(seconds + 2.1, 17.9);
  float bolt = exp(-14. * abs(flash - 6.)) + 0.4 * exp(-11. * abs(flash - 6.29));
  float a = 0.5 * (1. - 0.38 * vEdge * vEdge) * exp(-vH * 0.028) * (1. - 0.3 * bolt);
  gl_FragColor = vec4(vec3(0.1, 0.065, 0.045), a*vRise);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
}
`;

export function windpump(kit) {
  const { solid, shadow } = buildGeometries();
  solid.boundingSphere = new THREE.Sphere(new THREE.Vector3(AX, 9, AZ), 11);
  const sec = { value: 0 }, reveal = { value: 1 };
  const body = new THREE.Mesh(solid, new THREE.ShaderMaterial({
    uniforms: { seconds: sec }, vertexShader: solidVS, fragmentShader: solidFS, side: THREE.DoubleSide,
  }));
  body.name = 'Farm windpump';
  const shade = new THREE.Mesh(shadow, new THREE.ShaderMaterial({
    uniforms: { seconds: sec, reveal }, vertexShader: shadowVS, fragmentShader: shadowFS,
    transparent: true, depthWrite: false, side: THREE.DoubleSide,
    polygonOffset: true, polygonOffsetFactor: -2, polygonOffsetUnits: -2,
  }));
  shade.name = 'Windpump shadow';
  shade.renderOrder = 2;
  for (const mesh of [body, shade]) {
    mesh.userData.light = true;
    mesh.frustumCulled = false;
    mesh.raycast = () => {};
    kit.root.add(mesh);
  }
  kit.tick?.(s => { sec.value = (kit.phase?.enabled ?? true) ? s : 0; });
  kit.animate?.(t => {
    reveal.value = body.scale.y = Math.max(0.001, THREE.MathUtils.smootherstep(t, 0, 0.55));
    body.visible = shade.visible = t > 0;
  });
}
