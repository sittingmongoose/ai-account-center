import * as THREE from 'three';
import { createStage } from '../../../hologram/stage.js';
import { createProjection, defaults } from '../../../hologram/projection.js';
import { windowEye } from '../../../hologram/window-eye.js';
import { farthest, landmark, landmarkVertex, lastScenery } from './landmarks.js';
import { sameIndexedFaces } from './oriented-faces.js';
import { selectVisibleFaces } from '../../../hologram/worlds/port-light.js';
import { groundHeight } from '../../../hologram/worlds/farm-relief.js';
import { exhibit, reel } from './samples.js';

const VIEW_W = 960;
const VIEW_H = 624;
const WIDTH_MM = 290.53;
const HEIGHT_MM = WIDTH_MM * VIEW_H / VIEW_W;
const NEUTRAL_Z = 550;

export const desktopConfig = {
  ...defaults,
  mode: 'flat',
  window: true,
  auto: true,
  gentle: true,
  widthMm: WIDTH_MM,
  heightMm: HEIGHT_MM,
  eyeX: 0,
  eyeY: 0,
  eyeZ: NEUTRAL_Z,
};

const ease = t => t <= 0 ? 0 : t >= 1 ? 1 : 0.5 - 0.5 * Math.cos(Math.PI * t);

function desiredOffset(t) {
  let x = 0, y = 0, z = 0;
  if (t < 900) {
    x = 0; y = 0; z = 0;
  } else if (t < 1500) {
    const k = ease((t - 900) / 600);
    x = -85 * k; y = 65 * k;
  } else if (t < 2200) {
    x = -85; y = 65;
  } else if (t < 3200) {
    const k = ease((t - 2200) / 1000);
    x = -85; y = 65 - 130 * k;
  } else if (t < 3900) {
    x = -85; y = -65;
  } else if (t < 4900) {
    const k = ease((t - 3900) / 1000);
    x = -85; y = -65 + 130 * k;
  } else if (t < 5600) {
    x = -85; y = 65;
  } else if (t < 6200) {
    const k = ease((t - 5600) / 600);
    x = -85 * (1 - k); y = 65 * (1 - k);
  } else if (t < 6900) {
    x = 0; y = 0;
  } else if (t < 7500) {
    z = -150 * ease((t - 6900) / 600);
  } else if (t < 8200) {
    z = -150;
  } else if (t < 9000) {
    z = -150 + 350 * ease((t - 8200) / 800);
  } else if (t < 9700) {
    z = 200;
  } else if (t < 10300) {
    z = 200 * (1 - ease((t - 9700) / 600));
  }
  return { x, y, z };
}

const CHECKPOINTS = [
  ['neutral', 850],
  ['upperLeft', 2150],
  ['midLeftDown', 2750],
  ['lowerLeft', 3850],
  ['midLeftUp', 4450],
  ['upperLeftReturn', 5550],
  ['neutralAfterSweep', 6850],
  ['near', 8150],
  ['far', 9650],
  ['neutralAfterDepth', 11300],
];

export function desktopTrajectory(headShare, tabletop = false) {
  const config = { ...desktopConfig, headShare };
  if (tabletop) Object.assign(config, { tabletop, angle: 180 });
  const observer = windowEye();
  const dt = 1000 / 60;
  const samplePeriod = 1000 / 30;
  const latency = 52;
  let nextSample = 0;
  let sampleIndex = 0;
  const poses = {};
  const verticalLeg = [];
  const totalFrames = Math.ceil((CHECKPOINTS.at(-1)[1] + 150) / dt);
  for (let i = 0; i <= totalFrames; i++) {
    const now = i * dt;
    while (nextSample + latency <= now) {
      const target = desiredOffset(nextSample);
      const jitter = (nextSample >= 2250 && nextSample <= 3150) || (nextSample >= 3950 && nextSample <= 4850)
        ? 0.35 : 0;
      observer.receive({
        x: target.x + jitter * Math.sin(sampleIndex * 1.73),
        y: target.y + jitter * Math.cos(sampleIndex * 1.29),
        z: target.z + jitter * 0.5 * Math.sin(sampleIndex * 0.67),
        time: nextSample,
        world: true,
        valid: true,
      }, now, config);
      sampleIndex++;
      nextSample += samplePeriod;
    }
    const reading = observer.sample(now, dt, config);
    if (now >= 2100 && now <= 5550) verticalLeg.push({ ...reading.eye, now });
    for (const [name, targetTime] of CHECKPOINTS) {
      if (!poses[name] && now >= targetTime) {
        poses[name] = {
          eye: { ...reading.eye },
          valid: reading.valid,
          held: reading.held,
          now,
        };
      }
    }
  }
  const legXs = verticalLeg.map(p => p.x);
  const legZs = verticalLeg.map(p => p.z);
  const dist = (a, b) => Math.hypot(a.x - b.x, a.y - b.y, a.z - b.z);
  return {
    config,
    poses,
    metrics: {
      verticalLegXSpanMm: Math.max(...legXs) - Math.min(...legXs),
      verticalLegZSpanMm: Math.max(...legZs) - Math.min(...legZs),
      verticalTravelMm: poses.upperLeft.eye.y - poses.lowerLeft.eye.y,
      horizontalTravelMm: Math.abs(poses.upperLeft.eye.x - poses.neutral.eye.x),
      nearFarSpanMm: poses.far.eye.z - poses.near.eye.z,
      returnEyeErrMm: Math.max(
        dist(poses.upperLeftReturn.eye, poses.upperLeft.eye),
        dist(poses.neutralAfterSweep.eye, poses.neutral.eye),
        dist(poses.neutralAfterDepth.eye, poses.neutral.eye),
      ),
      allValid: Object.values(poses).every(p => p.valid && !p.held),
    },
  };
}

function median(values) {
  if (!values.length) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const mid = sorted.length >> 1;
  return sorted.length % 2 ? sorted[mid] : 0.5 * (sorted[mid - 1] + sorted[mid]);
}

function quantile(values, q) {
  if (!values.length) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const pos = Math.min(sorted.length - 1, Math.max(0, q * (sorted.length - 1)));
  const lo = Math.floor(pos), hi = Math.ceil(pos);
  return sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo);
}

function readFrame(gl) {
  const w = gl.drawingBufferWidth, h = gl.drawingBufferHeight;
  const raw = new Uint8Array(w * h * 4);
  gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, raw);
  const rgba = new Uint8Array(w * h * 4);
  const luma = new Float32Array(w * h);
  const rowBytes = w * 4;
  for (let y = 0; y < h; y++) {
    const srcOff = (h - 1 - y) * rowBytes;
    const dstOff = y * rowBytes;
    rgba.set(raw.subarray(srcOff, srcOff + rowBytes), dstOff);
    for (let x = 0; x < w; x++) {
      const i = dstOff + x * 4;
      luma[y * w + x] = 0.299 * rgba[i] + 0.587 * rgba[i + 1] + 0.114 * rgba[i + 2];
    }
  }
  return { w, h, rgba, luma };
}

function diffFrames(a, b) {
  const n = a.w * a.h;
  let sum = 0, max = 0, changed = 0;
  for (let i = 0; i < n * 4; i += 4) {
    const d = Math.max(
      Math.abs(a.rgba[i] - b.rgba[i]),
      Math.abs(a.rgba[i + 1] - b.rgba[i + 1]),
      Math.abs(a.rgba[i + 2] - b.rgba[i + 2]),
    );
    sum += d;
    if (d > max) max = d;
    if (d > 2) changed++;
  }
  return { meanDiff: sum / n, maxDiff: max, changedFraction: changed / n };
}

function patchStats(luma, w, cx, cy, rad) {
  let sum = 0, sum2 = 0, count = 0;
  let sxx = 0, syy = 0, sxy = 0;
  for (let dy = -rad; dy <= rad; dy++) {
    const row = (cy + dy) * w + cx;
    for (let dx = -rad; dx <= rad; dx++) {
      const i = row + dx;
      const v = luma[i];
      sum += v;
      sum2 += v * v;
      count++;
      const gx = 0.5 * (luma[i + 1] - luma[i - 1]);
      const gy = 0.5 * (luma[i + w] - luma[i - w]);
      sxx += gx * gx;
      syy += gy * gy;
      sxy += gx * gy;
    }
  }
  const mean = sum / count;
  const variance = Math.max(0, sum2 / count - mean * mean);
  const tr = (sxx + syy) / count;
  const det = (sxx * syy - sxy * sxy) / (count * count);
  const disc = Math.sqrt(Math.max(0, tr * tr * 0.25 - det));
  const minEig = tr * 0.5 - disc;
  return { mean, std: Math.sqrt(variance), minEig };
}

function quarterFrame(frame) {
  if (frame.quarter) return frame.quarter;
  const w = Math.floor(frame.w / 4), h = Math.floor(frame.h / 4);
  const luma = new Float32Array(w * h);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    let sum = 0;
    for (let j = 0; j < 4; j++) {
      const i = (4 * y + j) * frame.w + 4 * x;
      sum += frame.luma[i] + frame.luma[i + 1] + frame.luma[i + 2] + frame.luma[i + 3];
    }
    luma[y * w + x] = sum / 16;
  }
  return frame.quarter = { w, h, luma };
}

function scorer(pattern, width, step, luma, w, varianceFloor) {
  const rad = (width - 1) / 2;
  const side = Math.ceil(width / step), count = side * side;
  const samples = new Float32Array(count);
  const offsets = new Int32Array(count);
  let sum = 0, sum2 = 0, k = 0;
  for (let y = 0; y < width; y += step) for (let x = 0; x < width; x += step) {
    const v = pattern[y * width + x];
    samples[k] = v;
    offsets[k++] = (y - rad) * w + x - rad;
    sum += v;
    sum2 += v * v;
  }
  const variance = count * sum2 - sum * sum;
  if (variance <= 0) return null;
  const minVariance = varianceFloor * count * count;
  function score(sb, sb2, ab) {
    const varB = count * sb2 - sb * sb;
    if (varB <= 0 || varB < minVariance) return -1;
    return (count * ab - sum * sb) / Math.sqrt(variance * varB);
  }
  function exact(x, y) {
    const center = y * w + x;
    let sb = 0, sb2 = 0, ab = 0;
    for (let i = 0; i < count; i++) {
      const v = luma[center + offsets[i]];
      sb += v;
      sb2 += v * v;
      ab += samples[i] * v;
    }
    return score(sb, sb2, ab);
  }
  function row(x, y, end, scores, index) {
    for (; x + 1 <= end; x += 2) {
      const center = y * w + x;
      let sum0 = 0, squares0 = 0, product0 = 0;
      let sum1 = 0, squares1 = 0, product1 = 0;
      for (let i = 0; i < count; i++) {
        const j = center + offsets[i], t = samples[i];
        const v0 = luma[j], v1 = luma[j + 1];
        sum0 += v0; squares0 += v0 * v0; product0 += t * v0;
        sum1 += v1; squares1 += v1 * v1; product1 += t * v1;
      }
      scores[index++] = score(sum0, squares0, product0);
      scores[index++] = score(sum1, squares1, product1);
    }
    if (x <= end) scores[index] = exact(x, y);
  }
  return { exact, row };
}

function widePeak(a, b, ax, ay, predX, predY, scale, radius) {
  const src = quarterFrame(a), dst = quarterFrame(b);
  const { w, h } = src;
  const cx = Math.floor(ax / 4), cy = Math.floor(ay / 4);
  const margin = Math.ceil(2 / scale);
  if (cx < margin || cx >= w - margin || cy < margin || cy >= h - margin) return null;
  const pattern = new Float32Array(25);
  let n = 0;
  for (let j = -2; j <= 2; j++) for (let i = -2; i <= 2; i++) {
    pattern[n++] = src.luma[(cy + Math.round(j / scale)) * w + cx + Math.round(i / scale)];
  }
  const px = Math.floor(predX / 4), py = Math.floor(predY / 4);
  const x0 = Math.max(2, px - radius), x1 = Math.min(w - 3, px + radius);
  const y0 = Math.max(2, py - radius), y1 = Math.min(h - 3, py + radius);
  if (x1 < x0 || y1 < y0) return null;
  const wide = scorer(pattern, 5, 1, dst.luma, w, 0);
  if (!wide) return null;
  const scores = new Float64Array(x1 - x0 + 1);
  let best = null, peak = 0.8;
  for (let y = y0; y <= y1; y++) {
    wide.row(x0, y, x1, scores, 0);
    for (let x = x0; x <= x1; x++) {
      const score = scores[x - x0];
      if (score > peak) {
        peak = score;
        best = { x: 4 * x + 2, y: 4 * y + 2 };
      }
    }
  }
  return best;
}

function peakMatch(a, b, ax, ay, predX, predY, scale, sky, stats, rad = 8) {
  const { w, h } = a;
  const ix = Math.round(ax), iy = Math.round(ay);
  const border = Math.ceil(rad / scale) + 2;
  if (ix < border || ix >= w - border || iy < border || iy >= h - border) return null;
  const pattern = new Float32Array((2 * rad + 1) ** 2);
  let n = 0;
  for (let dy = -rad; dy <= rad; dy++) {
    const y = iy + dy / scale, fy = y - Math.floor(y);
    for (let dx = -rad; dx <= rad; dx++) {
      const x = ix + dx / scale, fx = x - Math.floor(x);
      const i = Math.floor(y) * w + Math.floor(x);
      const l = a.luma;
      pattern[n++] = (1 - fy) * ((1 - fx) * l[i] + fx * l[i + 1]) + fy * ((1 - fx) * l[i + w] + fx * l[i + w + 1]);
    }
  }
  const width = 2 * rad + 1;
  const px = Math.round(predX), py = Math.round(predY);
  const radius = sky ? 36 : 28;
  const wide = widePeak(a, b, ix, iy, px, py, scale, radius);
  const coarse = scorer(pattern, width, 2, b.luma, w, 4);
  const fine = scorer(pattern, width, 1, b.luma, w, 4);
  if (!coarse || !fine) return null;
  const { exact } = fine;
  const peaks = [];
  const first = rad + 1, lastX = w - rad - 2, lastY = h - rad - 2;
  const inside = (x, y) => x >= first && x <= lastX && y >= first && y <= lastY;
  function search(cx, cy, radius) {
    const x0 = Math.max(first, cx - radius), x1 = Math.min(lastX, cx + radius);
    const y0 = Math.max(first, cy - radius), y1 = Math.min(lastY, cy + radius);
    if (x1 < x0 || y1 < y0) return;
    const pitch = 2 * radius + 1;
    const scores = new Float32Array(pitch * pitch).fill(-1);
    const start = (y0 - cy + radius) * pitch + x0 - cx + radius;
    for (let y = y0; y <= y1; y++) coarse.row(x0, y, x1, scores, start + (y - y0) * pitch);
    for (let y = 0; y < pitch; y++) for (let x = 0; x < pitch; x++) {
      const i = y * pitch + x, s = scores[i];
      if (s < 0.5 || x && s < scores[i - 1] || x + 1 < pitch && s < scores[i + 1]
        || y && s < scores[i - pitch] || y + 1 < pitch && s < scores[i + pitch]) continue;
      peaks.push({ x: cx + x - radius, y: cy + y - radius, score: s });
    }
  }
  search(px, py, radius);
  const still = sky ? 28 : 2;
  if (Math.max(Math.abs(px - ix), Math.abs(py - iy)) + still > radius) search(ix, iy, still);
  if (wide && Math.max(Math.abs(wide.x - px), Math.abs(wide.y - py)) + 4 > radius) search(wide.x, wide.y, 4);
  peaks.sort((a, b) => b.score - a.score);
  const refined = [];
  for (const peak of peaks.slice(0, 8)) {
    let best = { score: -1 };
    for (let y = peak.y - 1; y <= peak.y + 1; y++) for (let x = peak.x - 1; x <= peak.x + 1; x++) {
      if (!inside(x, y)) continue;
      const score = exact(x, y);
      if (score > best.score) best = { x, y, score };
    }
    refined.push(best);
  }
  refined.sort((a, b) => b.score - a.score);
  const best = refined[0];
  if (!best || best.score < 0.8) return null;
  const { x, y, score } = best;
  const other = refined.find(p => Math.hypot(p.x - x, p.y - y) > 3);
  if (other && 1 - score + 1e-6 >= 0.8 * (1 - other.score)) {
    stats.ambiguous++;
    return null;
  }
  function offset(dx, dy) {
    const l = exact(x - dx, y - dy), r = exact(x + dx, y + dy);
    const den = 2 * (l - 2 * score + r);
    return den < -1e-6 ? Math.max(-0.5, Math.min(0.5, (l - r) / den)) : 0;
  }
  return { x: x + offset(1, 0) + scale * (ax - ix), y: y + offset(0, 1) + scale * (ay - iy), ncc: score };
}

function trackable({ std, minEig }, sky) {
  return std >= (sky ? 3 : 6) && minEig >= (sky ? 0.5 : 2.5);
}

function trackPatch(a, b, ax, ay, predX, predY, stats, scale = 1, sky = false) {
  stats.attempted++;
  const ix = Math.round(ax), iy = Math.round(ay);
  if (ix < 11 || ix >= a.w - 11 || iy < 11 || iy >= a.h - 11) return null;
  if (!trackable(patchStats(a.luma, a.w, ix, iy, 8), sky)) return null;
  stats.textured++;
  const match = peakMatch(a, b, ax, ay, predX, predY, scale, sky, stats);
  if (!match) return null;
  const back = peakMatch(b, a, match.x, match.y, ax, ay, 1 / scale, sky, stats);
  if (!back || Math.hypot(back.x - ax, back.y - ay) > 1) {
    stats.inconsistent++;
    return null;
  }
  stats.tracked++;
  return match;
}

function sweepMatch(a, middle, b, x, y, predicted, stats, fraction) {
  const match = trackPatch(a, b, x, y, predicted.x, predicted.y, stats);
  if (!match) return null;
  const mx = x + (match.x - x) * fraction, my = y + (match.y - y) * fraction;
  const early = peakMatch(a, middle, x, y, mx, my, 1, false, stats);
  const late = peakMatch(b, middle, match.x, match.y, mx, my, 1, false, stats);
  if (early && late && Math.hypot(early.x - late.x, early.y - late.y) <= 1) {
    const surroundings = peakMatch(a, b, x, y, predicted.x, predicted.y, 1, false, stats, 16);
    if (surroundings && Math.hypot(match.x - surroundings.x, match.y - surroundings.y) <= 1) return match;
  }
  stats.inconsistent++;
  stats.tracked--;
  return null;
}

function trackingStats() {
  return { attempted: 0, textured: 0, ambiguous: 0, inconsistent: 0, tracked: 0 };
}

function projectToPixel(point, camera, w, h, out = new THREE.Vector3()) {
  out.copy(point).project(camera);
  return {
    x: (out.x + 1) * 0.5 * w - 0.5,
    y: (1 - out.y) * 0.5 * h - 0.5,
    ndcZ: out.z,
  };
}

function projectDirectionInfinity(dir, camera, w, h) {
  const rot = new THREE.Matrix4().extractRotation(camera.matrixWorldInverse);
  const v = dir.clone().applyMatrix4(rot);
  const clip = new THREE.Vector4(v.x, v.y, v.z, 0).applyMatrix4(camera.projectionMatrix);
  if (Math.abs(clip.w) < 1e-8) return null;
  return {
    x: (clip.x / clip.w + 1) * 0.5 * w - 0.5,
    y: (1 - clip.y / clip.w) * 0.5 * h - 0.5,
  };
}

function screenFrameOf(neutralCam, upperLeftCam, neutralEye, upperLeftEye) {
  const eyeDelta = Math.hypot(
    upperLeftEye.x - neutralEye.x,
    upperLeftEye.y - neutralEye.y,
    upperLeftEye.z - neutralEye.z,
  );
  const worldDelta = upperLeftCam.position.distanceTo(neutralCam.position);
  const units = eyeDelta > 1e-4 ? worldDelta / eyeDelta : 1;
  const right = new THREE.Vector3(1, 0, 0).applyQuaternion(neutralCam.quaternion);
  const up = new THREE.Vector3(0, 1, 0).applyQuaternion(neutralCam.quaternion);
  const normal = new THREE.Vector3(0, 0, 1).applyQuaternion(neutralCam.quaternion);
  const origin = neutralCam.position.clone()
    .addScaledVector(right, -neutralEye.x * units)
    .addScaledVector(up, -neutralEye.y * units)
    .addScaledVector(normal, -neutralEye.z * units);
  return { origin, right, up, normal, units };
}

function depthMmOf(worldPoint, screenFrame) {
  return worldPoint.clone().sub(screenFrame.origin).dot(screenFrame.normal) / screenFrame.units;
}

function cloneUniformVal(v) {
  if (v == null) return null;
  if (typeof v === 'number' || typeof v === 'boolean') return v;
  if (v.isVector2) return [v.x, v.y];
  if (v.isVector3) return [v.x, v.y, v.z];
  if (v.isVector4) return [v.x, v.y, v.z, v.w];
  if (v.isMatrix3 || v.isMatrix4) return Array.from(v.elements);
  if (Array.isArray(v)) return v.map(cloneUniformVal);
  return null;
}

function uniformDiff(a, b) {
  if (a == null || b == null) return 0;
  if (typeof a === 'number' && typeof b === 'number') return Math.abs(a - b);
  if (Array.isArray(a) && Array.isArray(b) && a.length === b.length) {
    let m = 0;
    for (let i = 0; i < a.length; i++) m = Math.max(m, uniformDiff(a[i], b[i]));
    return m;
  }
  return 0;
}

function isVisiblyRendered(node) {
  for (let p = node; p; p = p.parent) if (!p.visible) return false;
  const mat = node.material;
  if (!mat) return false;
  if (Array.isArray(mat)) return mat.some(m => m && m.visible !== false && !(m.transparent && m.opacity === 0));
  return mat.visible !== false && !(mat.transparent && mat.opacity === 0);
}

function sortedInstanceKeys(mesh) {
  const count = mesh.count;
  const arr = mesh.instanceMatrix.array;
  const rows = new Array(count);
  for (let i = 0; i < count; i++) {
    const o = i * 16;
    rows[i] = [
      arr[o], arr[o + 1], arr[o + 2], arr[o + 4], arr[o + 5], arr[o + 6],
      arr[o + 8], arr[o + 9], arr[o + 10], arr[o + 12], arr[o + 13], arr[o + 14],
    ];
  }
  rows.sort((a, b) => a[9] - b[9] || a[10] - b[10] || a[11] - b[11] || a[0] - b[0]);
  return rows;
}

function instanceSetDiff(a, b) {
  if (a.length !== b.length) return Infinity;
  let max = 0;
  for (let i = 0; i < a.length; i++) {
    const ra = a[i], rb = b[i];
    for (let j = 0; j < 12; j++) {
      const d = Math.abs(ra[j] - rb[j]);
      if (d > max) max = d;
    }
  }
  return max;
}

function basisFromMatrix(e) {
  const cols = [0, 4, 8].map(o => {
    const x = e[o], y = e[o + 1], z = e[o + 2];
    const len = Math.hypot(x, y, z);
    return { x: len > 1e-8 ? x / len : 0, y: len > 1e-8 ? y / len : 0, z: len > 1e-8 ? z / len : 0, len };
  });
  return { pos: [e[12], e[13], e[14]], cols };
}

function compareMatrix(baseE, curE) {
  let raw = 0;
  for (let i = 0; i < 16; i++) {
    const d = Math.abs(baseE[i] - curE[i]);
    if (d > raw) raw = d;
  }
  if (raw < 1e-5) return { posDrift: 0, rotDeg: 0, scaleDrift: 0 };
  const a = basisFromMatrix(baseE), b = basisFromMatrix(curE);
  const posDrift = Math.hypot(b.pos[0] - a.pos[0], b.pos[1] - a.pos[1], b.pos[2] - a.pos[2]);
  let rotDeg = 0, scaleDrift = 0;
  for (let k = 0; k < 3; k++) {
    const ca = a.cols[k], cb = b.cols[k];
    const dot = Math.max(-1, Math.min(1, ca.x * cb.x + ca.y * cb.y + ca.z * cb.z));
    const deg = Math.acos(dot) * 180 / Math.PI;
    if (deg > rotDeg) rotDeg = deg;
    const sd = Math.abs(cb.len - ca.len) / Math.max(1e-6, ca.len);
    if (sd > scaleDrift) scaleDrift = sd;
  }
  return { posDrift, rotDeg, scaleDrift };
}

function isOpaqueSolid(node) {
  if (!isVisiblyRendered(node)) return false;
  const mat = node.material;
  const check = m => m && m.visible !== false && !(m.transparent && m.depthWrite === false);
  return Array.isArray(mat) ? mat.some(check) : check(mat);
}

function snapshotNodes(root) {
  const map = new Map();
  root.traverse(node => {
    if (!node.isMesh || !isVisiblyRendered(node)) return;
    const uniforms = {};
    const mats = Array.isArray(node.material) ? node.material : [node.material];
    for (const m of mats) {
      if (m?.isShaderMaterial && m.uniforms) {
        for (const [k, u] of Object.entries(m.uniforms)) {
          const val = cloneUniformVal(u?.value);
          if (val !== null) uniforms[k] = val;
        }
      }
    }
    map.set(node, {
      name: node.name || node.parent?.name || node.type,
      matrix: node.matrixWorld.elements.slice(),
      instances: node.isInstancedMesh ? sortedInstanceKeys(node) : null,
      uniforms,
      opaque: isOpaqueSolid(node),
    });
  });
  return map;
}

function createVertexProbe(output) {
  const renderer = new THREE.WebGLRenderer({ antialias: false, powerPreference: 'high-performance' });
  renderer.setSize(1, 1, false);
  const gl = renderer.getContext();
  const scene = new THREE.Scene();
  const linked = new WeakSet();
  const origLink = gl.linkProgram.bind(gl);
  gl.linkProgram = program => {
    const vertex = gl.getAttachedShaders(program).find(s => gl.getShaderParameter(s, gl.SHADER_TYPE) === gl.VERTEX_SHADER);
    if (vertex && gl.getShaderSource(vertex).includes('testParallaxClip')) {
      gl.transformFeedbackVaryings(program, ['testParallaxClip'], gl.INTERLEAVED_ATTRIBS);
      linked.add(program);
    }
    origLink(program);
  };
  const feedback = gl.createTransformFeedback();
  const buffer = gl.createBuffer();
  let captured = null, bufferBytes = 0;
  for (const method of ['drawArrays', 'drawArraysInstanced']) {
    const original = gl[method].bind(gl);
    gl[method] = (mode, start, count, instances = 1) => {
      if (!linked.has(gl.getParameter(gl.CURRENT_PROGRAM))) {
        return original(mode, start, count, ...(method === 'drawArraysInstanced' ? [instances] : []));
      }
      const size = count * instances * 4;
      gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK, feedback);
      gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, buffer);
      if (size * 4 > bufferBytes) {
        bufferBytes = size * 4;
        gl.bufferData(gl.TRANSFORM_FEEDBACK_BUFFER, bufferBytes, gl.STREAM_READ);
      }
      gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER, 0, buffer);
      gl.enable(gl.RASTERIZER_DISCARD);
      gl.beginTransformFeedback(mode);
      original(mode, start, count, ...(method === 'drawArraysInstanced' ? [instances] : []));
      gl.endTransformFeedback();
      gl.disable(gl.RASTERIZER_DISCARD);
      gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER, 0, null);
      gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK, null);
      gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, buffer);
      captured = new Float32Array(size);
      gl.getBufferSubData(gl.TRANSFORM_FEEDBACK_BUFFER, 0, captured);
      gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, null);
    };
  }
  const cache = new Map();
  function sampleGeometry(source, maxVerts = 96) {
    const pos = source.attributes.position;
    if (!pos || pos.count === 0) return null;
    const stride = Math.max(1, Math.floor(pos.count / maxVerts));
    const verts = [];
    for (let i = 0; i < pos.count && verts.length < maxVerts; i += stride) verts.push(i);
    while (verts.length % 3) verts.push(verts.at(-1));
    const geom = new THREE.BufferGeometry();
    for (const [name, attr] of Object.entries(source.attributes)) {
      if (attr.isInstancedBufferAttribute) {
        geom.setAttribute(name, attr);
        continue;
      }
      const arr = attr.isInterleavedBufferAttribute ? attr.data.array : attr.array;
      const st = attr.isInterleavedBufferAttribute ? attr.data.stride : attr.itemSize;
      const off = attr.isInterleavedBufferAttribute ? attr.offset : 0;
      const out = new arr.constructor(verts.length * attr.itemSize);
      for (let r = 0; r < verts.length; r++) {
        const id = verts[r];
        for (let c = 0; c < attr.itemSize; c++) out[r * attr.itemSize + c] = arr[id * st + off + c];
      }
      geom.setAttribute(name, new THREE.BufferAttribute(out, attr.itemSize, attr.normalized));
    }
    return { geom, count: verts.length, complete: pos.count <= maxVerts };
  }
  function getMaterial(mat) {
    const key = mat.id + '/' + mat.version;
    if (!cache.has(key)) {
      const src = mat.vertexShader.replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, ' ');
      const entry = [...src.matchAll(/\bvoid\s+main\s*\(\s*(?:void\s*)?\)\s*\{/g)].at(-1);
      if (!entry) return null;
      const clone = mat.clone();
      clone.vertexShader = src.slice(0, entry.index) + 'void testParallaxMain() {' + src.slice(entry.index + entry[0].length) +
        '\nout highp vec4 testParallaxClip; void main() { testParallaxMain(); testParallaxClip = gl_Position; }';
      clone.fragmentShader = mat.glslVersion ? 'out vec4 testOut; void main() { testOut = vec4(1.); }' : 'void main() { gl_FragColor = vec4(1.); }';
      clone.depthTest = clone.depthWrite = false;
      cache.set(key, clone);
    }
    const probe = cache.get(key);
    probe.uniforms = mat.uniforms;
    probe.uniformsNeedUpdate = true;
    return probe;
  }
  const unculled = new Map();
  function fullMaterial(source) {
    if (!source.vertexShader.includes(selectVisibleFaces)) return source;
    if (!unculled.has(source)) {
      const full = source.clone();
      full.vertexShader = source.vertexShader.replace(selectVisibleFaces,
        'if (section.x < 0.) { gl_Position = vec4(0., 0., 2., 1.); return; }');
      full.uniforms = source.uniforms;
      unculled.set(source, full);
    }
    return unculled.get(source);
  }
  function captureScreen(node, camera, w, h, uniformOverrides = null, material = node.material) {
    if (!node.geometry || Array.isArray(material) || !material?.isShaderMaterial) return null;
    const mat = getMaterial(material);
    if (!mat) return null;
    const sampled = sampleGeometry(node.geometry);
    if (!sampled) return null;
    const indexedSubset = sampled.complete && node.geometry.index &&
      node.geometry.drawRange.count < node.geometry.index.count;
    const instances = node.isInstancedMesh ? indexedSubset ? node.count : Math.min(node.count, 16) : 1;
    if (instances === 0) { sampled.geom.dispose(); return null; }
    const saved = [];
    if (uniformOverrides) {
      for (const [k, val] of Object.entries(uniformOverrides)) {
        const u = mat.uniforms[k];
        if (!u) continue;
        const cur = u.value;
        saved.push([u, cloneUniformVal(cur)]);
        if (typeof cur === 'number' && typeof val === 'number') u.value = val;
        else if (cur?.isVector2 && Array.isArray(val)) cur.set(val[0], val[1]);
        else if (cur?.isVector3 && Array.isArray(val)) cur.set(val[0], val[1], val[2]);
        else if (cur?.isVector4 && Array.isArray(val)) cur.set(val[0], val[1], val[2], val[3]);
        else if ((cur?.isMatrix3 || cur?.isMatrix4) && Array.isArray(val)) cur.fromArray(val);
      }
    }
    const mesh = node.isInstancedMesh ? new THREE.InstancedMesh(sampled.geom, mat, instances) : new THREE.Mesh(sampled.geom, mat);
    if (node.isInstancedMesh) {
      mesh.count = instances;
      mesh.instanceMatrix = node.instanceMatrix;
      mesh.instanceColor = node.instanceColor;
    }
    mesh.matrixWorldAutoUpdate = false;
    mesh.matrixWorld.copy(node.matrixWorld);
    mesh.frustumCulled = false;
    mesh.layers.mask = node.layers.mask;
    scene.add(mesh);
    captured = null;
    try {
      renderer.render(scene, camera);
      if (!captured) return null;
      const total = captured.length / 4;
      const screen = new Float32Array(total * 2);
      for (let i = 0; i < total; i++) {
        const cw = captured[i * 4 + 3];
        if (!Number.isFinite(cw) || cw <= 1e-4) {
          screen[i * 2] = NaN;
          continue;
        }
        const nx = captured[i * 4] / cw;
        const ny = captured[i * 4 + 1] / cw;
        if (Math.abs(nx) > 1.2 || Math.abs(ny) > 1.2) {
          screen[i * 2] = NaN;
          continue;
        }
        screen[i * 2] = (nx + 1) * 0.5 * w;
        screen[i * 2 + 1] = (1 - ny) * 0.5 * h;
      }
      return { screen, clips: indexedSubset ? captured : null, count: sampled.count };
    } finally {
      for (const [u, val] of saved) {
        const cur = u.value;
        if (typeof cur === 'number' && typeof val === 'number') u.value = val;
        else if (cur?.isVector2 && Array.isArray(val)) cur.set(val[0], val[1]);
        else if (cur?.isVector3 && Array.isArray(val)) cur.set(val[0], val[1], val[2]);
        else if (cur?.isVector4 && Array.isArray(val)) cur.set(val[0], val[1], val[2], val[3]);
        else if ((cur?.isMatrix3 || cur?.isMatrix4) && Array.isArray(val)) cur.fromArray(val);
      }
      scene.remove(mesh);
      sampled.geom.dispose();
    }
  }
  const skyTarget = new THREE.WebGLRenderTarget(1, 1, { type: THREE.FloatType, depthBuffer: false });
  function captureSky(sky, camera, w, h) {
    skyTarget.setSize(w, h);
    const rgba = new Float32Array(w * h * 4);
    try {
      renderer.setRenderTarget(skyTarget);
      renderer.render(sky, camera);
      renderer.readRenderTargetPixels(skyTarget, 0, 0, w, h, rgba);
    } finally {
      renderer.setRenderTarget(null);
    }
    const luma = new Float32Array(w * h);
    for (let y = 0; y < h; y++) {
      let src = (h - 1 - y) * w * 4;
      for (let i = y * w; i < (y + 1) * w; i++, src += 4) {
        if (!(rgba[src + 3] > 0)) throw new Error('Sky did not cover the viewport');
        luma[i] = 255 * (0.299 * rgba[src] + 0.587 * rgba[src + 1] + 0.114 * rgba[src + 2]);
      }
    }
    return { w, h, luma };
  }
  const primary = new THREE.WebGLRenderTarget(1, 1, {
    minFilter: THREE.NearestFilter, magFilter: THREE.NearestFilter,
    depthTexture: new THREE.DepthTexture(1, 1),
  });
  const packDepth = `
    vec4 encodeProbeDepth(float d) {
      uint v = uint(round(clamp(d, 0., 1.) * 16777215.));
      return vec4(float(v >> 16u), float((v >> 8u) & 255u), float(v & 255u), 255.) / 255.;
    }`;
  const unpackDepth = (bytes, i) => (bytes[i] * 65536 + bytes[i + 1] * 256 + bytes[i + 2]) / 16777215;
  const maskMaterials = new Map();
  const hidden = new THREE.MeshBasicMaterial({ visible: false });
  function maskMaterial(node, material, projected) {
    if (!material?.visible || !material.depthWrite || !material.depthTest || !material.colorWrite) return hidden;
    if (projected && !/\bgl_Position\s*\.\s*z\s*[+*/-]?=(?!=)/.test(material.vertexShader ?? '')) return hidden;
    const key = projected + '/' + node.id + '/' + material.id + '/' + material.version;
    const blendAlpha = material.transparent && material.blending !== THREE.NoBlending;
    if (!maskMaterials.has(key)) {
      if (node.id >= 0xffffff) throw new Error('Depth probe object ID overflow');
      const copy = material.clone();
      if (material.isShaderMaterial) copy.uniforms = { ...material.uniforms };
      copy.blending = THREE.NoBlending;
      copy.onBeforeRender = material.onBeforeRender;
      copy.customProgramCacheKey = () => 'primary/' + projected + '/' + blendAlpha + '/' + material.customProgramCacheKey();
      copy.onBeforeCompile = (shader, renderer) => {
        material.onBeforeCompile(shader, renderer);
        const src = shader.fragmentShader.replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, ' ');
        const main = [...src.matchAll(/\bvoid\s+main\s*\(\s*(?:void\s*)?\)\s*\{/g)].at(-1);
        if (!main) throw new Error('Missing fragment entry point for ' + material.type);
        if (projected) {
          const vertex = shader.vertexShader.replace(/\bgl_Position\s*=\s*([^;]+);/g, 'gl_Position = recordProjection($1);');
          if (vertex === shader.vertexShader) throw new Error('Missing projection in depth-adjusted vertex shader');
          shader.vertexShader = `
            varying highp vec2 physicalZW;
            vec4 recordProjection(vec4 p) {
              physicalZW = p.zw;
              return p;
            }
          ` + vertex;
        }
        const id = node.id + 1;
        shader.uniforms.primaryId = { value: new THREE.Vector3(id >> 16, (id >> 8) & 255, id & 255).divideScalar(255) };
        shader.fragmentShader = src.slice(0, main.index) + 'void primaryFragment() {' + src.slice(main.index + main[0].length) + `
          ${projected ? packDepth + 'varying highp vec2 physicalZW;' : 'uniform vec3 primaryId;'}
          void main() {
            primaryFragment();
            ${blendAlpha ? 'if (gl_FragColor.a < 1.0) discard;' : ''}
            gl_FragColor = ${projected ? 'encodeProbeDepth(0.5 + 0.5 * physicalZW.x / physicalZW.y)' : 'vec4(primaryId, 1.)'};
          }`;
      };
      maskMaterials.set(key, copy);
    }
    const copy = maskMaterials.get(key);
    copy.opacity = material.opacity;
    copy.alphaTest = material.alphaTest;
    if (material.isShaderMaterial) copy.uniformsNeedUpdate = true;
    return copy;
  }
  const packed = new THREE.WebGLRenderTarget(1, 1, { depthBuffer: false });
  const depthQuad = new THREE.Mesh(new THREE.PlaneGeometry(2, 2), new THREE.ShaderMaterial({
    uniforms: { depths: { value: null } },
    depthTest: false, depthWrite: false, blending: THREE.NoBlending,
    vertexShader: 'void main() { gl_Position = vec4(position.xy, 0., 1.); }',
    fragmentShader: `
      uniform highp sampler2D depths;
      ${packDepth}
      void main() {
        gl_FragColor = encodeProbeDepth(texelFetch(depths, ivec2(gl_FragCoord.xy), 0).r);
      }`,
  }));
  depthQuad.frustumCulled = false;
  const screen = new THREE.Camera();
  function readDepth(view, target, w, h, sky) {
    if (!target?.depthTexture || target.width !== w || target.height !== h) {
      throw new Error('Expected a depth texture at the color buffer resolution ' + w + 'x' + h);
    }
    const previous = view.getRenderTarget();
    const bytes = new Uint8Array(w * h * 4);
    try {
      packed.setSize(w, h);
      depthQuad.material.uniforms.depths.value = target.depthTexture;
      view.setRenderTarget(packed);
      view.render(depthQuad, screen);
      view.readRenderTargetPixels(packed, 0, 0, w, h, bytes);
    } finally {
      view.setRenderTarget(previous);
    }
    const depth = new Float32Array(w * h);
    let skyPixels = 0;
    for (let y = 0; y < h; y++) {
      let src = (h - 1 - y) * w * 4;
      for (let i = y * w; i < (y + 1) * w; i++, src += 4) {
        if (bytes[src + 3] !== 255) throw new Error('Incomplete depth readback');
        depth[i] = unpackDepth(bytes, src);
        if (sky && depth[i] === 1) skyPixels++;
      }
    }
    return { w, h, depth, skyPixels };
  }
  function renderMask(root, camera, w, h, sky, projected) {
    const originals = new Map();
    try {
      let active = false;
      root.traverseVisible(node => {
        if (!node.material) return;
        const m = node.material;
        originals.set(node, m);
        const replace = part => {
          const next = maskMaterial(node, part, projected);
          if (next !== hidden) active = true;
          return next;
        };
        node.material = Array.isArray(m) ? m.map(replace) : replace(m);
      });
      if (projected && !active) return null;
      const raw = new Uint8Array(w * h * 4);
      primary.setSize(w, h);
      renderer.setRenderTarget(primary);
      renderer.setClearColor(0, 0);
      renderer.render(root, camera);
      renderer.readRenderTargetPixels(primary, 0, 0, w, h, raw);
      return { mask: readDepth(renderer, primary, w, h, sky), raw };
    } finally {
      for (const [node, material] of originals) node.material = material;
      renderer.setRenderTarget(null);
    }
  }
  function measureProjection(root, camera, mask) {
    const { w, h, depth } = mask;
    const result = renderMask(root, camera, w, h, null, true);
    if (!result) return;
    const { raw, mask: order } = result;
    const geometry = depth.slice();
    let adjusted = 0;
    for (let y = 0; y < h; y++) {
      let src = (h - 1 - y) * w * 4;
      for (let i = y * w; i < (y + 1) * w; i++, src += 4) {
        if (!raw[src + 3] || depth[i] === 1 || Math.abs(order.depth[i] - depth[i]) > 2 / 16777215) continue;
        geometry[i] = unpackDepth(raw, src);
        adjusted++;
      }
    }
    mask.geometry = geometry;
    mask.adjusted = adjusted;
  }
  function captureDepthMask(root, camera, heroSet = null, {
    w = output.drawingBufferWidth, h = output.drawingBufferHeight, sky = null,
  } = {}) {
    const { mask, raw } = renderMask(root, camera, w, h, sky, false);
    const heroes = new Set(Array.from(heroSet ?? [], n => n.id));
    const tag = new Uint8Array(w * h);
    const id = new Uint32Array(w * h);
    for (let y = 0; y < h; y++) {
      let src = (h - 1 - y) * w * 4;
      for (let i = y * w; i < (y + 1) * w; i++, src += 4) {
        if (!raw[src + 3]) continue;
        id[i] = raw[src] * 65536 + raw[src + 1] * 256 + raw[src + 2] - 1;
        tag[i] = heroes.has(id[i]) ? 2 : 1;
      }
    }
    return { ...mask, tag, id };
  }
  function dispose() {
    for (const m of unculled.values()) m.dispose();
    for (const m of cache.values()) m.dispose();
    for (const m of maskMaterials.values()) m.dispose();
    for (const resource of [hidden, skyTarget, primary, packed, depthQuad.geometry, depthQuad.material]) resource.dispose();
    gl.deleteTransformFeedback(feedback);
    gl.deleteBuffer(buffer);
    renderer.dispose();
    renderer.forceContextLoss();
  }
  return { captureScreen, captureDepthMask, measureProjection, readDepth, captureSky, fullMaterial, dispose };
}

function heroVertexBounds(nodes, camera) {
  const v = new THREE.Vector3();
  const camV = new THREE.Vector3();
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
  let nearClipped = 0, total = 0;
  for (const root of nodes) {
    root.traverse(node => {
      if (!node.isMesh || !isVisiblyRendered(node) || node.userData.overlay || node.isLine || node.userData.text !== undefined) return;
      const pos = node.geometry?.attributes?.position;
      if (!pos || pos.count === 0) return;
      const instCount = node.isInstancedMesh ? node.count : 1;
      const instM = new THREE.Matrix4();
      const worldM = new THREE.Matrix4();
      for (let inst = 0; inst < instCount; inst++) {
        if (node.isInstancedMesh) {
          node.getMatrixAt(inst, instM);
          worldM.multiplyMatrices(node.matrixWorld, instM);
        } else {
          worldM.copy(node.matrixWorld);
        }
        for (let i = 0; i < pos.count; i++) {
          if (!landmarkVertex(node, i)) continue;
          v.fromBufferAttribute(pos, i).applyMatrix4(worldM);
          camV.copy(v).applyMatrix4(camera.matrixWorldInverse);
          total++;
          if (-camV.z <= camera.near) {
            nearClipped++;
            continue;
          }
          v.project(camera);
          if (v.x < minX) minX = v.x;
          if (v.x > maxX) maxX = v.x;
          if (v.y < minY) minY = v.y;
          if (v.y > maxY) maxY = v.y;
        }
      }
    });
  }
  if (!total || !Number.isFinite(minX)) {
    return { L: -1, R: -1, B: -1, T: -1, nearClipped, total, worstMarginFrac: -1, worstEdge: 'none' };
  }
  const margins = {
    L: (minX + 1) * 0.5,
    R: (1 - maxX) * 0.5,
    B: (minY + 1) * 0.5,
    T: (1 - maxY) * 0.5,
  };
  let worstEdge = 'L', worstMarginFrac = margins.L;
  for (const [edge, val] of Object.entries(margins)) {
    if (val < worstMarginFrac) { worstMarginFrac = val; worstEdge = edge; }
  }
  return { ...margins, nearClipped, total, worstMarginFrac, worstEdge };
}

function heroOcclusion(heroNodes, root, camera, probe) {
  const heroSet = new Set();
  for (const h of heroNodes) h.traverse(n => { if (n.isMesh) heroSet.add(n); });
  const bounds = heroVertexBounds(heroNodes, camera);
  const fullMask = probe.captureDepthMask(root, camera, heroSet);
  const x0 = Math.max(0, Math.floor(bounds.L * fullMask.w));
  const x1 = Math.min(fullMask.w - 1, Math.ceil((1 - bounds.R) * fullMask.w));
  const y0 = Math.max(0, Math.floor(bounds.T * fullMask.h));
  const y1 = Math.min(fullMask.h - 1, Math.ceil((1 - bounds.B) * fullMask.h));
  if (x1 <= x0 || y1 <= y0) return { heroVisibleFrac: 0, heroPixels: 0, boxPixels: 0 };
  let heroPixels = 0, boxPixels = 0;
  for (let y = y0; y <= y1; y++) {
    const row = y * fullMask.w;
    for (let x = x0; x <= x1; x++) {
      boxPixels++;
      if (fullMask.tag[row + x] === 2) heroPixels++;
    }
  }
  const heroCoverage = boxPixels ? heroPixels / boxPixels : 0;
  return { heroVisibleFrac: heroCoverage, heroPixels, boxPixels };
}

function skyTravel(wall, w, h) {
  const raycaster = new THREE.Raycaster();
  const ndc = new THREE.Vector2();
  const point = new THREE.Vector3();
  return (x, y, from, to) => {
    ndc.set(2 * (x + 0.5) / w - 1, 1 - 2 * (y + 0.5) / h);
    raycaster.setFromCamera(ndc, from);
    const { origin, direction } = raycaster.ray;
    if (wall === null) return projectDirectionInfinity(direction, to, w, h);
    const reach = (wall - origin.z) / direction.z;
    return reach > 0 ? projectToPixel(point.copy(origin).addScaledVector(direction, reach), to, w, h) : null;
  };
}

function skyLayerTracks(frames, cameras, travel) {
  const a = frames.upperLeft.sky, b = frames.lowerLeft.sky;
  if (!a || !b) return [];
  const { w, h } = a;
  function align(first, second, from, to, column) {
    const points = [];
    const margin = 42;
    let ux = 0, uy = 0;
    for (let y = margin; y < h - margin; y += 13) {
      for (let x = Math.round(column) + margin; x < column + w / 6 - margin; x += 11) {
        const p = travel(x, y, from, to);
        if (!p || p.x < margin || p.x >= w - margin || p.y < margin || p.y >= h - margin) continue;
        points.push([y * w + x, p.x, p.y]);
        ux += p.x - x;
        uy += p.y - y;
      }
    }
    if (!points.length) return null;
    ux /= points.length;
    uy /= points.length;
    const src = first.luma, dst = second.luma;
    function loss(x, y) {
      let error = 0;
      for (const [p, px, py] of points) {
        const u = Math.floor(px + x), v = Math.floor(py + y), fx = px + x - u, fy = py + y - v;
        const j = Math.max(0, Math.min(h - 2, v)) * w + Math.max(0, Math.min(w - 2, u));
        const value = (1 - fy) * ((1 - fx) * dst[j] + fx * dst[j + 1])
          + fy * ((1 - fx) * dst[j + w] + fx * dst[j + w + 1]);
        error += Math.abs(src[p] - value);
      }
      return { x, y, error };
    }
    const coarse = [];
    for (let y = Math.min(0, Math.round(-uy)) - 36; y <= Math.max(0, Math.round(-uy)) + 36; y += 4) {
      for (let x = Math.min(0, Math.round(-ux)) - 36; x <= Math.max(0, Math.round(-ux)) + 36; x += 4) coarse.push(loss(x, y));
    }
    const byError = (p, q) => p.error - q.error;
    coarse.sort(byError);
    const refined = coarse.slice(0, 8).map(peak => {
      let best = peak;
      for (const [step, range] of [[0.5, 8], [0.125, 3]]) {
        const { x, y } = best;
        for (let i = -range; i <= range; i++) for (let j = -range; j <= range; j++) {
          const sample = loss(x + i * step, y + j * step);
          if (sample.error < best.error) best = sample;
        }
      }
      return best;
    });
    const candidates = [...coarse, ...refined].sort(byError);
    const best = candidates[0];
    const other = candidates.find(c => Math.hypot(c.x - best.x, c.y - best.y) > 3);
    return other && best.error + 1e-6 < 0.8 * other.error ? { ...best, travel: uy } : null;
  }
  const tracks = [];
  for (let band = 0; band < 6; band++) {
    const column = band * w / 6;
    const fwd = align(a, b, cameras.upperLeft, cameras.lowerLeft, column);
    const back = align(b, a, cameras.lowerLeft, cameras.upperLeft, column);
    if (!fwd || !back || Math.hypot(fwd.x + back.x, fwd.y + back.y) > 1) continue;
    tracks.push({ skyErrPx: Math.hypot(fwd.x, fwd.y), skyRatio: 1 + fwd.y / fwd.travel });
  }
  return tracks;
}

function trackSky(frames, cameras, travel, stats, overlayStats) {
  const { w, h } = frames.upperLeft;
  const tracks = [];
  const overlays = [];
  function clear(mask, x, y) {
    x = Math.round(x);
    y = Math.round(y);
    if (x < 10 || x >= w - 10 || y < 10 || y >= h - 10) return false;
    for (let dy = -8; dy <= 8; dy++) for (let dx = -8; dx <= 8; dx++) {
      if (mask.depth[(y + dy) * w + x + dx] !== 1) return false;
    }
    return true;
  }
  for (const [from, to] of [['upperLeft', 'lowerLeft'], ['upperLeft', 'midLeftDown'], ['midLeftUp', 'lowerLeft']]) {
    const a = frames[from], b = frames[to];
    if (!a.mask.skyPixels || !b.mask.skyPixels) continue;
    for (let sy = 12; sy < h - 10; sy += 28) for (let sx = 12; sx < w - 10; sx += 28) {
      if (!clear(a.mask, sx, sy)) continue;
      const expected = travel(sx, sy, cameras[from], cameras[to]);
      if (!expected || !clear(b.mask, expected.x, expected.y)) continue;
      const sourceSky = retainsPattern(a, sx, sy, true);
      const match = trackPatch(a, b, sx, sy, expected.x, expected.y, sourceSky ? stats : overlayStats, 1, true);
      if (!match || !clear(b.mask, match.x, match.y)) continue;
      const expectedDv = expected.y - sy, observedDv = match.y - sy;
      const destinationSky = retainsPattern(b, match.x, match.y, true);
      (sourceSky && destinationSky ? tracks : overlays).push({
        skyErrPx: Math.hypot(match.x - expected.x, match.y - expected.y),
        skyRatio: observedDv / expectedDv, expectedDv, observedDv, ncc: match.ncc,
      });
    }
  }
  return { tracks, overlays };
}

function readPrimaryFrame(scene, sky, render, gl, frame) {
  const hidden = new Set();
  scene.traverseVisible(node => {
    if (node === sky || !node.material) return;
    for (const material of Array.isArray(node.material) ? node.material : [node.material]) {
      if (material?.visible && (!material.depthWrite || !material.depthTest)) hidden.add(material);
    }
  });
  if (!hidden.size) return frame;
  try {
    for (const material of hidden) material.visible = false;
    render();
    const { w, h, luma } = readFrame(gl);
    if (w !== frame.w || h !== frame.h) throw new Error('Primary and composite frame sizes differ');
    return { w, h, luma, mask: frame.mask };
  } finally {
    for (const material of hidden) material.visible = true;
  }
}

function visiblePrimary(frame, x, y) {
  return frame.mask.depth[Math.round(y) * frame.w + Math.round(x)] !== 1 && retainsPattern(frame, x, y);
}

function retainsPattern(frame, x, y, sky = false) {
  const { primary, w } = frame;
  const ix = Math.round(x), iy = Math.round(y);
  if (primary === frame) return true;
  const a = patchStats(frame.luma, w, ix, iy, 8);
  const b = patchStats(primary.luma, w, ix, iy, 8);
  if (a.std === 0 || b.std === 0 || (sky && !trackable(b, true))) return false;
  let product = 0;
  for (let dy = -8; dy <= 8; dy++) for (let dx = -8; dx <= 8; dx++) {
    const i = (iy + dy) * w + ix + dx;
    product += frame.luma[i] * primary.luma[i];
  }
  return (product / 289 - a.mean * b.mean) / (a.std * b.std) >= 0.8;
}

function unprojectAt(mask, sx, sy, camera, out = new THREE.Vector3()) {
  const { w, h, depth } = mask;
  const x = Math.round(sx), y = Math.round(sy);
  if (x < 0 || y < 0 || x >= w || y >= h) return null;
  const d = (mask.geometry ?? depth)[y * w + x];
  if (d === 1) return null;
  return out.set(2 * (x + 0.5) / w - 1, 1 - 2 * (y + 0.5) / h, d * 2 - 1).unproject(camera);
}

function measureTrackedPixels(frames, cameras, screenFrame, wall) {
  const { w, h } = frames.upperLeft;
  const stats = { primary: trackingStats(), vertical: trackingStats(), diagonal: trackingStats(), radial: trackingStats(),
    sky: trackingStats(), skyOverlay: trackingStats() };
  const surfaceHits = [], verticalTracked = [], diagTracked = [], nearFarTracked = [];
  const primaryTracks = [], overlayTracks = [];
  const pt = new THREE.Vector3();
  function surface(name, x, y) {
    const mask = frames[name].mask;
    const camera = cameras[name];
    const sx = Math.round(x), sy = Math.round(y);
    const point = unprojectAt(mask, sx, sy, camera);
    if (!point) return null;
    const depthMm = depthMmOf(point, screenFrame);
    const rise = ([dx, dy]) => {
      const corner = unprojectAt(mask, sx + dx, sy + dy, camera, pt);
      return corner ? depthMmOf(corner, screenFrame) - depthMm : Infinity;
    };
    const continuous = [[[-7, -7], [7, 7]], [[-7, 7], [7, -7]]].every(ends => {
      const [first, second] = ends.map(rise);
      return Math.max(Math.abs(first), Math.abs(second)) <= 12 && Math.abs(first + second) < 1.5;
    });
    return { sx, sy, point, depthMm, continuous };
  }
  const cx = (w - 1) * 0.5, cy = (h - 1) * 0.5;
  const farKeys = new Set();
  function radial(x, y) {
    const hit = surface('far', x, y);
    if (!hit?.continuous) return;
    const { point, sx, sy, depthMm } = hit;
    const key = sy * w + sx;
    if (farKeys.has(key)) return;
    farKeys.add(key);
    const rFar = Math.hypot(sx - cx, sy - cy);
    if (rFar < 75) return;
    const pNear = projectToPixel(point, cameras.near, w, h);
    const rNearPred = Math.hypot(pNear.x - cx, pNear.y - cy);
    const match = trackPatch(frames.far, frames.near, sx, sy, pNear.x, pNear.y, stats.radial, rNearPred / rFar);
    if (!match || !visiblePrimary(frames.far, sx, sy) || !visiblePrimary(frames.near, match.x, match.y)) return;
    const rNearObs = Math.hypot(match.x - cx, match.y - cy);
    nearFarTracked.push({
      depthMm, rFar, rNearObs, rNearPred,
      scaleObs: rNearObs / rFar, scalePred: rNearPred / rFar,
      drObs: rNearObs - rFar, drPred: rNearPred - rFar,
      rigidErrPx: Math.hypot(match.x - pNear.x, match.y - pNear.y),
    });
  }
  const fraction = cameras.upperLeft.position.distanceTo(cameras.midLeftDown.position)
    / cameras.upperLeft.position.distanceTo(cameras.lowerLeft.position);
  function verticalSample(hit) {
    const { point, sx, sy, depthMm } = hit;
    const pred = projectToPixel(point, cameras.lowerLeft, w, h);
    const match = sweepMatch(frames.upperLeft, frames.midLeftDown, frames.lowerLeft, sx, sy, pred, stats.vertical, fraction);
    const world = frames.upperLeft.primary === frames.upperLeft ? match :
      sweepMatch(frames.upperLeft.primary, frames.midLeftDown.primary, frames.lowerLeft.primary, sx, sy, pred, stats.primary, fraction);
    if (world && frames.lowerLeft.mask.depth[Math.round(world.y) * w + Math.round(world.x)] !== 1) primaryTracks.push({
      source: [sx, sy], expected: [pred.x, pred.y], observed: [world.x, world.y], depthMm, score: world.ncc,
      rigidErrPx: Math.hypot(world.x - pred.x, world.y - pred.y),
      horizDriftPx: Math.abs(world.x - sx),
    });
    const onSurface = match && visiblePrimary(frames.upperLeft, sx, sy) && visiblePrimary(frames.lowerLeft, match.x, match.y);
    if (match) (onSurface ? verticalTracked : overlayTracks).push({
      name: 'surface', depthMm, sx, sy,
      target: surface('lowerLeft', pred.x, pred.y)?.depthMm,
      observed: surface('lowerLeft', match.x, match.y)?.depthMm,
      duObs: match.x - sx, dvObs: match.y - sy,
      duPred: pred.x - sx, dvPred: pred.y - sy,
      rigidErrPx: Math.hypot(match.x - pred.x, match.y - pred.y),
      horizDriftPx: Math.abs(match.x - sx), ncc: match.ncc,
    });
  }
  const cols = 20, rows = 14;
  function feature(name, x, y) {
    let corner = null;
    for (let i = -1; i <= 1; i++) for (let j = -1; j <= 1; j++) {
      if (!i && !j) continue;
      const candidate = surface(name, x + i * w * 0.28 / cols, y + j * h * 0.28 / rows);
      if (!candidate?.continuous) continue;
      const { minEig } = patchStats(frames[name].primary.luma, w, candidate.sx, candidate.sy, 8);
      if (!corner || minEig > corner.minEig) corner = { candidate, minEig };
    }
    return corner?.candidate;
  }
  for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) {
    const x = (0.08 + 0.84 * (c + 0.5) / cols) * w;
    const y = (0.08 + 0.84 * (r + 0.5) / rows) * h;
    radial(x, y);
    const relief = feature('far', x, y);
    if (relief) radial(relief.sx, relief.sy);
    const corner = feature('upperLeft', x, y);
    if (corner) verticalSample(corner);
    const hit = surface('upperLeft', x, y);
    if (!hit) continue;
    surfaceHits.push(hit);
    if (!hit.continuous) continue;
    verticalSample(hit);
    const { point, sx, sy, depthMm } = hit;
    const pNeu = projectToPixel(point, cameras.neutral, w, h);
    const diag = trackPatch(frames.upperLeft, frames.neutral, sx, sy, pNeu.x, pNeu.y, stats.diagonal);
    if (diag && visiblePrimary(frames.upperLeft, sx, sy) && visiblePrimary(frames.neutral, diag.x, diag.y)) diagTracked.push({
      depthMm, duObs: sx - diag.x, duPred: sx - pNeu.x,
      rigidErrPx: Math.hypot(diag.x - pNeu.x, diag.y - pNeu.y),
    });
    const pFar = projectToPixel(point, cameras.far, w, h);
    radial(pFar.x, pFar.y);
  }
  const skyExposed = Object.values(frames).some(f => f.mask?.skyPixels > 0);
  const travel = skyTravel(wall, w, h);
  const { tracks: skyResolved, overlays: skyOverlay } = trackSky(frames, cameras, travel, stats.sky, stats.skyOverlay);
  const skyLayer = skyExposed ? skyLayerTracks(frames, cameras, travel) : [];
  const skyTracked = skyResolved.length ? skyResolved : skyLayer;
  const allDepths = surfaceHits.map(s => s.depthMm);
  const splitDepths = arr => {
    const sorted = [...arr].sort((a, b) => b.depthMm - a.depthMm);
    const k = Math.max(2, Math.floor(sorted.length * 0.25));
    return { near: sorted.slice(0, k), far: sorted.slice(-k) };
  };
  let sweepVertDisparityPx = null, sweepVertExpectedPx = null;
  let sweepHorizDisparityPx = null, sweepHorizExpectedPx = null;
  if (verticalTracked.length >= 6) {
    const { near, far } = splitDepths(verticalTracked);
    sweepVertDisparityPx = median(far.map(p => p.dvObs)) - median(near.map(p => p.dvObs));
    sweepVertExpectedPx = median(far.map(p => p.dvPred)) - median(near.map(p => p.dvPred));
  }
  if (diagTracked.length >= 6) {
    const { near, far } = splitDepths(diagTracked);
    sweepHorizDisparityPx = median(near.map(p => p.duObs)) - median(far.map(p => p.duObs));
    sweepHorizExpectedPx = median(near.map(p => p.duPred)) - median(far.map(p => p.duPred));
  }
  let nearFarScaleNear = null, nearFarScaleFar = null, nearFarScaleDiff = null, nearFarRadialDisparityPx = null;
  if (nearFarTracked.length >= 6) {
    const { near, far } = splitDepths(nearFarTracked);
    nearFarScaleNear = median(near.map(p => p.scaleObs));
    nearFarScaleFar = median(far.map(p => p.scaleObs));
    nearFarScaleDiff = nearFarScaleNear - nearFarScaleFar;
    nearFarRadialDisparityPx = median(near.map(p => p.drObs)) - median(far.map(p => p.drObs));
  }
  return {
    stats,
    buffer: [w, h],
    skyPixels: Object.fromEntries(Object.entries(frames).filter(([, f]) => f.mask).map(([name, f]) => [name, f.mask.skyPixels])),
    surfaceHitCount: surfaceHits.length,
    depthRangeMm: {
      p10: quantile(allDepths, 0.1),
      p50: quantile(allDepths, 0.5),
      p90: quantile(allDepths, 0.9),
      spanMm: allDepths.length ? quantile(allDepths, 0.9) - quantile(allDepths, 0.1) : 0,
    },
    correctedDepthPixels: frames.upperLeft.mask.adjusted ?? 0,
    primaryCount: primaryTracks.length,
    worstPrimary: [...primaryTracks].sort((a, b) => b.rigidErrPx - a.rigidErrPx).slice(0, 8),
    primaryRigidErrP90Px: quantile(primaryTracks.map(p => p.rigidErrPx), 0.9),
    primaryHorizDriftP90Px: quantile(primaryTracks.map(p => p.horizDriftPx), 0.9),
    overlayCount: overlayTracks.length,
    overlayDriftP90Px: quantile(overlayTracks.map(p => p.horizDriftPx), 0.9),
    verticalCount: verticalTracked.length,
    rigidErrMedianPx: median(verticalTracked.map(p => p.rigidErrPx)),
    rigidErrP90Px: quantile(verticalTracked.map(p => p.rigidErrPx), 0.9),
    rigidErrMaxPx: verticalTracked.length ? Math.max(...verticalTracked.map(p => p.rigidErrPx)) : null,
    horizDriftMedianPx: median(verticalTracked.map(p => p.horizDriftPx)),
    horizDriftP90Px: quantile(verticalTracked.map(p => p.horizDriftPx), 0.9),
    worstPatches: [...verticalTracked].sort((a, b) => b.rigidErrPx - a.rigidErrPx).slice(0, 4).map(p => ({
      name: p.name, source: [p.sx,p.sy], depths: [p.depthMm,p.target,p.observed], score: p.ncc, rigidErrPx: +p.rigidErrPx.toFixed(2), horizDriftPx: +p.horizDriftPx.toFixed(2),
      duObs: +p.duObs.toFixed(2), dvObs: +p.dvObs.toFixed(2), dvPred: +p.dvPred.toFixed(2),
    })),
    sweepVertDisparityPx,
    sweepVertExpectedPx,
    sweepHorizDisparityPx,
    sweepHorizExpectedPx,
    nearFarCount: nearFarTracked.length,
    nearFarScaleNear,
    nearFarScaleFar,
    nearFarScaleDiff,
    nearFarRadialDisparityPx,
    nearFarRigidErrP90Px: quantile(nearFarTracked.map(p => p.rigidErrPx), 0.9),
    skyExposed,
    skySource: !skyExposed ? 'occluded' : skyResolved.length ? 'display' : 'isolated',
    skyResolvedCount: skyResolved.length,
    skyOverlayCount: skyOverlay.length,
    skyOverlayRatioMedian: median(skyOverlay.map(p => p.skyRatio)),
    skyLayerCount: skyLayer.length,
    skyLayerErrMedianPx: median(skyLayer.map(p => p.skyErrPx)),
    skyLayerRatioMedian: median(skyLayer.map(p => p.skyRatio)),
    skyCount: skyTracked.length,
    skyErrMedianPx: median(skyTracked.map(p => p.skyErrPx)),
    skyRatioMedian: median(skyTracked.map(p => p.skyRatio)),
    nearFarPixelChange: diffFrames(frames.near, frames.far).changedFraction,
  };
}

function runAudit({ renderPose, getScene, getDraw, getCamera, getVisible, getSky, getWall, gl, trajectory, inspect, probe }) {
  const poses = trajectory.poses;
  const order = ['neutral', 'upperLeft', 'midLeftDown', 'lowerLeft', 'midLeftUp', 'upperLeftReturn', 'neutralAfterSweep', 'near', 'far', 'neutralAfterDepth'];
  const frames = {};
  const cameras = {};
  const t0 = performance.now();
  renderPose(poses.neutral.eye, inspect, 500);
  const visible = getVisible();
  const baseline = snapshotNodes(visible.root);
  const wall = getWall();
  const skyMesh = getSky();
  const baseSkyUniforms = {};
  if (skyMesh?.material?.uniforms) {
    for (const [k, u] of Object.entries(skyMesh.material.uniforms)) {
      const val = cloneUniformVal(u?.value);
      if (val !== null) baseSkyUniforms[k] = val;
    }
  }
  const gliding = new Map();
  const pivoting = new Map();
  const uniformChangers = new Map();
  const skyUniformDrift = {};
  const heroNodes = inspect ? visible.heroOverride ?? landmark(visible.root, visible.kind, trajectory.config.tabletop) : [];
  const heroMargins = {};
  const closeupVisibility = {};
  let closeupOcclusion = null;
  for (const name of order) {
    const eye = poses[name].eye;
    renderPose(eye, inspect, 0);
    const cam = getCamera().clone();
    cam.matrixWorld.copy(getCamera().matrixWorld);
    cam.matrixWorldInverse.copy(getCamera().matrixWorldInverse);
    cam.projectionMatrix.copy(getCamera().projectionMatrix);
    cameras[name] = cam;
    const frame = frames[name] = readFrame(gl);
    if (['upperLeft', 'lowerLeft', 'neutral', 'midLeftDown', 'midLeftUp', 'near', 'far'].includes(name)) {
      const sky = getSky();
      if (sky && (name === 'upperLeft' || name === 'lowerLeft')) frame.sky = probe.captureSky(sky, cam, frame.w, frame.h);
      if (getDraw) {
        const { renderer, target } = getDraw();
        frame.mask = probe.readDepth(renderer, target, frame.w, frame.h, sky);
      } else {
        frame.mask = probe.captureDepthMask(visible.root, cam, null, { w: frame.w, h: frame.h, sky });
      }
      probe.measureProjection(visible.root, cam, frame.mask);
    }
    if (name !== 'neutral') {
      for (const [node, base] of baseline.entries()) {
        if (!isVisiblyRendered(node)) continue;
        const { posDrift, rotDeg, scaleDrift } = compareMatrix(base.matrix, node.matrixWorld.elements);
        const instDrift = base.instances && node.isInstancedMesh
          ? instanceSetDiff(base.instances, sortedInstanceKeys(node)) : 0;
        if (posDrift > 1e-3 || scaleDrift > 1e-3 || instDrift > 1e-3) {
          const prev = gliding.get(node) ?? { name: base.name, posDrift: 0, scaleDrift: 0, instDrift: 0 };
          prev.posDrift = Math.max(prev.posDrift, posDrift);
          prev.scaleDrift = Math.max(prev.scaleDrift, scaleDrift);
          prev.instDrift = Math.max(prev.instDrift, instDrift);
          gliding.set(node, prev);
        }
        if (rotDeg > 0.05) {
          const prev = pivoting.get(node) ?? { name: base.name, rotDeg: 0 };
          prev.rotDeg = Math.max(prev.rotDeg, rotDeg);
          pivoting.set(node, prev);
        }
        const mats = Array.isArray(node.material) ? node.material : [node.material];
        for (const m of mats) {
          if (m?.isShaderMaterial && m.uniforms) {
            for (const [k, baseVal] of Object.entries(base.uniforms)) {
              const cur = cloneUniformVal(m.uniforms[k]?.value);
              if (uniformDiff(baseVal, cur) > 1e-4) {
                const set = uniformChangers.get(node) ?? new Set();
                set.add(k);
                uniformChangers.set(node, set);
              }
            }
          }
        }
      }
      if (skyMesh?.material?.uniforms) {
        for (const [k, baseVal] of Object.entries(baseSkyUniforms)) {
          const cur = cloneUniformVal(skyMesh.material.uniforms[k]?.value);
          const d = uniformDiff(baseVal, cur);
          if (d > 1e-4) skyUniformDrift[k] = Math.max(skyUniformDrift[k] ?? 0, d);
        }
      }
    }
    if (inspect && ['neutral', 'upperLeft', 'lowerLeft', 'near', 'far'].includes(name)) {
      heroMargins[name] = heroVertexBounds(heroNodes, cam);
      const occlusion = heroOcclusion(heroNodes, visible.root, cam, probe);
      closeupVisibility[name] = occlusion;
      if (!closeupOcclusion || occlusion.heroVisibleFrac < closeupOcclusion.heroVisibleFrac) {
        closeupOcclusion = { pose: name, ...occlusion };
      }
    }
    if (frame.mask) {
      frame.primary = readPrimaryFrame(getScene(), getSky(), () => renderPose(eye, inspect, 0), gl, frame);
    }
  }
  const shaderGlides = [];
  const faceSelections = [];
  if (uniformChangers.size && probe) {
    const bw = frames.neutral.w, bh = frames.neutral.h;
    for (const poseName of ['upperLeft', 'lowerLeft', 'near']) {
      renderPose(poses[poseName].eye, inspect, 0);
      const curCam = getCamera();
      const completeFaces = new Map();
      for (const [node, changedKeys] of uniformChangers.entries()) {
        if (gliding.has(node) || pivoting.has(node)) continue;
        const base = baseline.get(node);
        if (!base?.opaque) continue;
        const current = probe.captureScreen(node, curCam, bw, bh, null);
        const reference = probe.captureScreen(node, curCam, bw, bh, base.uniforms);
        const sCur = current?.screen, sNeutralUniforms = reference?.screen;
        if (!sCur || !sNeutralUniforms || sCur.length !== sNeutralUniforms.length) continue;
        let maxPx = 0;
        for (let i = 0; i < sCur.length; i += 2) {
          if (!Number.isFinite(sCur[i]) || !Number.isFinite(sNeutralUniforms[i])) continue;
          const d = Math.hypot(sCur[i] - sNeutralUniforms[i], sCur[i + 1] - sNeutralUniforms[i + 1]);
          if (d > maxPx) maxPx = d;
        }
        if (maxPx > 0.35) {
          if (current.clips && reference.clips) {
            const full = probe.fullMaterial(node.material);
            const live = full === node.material ? current : probe.captureScreen(node, curCam, bw, bh, null, full);
            const fixed = full === node.material ? reference : probe.captureScreen(node, curCam, bw, bh, base.uniforms, full);
            if (live?.clips && fixed?.clips &&
                sameIndexedFaces(live.clips, fixed.clips, node.geometry.index.array, current.count)) {
              completeFaces.set(node, { ...node.geometry.drawRange, full });
              continue;
            }
          }
          const existing = shaderGlides.find(s => s.name === base.name);
          if (existing) existing.pixelDrift = Math.max(existing.pixelDrift, maxPx);
          else shaderGlides.push({
            name: base.name,
            uniforms: [...changedKeys],
            pixelDrift: maxPx,
          });
        }
      }
      if (completeFaces.size) {
        const originals = new Map();
        renderPose(poses[poseName].eye, inspect, 0);
        const native = readFrame(gl);
        const complete = { value: false };
        try {
          for (const [node, range] of completeFaces) {
            if (node.material !== range.full && !originals.has(node.material)) {
              originals.set(node.material, node.material.vertexShader);
              node.material.uniforms.checkAllFaces = complete;
              node.material.vertexShader = 'uniform bool checkAllFaces;\n' + node.material.vertexShader.replace(selectVisibleFaces,
                'if (checkAllFaces) { if (section.x < 0.) { gl_Position = vec4(0.,0.,2.,1.); return; } } else {' + selectVisibleFaces + '}');
              node.material.needsUpdate = true;
            }
          }
          visible.root.traverse(node => {
            if (originals.has(node.material) && node.geometry?.index && !completeFaces.has(node)) {
              completeFaces.set(node, { ...node.geometry.drawRange });
            }
          });
          renderPose(poses[poseName].eye, inspect, 0);
          const control = readFrame(gl);
          complete.value = true;
          for (const node of completeFaces.keys()) {
            const { geometry, instanceMatrix, instanceColor } = node;
            if (originals.has(node.material)) {
              const { section } = geometry.attributes;
              for (let i = 0; i < node.count; i++) {
                if (section.getX(i) >= 0) continue;
                if (!i || section.getX(i-1) !== -1-section.getX(i) || section.getY(i-1) !== section.getY(i) ||
                    section.getZ(i-1) !== section.getZ(i)) throw Error('Unpaired opposite face');
                for (const { array, itemSize } of [instanceMatrix, instanceColor]) {
                  for (let j = i * itemSize; j < (i + 1) * itemSize; j++) {
                    if (array[j] !== array[j-itemSize]) throw Error('Opposite faces disagree on placement or color');
                  }
                }
              }
            }
            geometry.setDrawRange(0, geometry.index.count);
          }
          renderPose(poses[poseName].eye, inspect, 0);
          const measured = readFrame(gl);
          const pixels = measured.rgba, expected = control.rgba;
          const changed = pixels.findIndex((channel,i) => channel !== expected[i]);
          if (pixels.length !== expected.length || changed >= 0) {
            const delta = diffFrames(measured, control);
            throw Error('Omitted faces change the rendered surface at ' + poseName + ' ' +
              JSON.stringify({inspect, changed, delta, native: diffFrames(control, native), replay: diffFrames(control, frames[poseName]), meshes: [...new Set([...completeFaces.keys()].map(node=>node.name))]}));
          }
          faceSelections.push({ pose: poseName, geometries: completeFaces.size, pixels: pixels.length / 4, native: diffFrames(control, native) });
        } finally {
          for (const [material, shader] of originals) {
            material.vertexShader = shader;
            delete material.uniforms.checkAllFaces;
            material.needsUpdate = true;
          }
          for (const [node, range] of completeFaces) node.geometry.setDrawRange(range.start, range.count);
        }
      }
    }
  }
  renderPose(poses.neutral.eye, inspect, 0);
  const screenFrame = screenFrameOf(cameras.neutral, cameras.upperLeft, poses.neutral.eye, poses.upperLeft.eye);
  const pixels = measureTrackedPixels(frames, cameras, screenFrame, wall);
  const returnSweep = diffFrames(frames.upperLeft, frames.upperLeftReturn);
  const returnNeutralSweep = diffFrames(frames.neutral, frames.neutralAfterSweep);
  const returnNeutralDepth = diffFrames(frames.neutral, frames.neutralAfterDepth);
  const elapsedMs = performance.now() - t0;
  let worstCloseup = null;
  if (inspect) {
    for (const [poseName, m] of Object.entries(heroMargins)) {
      if (!worstCloseup || m.nearClipped > worstCloseup.nearClipped ||
        (m.nearClipped === worstCloseup.nearClipped && m.worstMarginFrac < worstCloseup.worstMarginFrac)) {
        worstCloseup = { pose: poseName, ...m };
      }
    }
  }
  return {
    inspect,
    elapsedMs,
    buffer: [frames.neutral.w, frames.neutral.h],
    glidingNodes: [...gliding.values()],
    pivotingNodes: [...pivoting.values()],
    shaderGlides,
    faceSelections,
    skyUniformDrift,
    returnDiff: {
      sweep: returnSweep,
      neutralSweep: returnNeutralSweep,
      neutralDepth: returnNeutralDepth,
      maxMeanDiff: Math.max(returnSweep.meanDiff, returnNeutralSweep.meanDiff, returnNeutralDepth.meanDiff),
      maxChangedFraction: Math.max(returnSweep.changedFraction, returnNeutralSweep.changedFraction, returnNeutralDepth.changedFraction),
    },
    pixels,
    heroName: heroNodes[0]?.name || heroNodes[0]?.userData?.motionId || null,
    heroMargins: inspect ? heroMargins : null,
    closeupOcclusion,
    closeupVisibility,
    worstCloseup,
  };
}

function makePatternTexture(seed) {
  const size = 256;
  const data = new Uint8Array(size * size * 4);
  const hash = (ix, iy, s) => {
    let n = Math.imul(ix, 374761393) + Math.imul(iy, 668265263) + Math.imul(s, 1442695041);
    n = (n ^ (n >>> 13)) * 1274126177;
    return ((n ^ (n >>> 16)) >>> 0) / 4294967295;
  };
  const vnoise = (x, y, freq, s) => {
    const fx = x / freq, fy = y / freq;
    const ix = Math.floor(fx), iy = Math.floor(fy);
    const tx = fx - ix, ty = fy - iy;
    const ux = tx * tx * (3 - 2 * tx), uy = ty * ty * (3 - 2 * ty);
    const a = hash(ix, iy, s), b = hash(ix + 1, iy, s);
    const c = hash(ix, iy + 1, s), d = hash(ix + 1, iy + 1, s);
    return a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy;
  };
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const i = (y * size + x) * 4;
      const n1 = vnoise(x, y, 22, seed * 7 + 1);
      const n2 = vnoise(x, y, 8, seed * 7 + 2);
      const n3 = vnoise(x, y, 3, seed * 7 + 3);
      const base = 24 + 210 * (0.35 * n1 + 0.35 * n2 + 0.3 * n3);
      data[i] = Math.max(12, Math.min(244, base + (seed % 3 === 0 ? 28 : -8)));
      data[i + 1] = Math.max(12, Math.min(244, base + (seed % 3 === 1 ? 28 : -8)));
      data[i + 2] = Math.max(12, Math.min(244, base + (seed % 3 === 2 ? 28 : -8)));
      data[i + 3] = 255;
    }
  }
  const tex = new THREE.DataTexture(data, size, size);
  tex.wrapS = tex.wrapT = THREE.ClampToEdgeWrapping;
  tex.minFilter = THREE.LinearFilter;
  tex.magFilter = THREE.LinearFilter;
  tex.needsUpdate = true;
  return tex;
}

export function correspondenceWitness() {
  const renderer = new THREE.WebGLRenderer({ antialias: false, powerPreference: 'high-performance' });
  const w = 256, h = 192, x = 128, y = 96;
  renderer.setSize(w, h, false);
  const camera = new THREE.OrthographicCamera(-w / 2, w / 2, h / 2, -h / 2, 1, 10);
  camera.position.z = 5;
  const material = new THREE.ShaderMaterial({
    uniforms: { period: { value: 0 }, duplicate: { value: false } },
    vertexShader: `
      varying vec2 cell;
      void main() {
        cell = position.xy;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.);
      }`,
    fragmentShader: `
      varying vec2 cell;
      uniform float period;
      uniform bool duplicate;
      void main() {
        vec2 p = floor(cell);
        if (period > 0.) p = mod(p, period);
        bool damaged = duplicate && abs(p.x) < 10.;
        if (duplicate && abs(p.x - 22.) < 10.) p.x -= 22.;
        float v = fract(sin(dot(p, vec2(12.9898,78.233))) * 43758.5453);
        if (damaged) v = mix(v, fract(p.x * .53 + p.y * .45), .25);
        gl_FragColor = vec4(vec3(v), 1.);
      }`,
  });
  const sheet = new THREE.Mesh(new THREE.PlaneGeometry(w * 2, h * 2), material);
  function draw(offset, period = 0, duplicate = false) {
    camera.position.x = -offset;
    material.uniforms.period.value = period;
    material.uniforms.duplicate.value = duplicate;
    renderer.render(sheet, camera);
    return readFrame(renderer.getContext());
  }
  function observe(a, b, expected, middle) {
    const stats = trackingStats();
    const match = middle ? sweepMatch(a, middle, b, x, y, {x: x + expected, y}, stats, 0.5)
      : trackPatch(a, b, x, y, x + expected, y, stats);
    return { dx: match ? match.x - x : null, dy: match ? match.y - y : null, ncc: match?.ncc, stats };
  }
  try {
    const first = draw(0);
    return {
      valid: observe(first, draw(13), 13),
      driftSweep: observe(first, draw(19), 13, draw(9)),
      hiddenSweep: observe(first, draw(19), 13, draw(9, 8)),
      still: observe(first, draw(0), 13),
      farStill: observe(first, draw(0), 65),
      drift: observe(first, draw(19), 13),
      repeated: observe(draw(0, 8), draw(13, 8), 13),
      reverse: observe(draw(0, 0, true), draw(13), 13),
    };
  } finally {
    material.dispose();
    sheet.geometry.dispose();
    renderer.dispose();
    renderer.forceContextLoss();
  }
}

export function orderedSurface() {
  const renderer = new THREE.WebGLRenderer({ antialias: false });
  renderer.setSize(VIEW_W, VIEW_H, false);
  const probe = createVertexProbe(renderer.getContext());
  const root = new THREE.Scene();
  const camera = new THREE.OrthographicCamera(-1, 1, 1, -1, 1, 11);
  camera.position.z = 6;
  const plane = new THREE.PlaneGeometry(2, 2);
  const rear = new THREE.Mesh(plane, new THREE.MeshBasicMaterial({ color: 0x00ff00 }));
  const front = new THREE.Mesh(plane, new THREE.ShaderMaterial({
    uniforms: { order: { value: 0 } },
    vertexShader: `
      uniform float order;
      varying vec2 cell;
      void main() {
        cell = uv;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.);
        gl_Position.z = mix(gl_Position.z, gl_Position.w, order);
      }`,
    fragmentShader: `
      varying vec2 cell;
      void main() {
        if (cell.x < .25) discard;
        gl_FragColor = vec4(1., 0., 0., 1.);
      }`,
  }));
  front.position.z = 1;
  root.add(rear, front);
  try {
    return [0, .1, .4, -.2].map(order => {
      front.material.uniforms.order.value = order;
      renderer.render(root, camera);
      const mask = probe.captureDepthMask(root, camera);
      probe.measureProjection(root, camera, mask);
      let wrong = 0, worstDraw = 0, worstGeometry = 0;
      const point = new THREE.Vector3();
      for (let y = 0; y < mask.h; y += 7) for (let x = 0; x < mask.w; x++) {
        const i = y * mask.w + x;
        const visible = x >= mask.w / 4 && .4 + .6 * order < .5;
        const draw = visible ? .4 + .6 * order : .5;
        if (mask.id[i] !== (visible ? front : rear).id) wrong++;
        worstDraw = Math.max(worstDraw, Math.abs(draw - mask.depth[i]));
        const actual = unprojectAt(mask, x, y, camera, point);
        worstGeometry = Math.max(worstGeometry, Math.abs((visible ? 1 : 0) - actual.z));
      }
      return { order, wrong, worstDraw, worstGeometry };
    });
  } finally {
    probe.dispose();
    for (const item of [rear.material, front.material, plane, renderer]) item.dispose();
    renderer.forceContextLoss();
  }
}

export function depthWitness() {
  const renderer = new THREE.WebGLRenderer({ antialias: false, powerPreference: 'high-performance' });
  renderer.setSize(VIEW_W, VIEW_H, false);
  const gl = renderer.getContext();
  const probe = createVertexProbe(gl);
  const scene = new THREE.Scene();
  const camera = new THREE.OrthographicCamera(-1, 1, 1, -1, 1, 11);
  camera.position.z = 6;
  const plane = new THREE.PlaneGeometry(2, 2);
  const rear = new THREE.Mesh(plane, new THREE.MeshBasicMaterial({ color: 0x00ff00 }));
  const displaced = new THREE.Mesh(plane.toNonIndexed(), new THREE.ShaderMaterial({
    uniforms: { lift: { value: 2 } },
    vertexShader: `
      uniform float lift;
      varying vec2 cell;
      void main() {
        cell = uv;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position.xy, position.z + lift, 1.);
      }`,
    fragmentShader: `
      varying vec2 cell;
      void main() {
        if (cell.x < 0.25 || cell.y < 0.25) discard;
        gl_FragDepth = gl_FragCoord.z - (cell.x > 0.75 ? 0.05 : 0.);
        gl_FragColor = vec4(1., 0., 0., 1.);
      }`,
  }));
  displaced.position.z = -1;
  const reversed = new THREE.Mesh(plane, new THREE.MeshBasicMaterial({ color: 0x0000ff, side: THREE.BackSide }));
  reversed.position.z = 2;
  const canvas = document.createElement('canvas');
  canvas.width = 256;
  canvas.height = 128;
  const ctx = canvas.getContext('2d');
  ctx.fillStyle = 'black';
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.fillStyle = 'white';
  ctx.font = 'bold 80px sans-serif';
  ctx.fillText('Aa', 60, 90);
  const text = new THREE.CanvasTexture(canvas);
  const overlay = new THREE.MeshBasicMaterial({ alphaMap: text, transparent: true, depthWrite: false });
  const cutout = new THREE.MeshBasicMaterial({ alphaMap: text, alphaTest: 0.5 });
  const label = new THREE.Mesh(plane, overlay);
  label.position.z = 3;
  const veil = new THREE.Mesh(plane, new THREE.MeshBasicMaterial({ opacity: 0.25, transparent: true }));
  veil.position.z = 2.5;
  scene.add(rear, displaced, reversed, label, veil);
  function sample(lift, overlays = false, back = false, letters = false) {
    reversed.visible = back;
    displaced.material.uniforms.lift.value = lift;
    label.visible = overlays || letters;
    label.material = letters ? cutout : overlay;
    veil.visible = overlays;
    renderer.render(scene, camera);
    const color = readFrame(gl);
    const mask = probe.captureDepthMask(scene, camera, new Set([displaced]));
    let wrongId = 0, wrongTag = 0, wrongColor = 0, worstDepth = 0, hero = 0, ink = 0;
    for (let y = 0; y < color.h; y++) for (let x = 0; x < color.w; x++) {
      const i = y * color.w + x;
      const j = Math.floor(y * mask.h / color.h) * mask.w + Math.floor(x * mask.w / color.w);
      const glyph = letters && color.rgba[i * 4 + 2] > 128;
      const front = !glyph && lift > 1 && x >= color.w / 4 && y < 3 * color.h / 4;
      const expected = glyph ? 0.2 : front ? 0.4 - (x >= 3 * color.w / 4 ? 0.05 : 0) : 0.5;
      if (mask.tag[j] === 2) hero++;
      if (mask.id?.[j] !== (glyph ? label : front ? displaced : rear).id) wrongId++;
      if (mask.tag[j] !== (front ? 2 : 1)) wrongTag++;
      worstDepth = Math.max(worstDepth, Math.abs(mask.depth[j] - expected));
      if (!overlays && color.rgba[i * 4 + (front ? 0 : 1)] !== 255) wrongColor++;
      if (color.rgba[i * 4 + 2] > 128) ink++;
    }
    return { dimensions: [mask.w, mask.h], wrongId, wrongTag, wrongColor, worstDepth, hero, ink };
  }
  try {
    return { flat: sample(0), displaced: sample(2), reversed: sample(2, false, true), overlaid: sample(2, true), letters: sample(2, false, false, true), restored: sample(0) };
  } finally {
    probe.dispose();
    for (const m of [rear.material, reversed.material, displaced.material, overlay, cutout, veil.material]) m.dispose();
    for (const resource of [plane, displaced.geometry, text, renderer]) resource.dispose();
    renderer.forceContextLoss();
  }
}

export function witness({ mode, closeup = false, foreground = false, wall = null, judged = null }) {
  const trajectory = desktopTrajectory();
  const mount = document.createElement('section');
  const canvas = document.createElement('canvas');
  canvas.style.cssText = `display:block;width:${VIEW_W}px;height:${VIEW_H}px`;
  mount.append(canvas);
  document.body.append(mount);
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, powerPreference: 'high-performance' });
  renderer.setSize(VIEW_W, VIEW_H, false);
  const gl = renderer.getContext();
  const probe = createVertexProbe(gl);
  const projection = createProjection();
  const textures = [1, 2, 3, 4].map(makePatternTexture);
  textures[3].wrapT = THREE.RepeatWrapping;
  const size = { width: VIEW_W, height: VIEW_H, bufferWidth: VIEW_W, bufferHeight: VIEW_H, top: 0, bottom: VIEW_H };

  function runCase(mode) {
    const scene = new THREE.Scene();
    const root = new THREE.Group();
    root.position.set(0, 0, 26);
    scene.add(root);
    const skyMat = new THREE.ShaderMaterial({
      side: THREE.BackSide,
      depthWrite: false,
      uniforms: { map: { value: textures[3] }, dip: { value: 0 }, viewer: { value: new THREE.Vector3() }, chair: { value: new THREE.Vector3() } },
      vertexShader: `
        varying vec3 dir;
        void main() {
          dir = position;
          vec4 p = projectionMatrix * vec4(mat3(viewMatrix) * position, 1.);
          gl_Position = p.xyww;
          ${mode === 'skyOnly' ? 'gl_Position.xy += projectionMatrix[2].xy * p.w;' : ''}
        }
      `,
      fragmentShader: `
        uniform sampler2D map;
        uniform float dip;
        uniform vec3 viewer, chair;
        varying vec3 dir;
        void main() {
          vec3 d = normalize(${wall === null ? 'dir' : `dir * ((float(${wall}) - viewer.z) / min(dir.z, -.001)) + viewer - chair`});
          vec2 uv = vec2(clamp(atan(d.x, -d.z) * 1.1 + 0.5, 0.02, 0.98), asin(clamp(d.y, -1., 1.)) * 2.1 + 0.35 + dip);
          gl_FragColor = texture2D(map, uv);
        }
      `,
    });
    const sky = new THREE.Mesh(new THREE.SphereGeometry(1, 24, 12), skyMat);
    sky.frustumCulled = false;
    sky.renderOrder = 1000;
    scene.add(sky);
    if (foreground) {
      const veil = new THREE.Mesh(new THREE.PlaneGeometry(2, 2), new THREE.ShaderMaterial({
        transparent: true,
        depthWrite: false,
        vertexShader: 'void main() { gl_Position = vec4(position.xy, 1., 1.); }',
        fragmentShader: `
          void main() {
            vec2 p = floor(gl_FragCoord.xy);
            float ink = fract(sin(dot(p, vec2(12.9898,78.233))) * 43758.5453);
            gl_FragColor = vec4(vec3(ink), gl_FragCoord.x < float(${VIEW_W}) * .7 ? .9 : .01);
          }
        `,
      }));
      veil.frustumCulled = false;
      scene.add(veil);
    }

    const points = [];
    for (const x of [-40, 40]) for (const y of [0, 40]) for (const z of [4, 48]) points.push(new THREE.Vector3(x, y, z));
    const baseFraming = { kind: 'skyline', points, top: 0, bottom: VIEW_H, detail: 0, inspection: { pitch: 0.22, level: 21 } };
    const neutralPass = projection.update({ ...size, config: desktopConfig, eye: trajectory.poses.neutral.eye, framing: baseFraming })[0].camera.clone();
    const ulPass = projection.update({ ...size, config: desktopConfig, eye: trajectory.poses.upperLeft.eye, framing: baseFraming })[0].camera.clone();
    const sf = screenFrameOf(neutralPass, ulPass, trajectory.poses.neutral.eye, trajectory.poses.upperLeft.eye);

    const flat = mode === 'flatDepth';
    const stageGroup = new THREE.Group();
    stageGroup.position.copy(sf.origin).sub(root.position);
    stageGroup.quaternion.copy(neutralPass.quaternion);
    root.add(stageGroup);

    const nearZ = flat ? 0 : 18;
    const farZ = flat ? 0 : -34;

    const backWall = new THREE.Mesh(
      new THREE.PlaneGeometry(140, 30),
      new THREE.MeshBasicMaterial({ map: textures[0] }),
    );
    backWall.name = 'Back wall';
    backWall.position.set(0, -24, farZ);
    stageGroup.add(backWall);

    const midPanel = new THREE.Mesh(
      new THREE.PlaneGeometry(42, 22),
      new THREE.MeshBasicMaterial({ map: textures[1] }),
    );
    midPanel.name = 'Screen plane panel';
    midPanel.position.set(-28, -18, 0);
    stageGroup.add(midPanel);

    const frontMat = mode === 'gliding' || mode === 'vertexGlide' ? new THREE.ShaderMaterial({
      uniforms: { map: { value: textures[2] }, viewer: { value: new THREE.Vector3() } },
      vertexShader: `
        uniform vec3 viewer;
        varying vec2 vUv;
        void main() {
          vUv = uv;
          vec3 p = position;
          p.x += viewer.x * 0.12;
          p.y += viewer.y * 0.12;
          gl_Position = projectionMatrix * modelViewMatrix * vec4(p, 1.);
        }
      `,
      fragmentShader: `
        uniform sampler2D map;
        varying vec2 vUv;
        void main() { gl_FragColor = texture2D(map, vUv); }
      `,
    }) : new THREE.MeshBasicMaterial({ map: textures[2] });
    const frontPillar = new THREE.Mesh(flat ? new THREE.PlaneGeometry(34, 22) : new THREE.BoxGeometry(24, 20, 8), frontMat);
    frontPillar.name = 'Hero pillar';
    frontPillar.position.set(22, -16, nearZ);
    stageGroup.add(frontPillar);

    const card = new THREE.Mesh(
      new THREE.PlaneGeometry(20, 12),
      new THREE.MeshBasicMaterial({ map: textures[1] }),
    );
    card.name = 'Pivot card';
    card.position.set(-4, -12, nearZ * 0.45);
    stageGroup.add(card);

    const visible = { root, kind: 'synthetic', points, heroOverride: [frontPillar] };
    let currentCam = null;

    function renderPose(eye, inspect) {
      const scale = inspect ? (mode === 'clippedCloseup' ? 4.8 : 1.15) : 1;
      frontPillar.scale.setScalar(scale);
      frontPillar.position.set(inspect ? 0 : 22, inspect ? 0 : -16, nearZ);
      if (mode === 'gliding' || mode === 'meshGlide') {
        midPanel.position.set(-28 + eye.x * 0.14, -18 + eye.y * 0.14, 0);
      } else {
        midPanel.position.set(-28, -18, 0);
      }
      const framing = { kind: 'skyline', points, top: 0, bottom: VIEW_H, detail: inspect ? 1 : 0, inspection: { pitch: 0.22, level: 21 } };
      const passes = projection.update({ ...size, config: desktopConfig, eye, framing });
      currentCam = passes[0].camera;
      if (wall !== null) skyMat.uniforms.viewer.value.copy(currentCam.position);
      skyMat.uniforms.chair.value.copy(neutralPass.position);
      if (frontMat.uniforms) {
        frontMat.uniforms.viewer.value.copy(currentCam.position);
      }
      if (mode === 'falsePivot' || mode === 'pivotOnly') card.lookAt(currentCam.position);
      else card.rotation.set(0, 0, 0);
      skyMat.uniforms.dip.value = mode === 'falsePivot' ? (eye.y / 180) * 0.6 : 0;
      scene.updateMatrixWorld(true);
      renderer.setClearColor(0x000000, 1);
      renderer.clear();
      const display = currentCam.clone();
      if (mode === 'cameraDrift') display.projectionMatrix.elements[8] += 0.0003 * eye.y;
      renderer.render(scene, display);
    }

    const inspect = closeup;
    const result = runAudit({
      renderPose,
      getScene: () => scene,
      getCamera: () => currentCam,
      getVisible: () => visible,
      getSky: () => sky,
      getWall: () => judged,
      gl,
      trajectory,
      inspect,
      probe,
    });
    if (inspect) {
      const bounds = {};
      for (const name of ['neutral', 'upperLeft', 'lowerLeft', 'near', 'far']) {
        renderPose(trajectory.poses[name].eye, true);
        bounds[name] = heroVertexBounds([frontPillar], currentCam);
      }
      let worst = null;
      for (const [poseName, m] of Object.entries(bounds)) {
        if (!worst || m.nearClipped > worst.nearClipped ||
          (m.nearClipped === worst.nearClipped && m.worstMarginFrac < worst.worstMarginFrac)) {
          worst = { pose: poseName, ...m };
        }
      }
      result.closeupBounds = bounds;
      result.worstCloseup = worst;
    }
    scene.traverse(n => {
      if (n.geometry) n.geometry.dispose();
      if (n.material) n.material.dispose();
    });
    return result;
  }

  try {
    return { trajectory: trajectory.metrics, result: runCase(mode) };
  } finally {
    probe.dispose();
    for (const tex of textures) tex.dispose();
    renderer.dispose();
    renderer.forceContextLoss();
    mount.remove();
  }
}

function openDesktopScene(kind, layout = desktopConfig) {
  delete globalThis.aacNativeHinge;
  const mount = document.createElement('section');
  const canvas = document.createElement('canvas');
  canvas.style.cssText = `display:block;width:${VIEW_W}px;height:${VIEW_H}px`;
  mount.dataset.kind = kind;
  mount.append(canvas);
  document.body.append(mount);
  const loads = [];
  const NativeImage = globalThis.Image;
  globalThis.Image = class extends NativeImage {
    set src(value) {
      const loaded = new Promise(resolve => {
        this.addEventListener('load', () => resolve(), { once: true });
        this.addEventListener('error', () => resolve(), { once: true });
      });
      super.src = value;
      loads.push(Promise.all([loaded, this.decode().catch(() => {})]));
    }
    get src() { return super.src; }
  };
  let captured = {};
  let failed = false;
  const stage = createStage(canvas, () => {}, () => { failed = true; }, (scene, passes, config, size, visible) => {
    captured = { scene, passes, config, size, visible };
    scene.onAfterRender = (renderer, _, camera) => {
      if (camera === passes[0].camera) captured.draw = { renderer, target: renderer.getRenderTarget() };
    };
  });
  const gl = canvas.getContext('webgl2');
  const chart = exhibit(kind);
  const spec = reel.scenes.find(s => s.kind === kind);
  const clock = spec?.clock ?? 12;
  const selected = chart.items[kind === 'heat' ? 144 : 0].id;
  return {
    stage,
    gl,
    canvas,
    clock,
    get failed() { return failed; },
    get captured() { return captured; },
    async ready() {
      stage.resize();
      stage.set(chart, selected, 'cinematic', true, 'entry');
      await Promise.all(loads);
      stage.frame(layout, { x: 0, y: 0, z: NEUTRAL_Z }, 1, clock, true, 0, { angle: 0, inspect: false });
      await Promise.all(loads);
      globalThis.Image = NativeImage;
      await new Promise(resolve => requestAnimationFrame(() => resolve()));
    },
    render(eye, inspect = false, delta = 0, config = layout) {
      if (!stage.frame(config, eye, 1, clock, true, delta, { angle: 0, inspect })) {
        throw new Error('Desktop window frame rejected for ' + kind);
      }
      if (failed || gl.getError() || gl.isContextLost()) {
        throw new Error('WebGL failure in ' + kind);
      }
    },
    close() {
      globalThis.Image = NativeImage;
      stage.dispose();
      mount.remove();
    },
  };
}

let activeSession = null;

export async function measureView(kind, inspect, headShare, tabletop) {
  activeSession?.close();
  activeSession = null;
  const trajectory = desktopTrajectory(headShare, tabletop);
  const page = openDesktopScene(kind, trajectory.config);
  const probe = createVertexProbe(page.gl);
  page.poses = trajectory.poses;
  activeSession = page;
  const memBefore = performance.memory?.usedJSHeapSize ?? null;
  const tStart = performance.now();
  try {
    await page.ready();
    const getSky = () => {
      const layers = page.captured.scene.children.filter(n => n.isMesh && isVisiblyRendered(n)
        && !n.material.transparent && !n.material.depthWrite && n.material.depthTest && n.material.side === THREE.BackSide);
      if (layers.length !== 1) throw new Error('Expected one visible sky layer, got ' + layers.length);
      return layers[0];
    };
    const common = {
      renderPose: (eye, inspect, delta) => page.render(eye, inspect, delta),
      getScene: () => page.captured.scene,
      getDraw: () => page.captured.draw,
      getCamera: () => page.captured.passes[0].camera,
      getVisible: () => page.captured.visible,
      getSky,
      getWall: () => farthest(page.captured.scene.getObjectByName(lastScenery[kind]), page.captured.passes[0].camera).z,
      gl: page.gl,
      trajectory,
      probe,
    };
    const view = runAudit({ ...common, inspect });
    const memAfter = performance.memory?.usedJSHeapSize ?? null;
    return {
      kind,
      trajectory: trajectory.metrics,
      view,
      totalMs: performance.now() - tStart,
      heapMB: memAfter != null ? { before: +(memBefore / 1048576).toFixed(2), after: +(memAfter / 1048576).toFixed(2) } : null,
    };
  } finally {
    probe.dispose();
  }
}

export function poseActiveScene(poseName, inspect = false) {
  if (!activeSession) throw new Error('No active scene');
  const pose = activeSession.poses[poseName];
  if (!pose) throw new Error('Unknown pose ' + poseName);
  activeSession.render(pose.eye, inspect, 500);
  activeSession.render(pose.eye, inspect, 0);
}

export function closeActiveScene() {
  activeSession?.close();
  activeSession = null;
}

export async function prairieFurrows() {
  const page = openDesktopScene('columns');
  const { poses } = desktopTrajectory();
  const samples = [];
  try {
    await page.ready();
    const land = page.captured.scene.getObjectByName('Prairie and wagon road');
    const distant = { ...desktopConfig, eyeZ: 1000 };
    for (const [name, inspect, reference] of [['upperLeft', false, true], ['midLeftDown', false, true],
      ['upperLeft', false], ['midLeftDown', false], ['neutral', true], ['near', true]]) {
      const { eye } = poses[name];
      const config = reference ? distant : desktopConfig;
      page.render(eye, inspect, 500, config);
      page.render(eye, inspect, 0, config);
      const { w, h, luma } = readFrame(page.gl);
      const camera = page.captured.passes[0].camera;
      const point = new THREE.Vector3();
      const plots = reference ? [[-19, -153], [0, -148]] : [[-19, -80], [0, -75]];
      for (const [left, back] of inspect ? [[65, -76]] : plots) {
        const correlations = [6, 7, 8, 9, 10].map(lag => ({ lag, product: 0, energy: 0 }));
        const contrast = [];
        for (let z = back; z < back + 16; z += .5) {
          const line = [];
          for (let x = left; x < left + 11; x += .125) {
            const site = land.localToWorld(point.set(x, groundHeight(x, z), z));
            const pixel = projectToPixel(site, camera, w, h);
            const u = Math.round(pixel.x), v = Math.round(pixel.y);
            if (u < 0 || u >= w || v < 0 || v >= h) throw new Error('Prairie slope outside ' + [name, left, back, u, v].join(' '));
            line.push(luma[v * w + u]);
          }
          const detail = line.slice(2, -2).map((v, i) => v - .5 * (line[i] + line[i + 4]));
          contrast.push(...detail.map(Math.abs));
          for (const band of correlations) {
            const { lag } = band;
            for (let i = lag; i < detail.length - lag; i++) {
              const a = detail[i - lag], b = detail[i], c = detail[i + lag];
              band.product += a * b + b * c + c * a;
              band.energy += a * a + b * b + c * c;
            }
          }
        }
        samples.push({ name, left, back, inspect, contrast: median(contrast),
          repetition: Math.max(...correlations.map(band => band.product / band.energy)) });
      }
    }
    return samples;
  } finally {
    page.close();
  }
}

export async function crossingGallery() {
  const page = openDesktopScene('skyline');
  const { poses } = desktopTrajectory();
  const samples = [];
  try {
    await page.ready();
    const hall = page.captured.scene.getObjectByName('West Hall platforms');
    for (const name of ['neutral', 'near']) {
      const { eye } = poses[name];
      page.render(eye, true, 500);
      page.render(eye, true);
      const { w, h, luma } = readFrame(page.gl);
      const camera = page.captured.passes[0].camera;
      const sample = (x, y, z) => {
        const point = projectToPixel(hall.localToWorld(new THREE.Vector3(x, y, z)), camera, w, h);
        const u = Math.round(point.x), v = Math.round(point.y);
        if (u < 0 || u >= w || v < 0 || v >= h) throw new Error('Gallery outside ' + name);
        return luma[v * w + u];
      };
      const spread = values => quantile(values, .9) - quantile(values, .1);
      const panes = [], roof = [], copper = [];
      for (let bay = 0; bay < 5; bay++) {
        const center = -48.06 + (bay + .5) * 12.05 / 11;
        const interior = [];
        for (let j = 0; j < 24; j++) {
          interior.push(sample(center, 6.15 + j * .04, 33.99));
          const slope = j / 23;
          roof.push(sample(center, 8.49 - .31 * slope, 32.57 + 1.42 * .78 * slope));
        }
        panes.push(spread(interior));
      }
      for (let j = 0; j < 30; j++) {
        const rise = .05 + j * .024;
        const span = .74 * (1 - rise);
        for (const u of [-.6, -.3, 0, .3, .6]) {
          copper.push(sample(-49.67 + 1.61 * span * u, 8.8 + 1.58 * (1.61 + rise * 1.03), 32.57 + 1.58 * span));
        }
      }
      samples.push({ name, panes, copper: spread(copper), roof: spread(roof), roofMedian: median(roof) });
    }
    return samples;
  } finally {
    page.close();
  }
}

export async function westHallPavement() {
  const page = openDesktopScene('skyline');
  const { poses } = desktopTrajectory();
  try {
    await page.ready();
    const garden = page.captured.scene.getObjectByName('Rain garden');
    const map = garden.material.uniforms.shelter.value;
    const { data } = map.image;
    const original = data.slice();
    const results = [];
    for (const name of ['upperLeft', 'lowerLeft', 'upperLeftReturn', 'near', 'far']) {
      const { eye } = poses[name];
      page.render(eye, true, 500);
      const draw = (channel, level = 0) => {
        data.set(original);
        if (channel !== null) {
          for (let i = channel; i < data.length; i += 4) data[i] = level;
        }
        map.needsUpdate = true;
        page.render(eye, true);
        return readFrame(page.gl);
      };
      const regular = draw(null);
      const noCast = draw(1);
      const allCast = draw(1, 255);
      const noContact = draw(2);
      const restored = draw(null);
      const { w, h } = regular;
      const camera = page.captured.passes[0].camera;
      const darkened = (from, to) => i => from.luma[i] - to.luma[i] > 2;
      function pixels(z, left = -74.5, right = -65) {
        const found = new Set();
        for (let x = left; x <= right; x += .025) {
          const site = garden.localToWorld(new THREE.Vector3(x, 0, z));
          const point = projectToPixel(site, camera, w, h);
          const u = Math.round(point.x), v = Math.round(point.y);
          if (u >= 0 && u < w && v >= 0 && v < h) found.add(v * w + u);
        }
        return [...found];
      }
      function response(control, z) {
        const sampled = pixels(z);
        return { sampled: sampled.length, darker: sampled.filter(darkened(control, regular)).length };
      }
      const shade = Object.fromEntries(Object.entries({ curb: 14.04, paving: 14.6, edge: 16.6, margin: 17 }).map(([line, z]) => {
        const exposed = pixels(z, -73.5, -41.5).filter(darkened(noCast, allCast));
        return [line, { exposed: exposed.length, darker: exposed.filter(darkened(noCast, regular)).length }];
      }));
      results.push({
        name, shade, feet: response(noContact, 16.4), open: response(noCast, 20),
        restored: diffFrames(regular, restored).maxDiff,
      });
    }
    return results;
  } finally {
    page.close();
  }
}

export async function chaletIce() {
  const page = openDesktopScene('ribbon');
  const { poses } = desktopTrajectory();
  const samples = [];
  try {
    await page.ready();
    for (const name of ['near', 'far', 'upperLeft']) {
      const { eye } = poses[name];
      page.render(eye, true, 500);
      page.render(eye, true);
      const { w, h, luma } = readFrame(page.gl);
      const peaks = [], tones = [];
      let repeated = 0;
      for (let x = 134; x <= 246; x += 2) {
        const column = [];
        for (let y = 155; y <= 300; y++) {
          const at = Math.floor(y * h / VIEW_H) * w + Math.floor(x * w / VIEW_W);
          column.push(median(luma.subarray(at - 3, at + 4)));
        }
        tones.push(...column);
        const prominence = column.slice(10, -10).map((v, i) => v - (column[i] + column[i + 20]) / 2);
        const high = Math.max(...prominence);
        peaks.push(high);
        const row = prominence.indexOf(high);
        if (prominence.some((v, i) => Math.abs(i - row) > 24 && v > 20)) repeated++;
      }
      samples.push({ name, repeated: repeated / peaks.length, highlight: quantile(peaks, .75),
        contrast: quantile(tones, .9) - quantile(tones, .1) });
    }
    return samples;
  } finally {
    page.close();
  }
}
