import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { caldera } from '../hologram/worlds/caldera.js';
import { program } from './glsl-float.mjs';

const f = Math.fround;
const metalSamples4x = [[.375, .125], [.875, .375], [.125, .625], [.625, .875]];
const pixelCenter = [.5, .5];
const mirrorTexelUnits = .37;
const channelTexelWidths = [1 / 7, 1 / 60, 1 / 200];
const sampleTurns = [-60, -30, 0, 30, 60].map(degrees => degrees * Math.PI / 180);

function cove(t) {
  const root = new THREE.Group(), frames = [];
  const items = [30, 1, 9, 60].map((value, i) => ({ id: String(i), value, state: 'measured', text: String(value) }));
  const kit = {
    root, phase: { enabled: true }, selected: '0', exhibit: { items, max: 100 }, style: 'cinematic',
    color: (_, i) => i % 2 ? '#ef9943' : '#5031ef',
    release: fn => t.after(fn), prepareView() {},
    animate: fn => frames.push(fn), tick() {}, pick() {},
    label(text, w, h) {
      const mesh = new THREE.Mesh(new THREE.PlaneGeometry(w, h));
      mesh.name = text;
      return mesh;
    },
  };
  caldera(kit);
  frames.forEach(fn => fn(1));
  const rock = root.getObjectByName('Caldera');
  const shader = rock.material.fragmentShader;
  const statement = name => {
    const found = new RegExp(`float ${name}=[^;]+;`).exec(shader);
    assert.ok(found, `the opal fragment declares ${name}`);
    return found[0];
  };
  const seamDefinition = /float r=[^;]+;[^]*?float seam=[^;]+;/.exec(shader);
  assert.ok(seamDefinition, 'the opal fragment defines r and then seam');
  const lip = statement('lip');
  const widthOf = /fwidth\((\w+)\)/.exec(lip);
  assert.ok(widthOf, `the lip smooths over a derivative: ${lip}`);
  const glsl = program([`vec4 shade(vec3 p,vec4 stone,vec3 bounds,float crown){
    ${seamDefinition[0]} ${statement('ridge')} ${statement('corner')}
    return vec4(r,ridge,seam,corner);
  }
  vec3 lipInputs(vec3 p,vec3 bounds){
    ${seamDefinition[0]} ${statement('separator')}
    return vec3(${widthOf[1]},seam,separator);
  }
  float lipWith(float seam,float separator,float width){
    ${lip.replace(widthOf[0], 'width')}
    return lip;
  }`]);
  const shade = (p, stone, bounds) => {
    const [r, ridge, seam, corner] = glsl.call('shade', [p.map(f), stone.map(f), bounds.map(f), 1]);
    return { r, ridge, seam, corner };
  };
  const lipInputs = (p, bounds) => {
    const [smoothed, seam, separator] = glsl.call('lipInputs', [p.map(f), bounds.map(f)]);
    return { smoothed, seam, separator };
  };
  const lipWith = (seam, separator, width) => glsl.call('lipWith', [seam, separator, f(width)]);
  const { position, surface, edges } = rock.geometry.attributes;
  const vertex = i => ({
    p: [position.getX(i), position.getY(i), position.getZ(i)],
    stone: [surface.getX(i), surface.getY(i), surface.getZ(i), surface.getW(i)],
    bounds: [edges.getX(i), edges.getY(i), edges.getZ(i)],
  });
  const crownTop = Math.max(...position.array.filter((_, i) => i % 3 === 1));
  const index = rock.geometry.index.array;
  const channels = [];
  for (let i = 0; i < index.length; i += 3) {
    const corners = [index[i], index[i + 1], index[i + 2]].map(vertex);
    if (corners.some(c => c.p[1] !== crownTop)) continue;
    const seamDistances = corners.map(c => Math.min(c.bounds[0], c.bounds[1]));
    if (Math.min(...seamDistances) !== 0 || Math.max(...seamDistances) === 0 || Math.max(...seamDistances) > .0041) continue;
    channels.push(corners);
  }
  return { shade, lipInputs, lipWith, vertices: Array.from({ length: position.count }, (_, i) => vertex(i)), channels };
}

const sub = (a, b) => a.map((v, i) => v - b[i]);
const dot2 = (a, b) => a[0] * b[0] + a[1] * b[1];
const plane = p => [p[0], p[2]];

function barycentric(q, [a, b, c]) {
  const v0 = sub(b, a), v1 = sub(c, a), v2 = sub(q, a);
  const d00 = dot2(v0, v0), d01 = dot2(v0, v1), d11 = dot2(v1, v1), d20 = dot2(v2, v0), d21 = dot2(v2, v1);
  const det = d00 * d11 - d01 * d01;
  const v = (d11 * d20 - d01 * d21) / det, w = (d00 * d21 - d01 * d20) / det;
  return [1 - v - w, v, w];
}

const blend = (weights, values) => values[0].map((_, k) => f(weights.reduce((sum, w, i) => sum + w * values[i][k], 0)));

function seamFrame(corners) {
  const seamCorner = corners.find(c => Math.min(c.bounds[0], c.bounds[1]) === 0);
  const channelCorner = corners.find(c => Math.min(c.bounds[0], c.bounds[1]) > 0);
  const angle = p => Math.atan2(p[0], -p[2]);
  const seamAngle = angle(seamCorner.p);
  const intoFace = Math.sign(angle(channelCorner.p) - seamAngle);
  return {
    channelUnits: Math.abs(angle(channelCorner.p) - seamAngle) * Math.hypot(seamCorner.p[0], seamCorner.p[2]),
    outward: [Math.sin(seamAngle), -Math.cos(seamAngle)],
    along: [Math.cos(seamAngle) * intoFace, Math.sin(seamAngle) * intoFace],
  };
}

function quadsReachingPastTheSeam(corners) {
  const { channelUnits, outward, along } = seamFrame(corners);
  const quads = [];
  for (const texels of channelTexelWidths) {
    for (const turn of sampleTurns) {
      const pixel = (dx, dy) => {
        const s = dx * Math.cos(turn) - dy * Math.sin(turn), t = dx * Math.sin(turn) + dy * Math.cos(turn);
        return [along[0] * s * channelUnits / texels + outward[0] * t * mirrorTexelUnits, along[1] * s * channelUnits / texels + outward[1] * t * mirrorTexelUnits];
      };
      for (const weights of [[1 / 3, 1 / 3, 1 / 3], [.6, .2, .2], [.2, .6, .2], [.2, .2, .6]]) {
        const covered = [0, 2].map(k => weights.reduce((sum, w, i) => sum + w * corners[i].p[k], 0));
        const lane = ([dx, dy]) => {
          const offset = pixel(dx, dy);
          const q = [covered[0] + offset[0], covered[1] + offset[1]];
          const at = barycentric(q, corners.map(c => plane(c.p)));
          return { p: blend(at, corners.map(c => c.p)), bounds: blend(at, corners.map(c => c.bounds)) };
        };
        const [here, across, below] = [[0, 0], [-1, 0], [0, 1]].map(lane);
        if (Math.min(across.bounds[0], across.bounds[1]) >= 0) continue;
        quads.push({ texels, turn, here, across, below });
      }
    }
  }
  return quads;
}

function centersPastTheSeam(corners) {
  const seamCorner = corners.find(c => Math.min(c.bounds[0], c.bounds[1]) === 0);
  const channelCorner = corners.find(c => Math.min(c.bounds[0], c.bounds[1]) > 0);
  const angle = p => Math.atan2(p[0], -p[2]);
  const radius = p => Math.hypot(p[0], p[2]);
  const seamAngle = angle(seamCorner.p);
  const intoFace = Math.sign(angle(channelCorner.p) - seamAngle);
  const channelUnits = Math.abs(angle(channelCorner.p) - seamAngle) * radius(seamCorner.p);
  const centroid = [0, 1, 2].map(k => (corners[0].p[k] + corners[1].p[k] + corners[2].p[k]) / 3);
  const outward = [Math.sin(seamAngle), -Math.cos(seamAngle)];
  const along = [Math.cos(seamAngle) * intoFace, Math.sin(seamAngle) * intoFace];
  const cases = [];
  for (const texels of channelTexelWidths) {
    for (const sample of metalSamples4x) {
      const toCenter = sub(pixelCenter, sample);
      const reach = Math.hypot(...toCenter);
      for (const turn of sampleTurns) {
        const across = -reach * Math.cos(turn) * channelUnits / texels;
        const radial = reach * Math.sin(turn) * mirrorTexelUnits;
        const q = [centroid[0] + outward[0] * radial + along[0] * across, centroid[2] + outward[1] * radial + along[1] * across];
        const weights = barycentric(q, corners.map(c => plane(c.p)));
        if (weights.every(w => w >= 0)) continue;
        cases.push({
          texels, sample, turn,
          p: blend(weights, corners.map(c => c.p)),
          stone: blend(weights, corners.map(c => c.stone)),
          bounds: blend(weights, corners.map(c => c.bounds)),
          seamEdge: seamCorner.bounds,
        });
      }
    }
  }
  return cases;
}

test('a 4x MSAA mirror pixel whose sample hits a seam triangle thinner than the pixel, with its centre past the seam, shows the seam edge and never more light than the face has', t => {
  const { shade, vertices, channels } = cove(t);
  assert.ok(channels.length >= 16, `${channels.length} crown-top channel triangles beside the seams`);
  const brightestOnFace = Math.max(...vertices.map(v => shade(v.p, v.stone, v.bounds).corner));
  assert.ok(brightestOnFace > .99 && brightestOnFace <= 1, `the crest corner peaks at its crown, ${brightestOnFace}`);
  const cases = channels.flatMap(centersPastTheSeam);
  assert.ok(cases.length >= 1000, `${cases.length} pixel centres past a seam`);
  let worst = { corner: -Infinity };
  for (const c of cases) {
    const shown = shade(c.p, c.stone, c.bounds);
    if (shown.corner > worst.corner) worst = { ...c, ...shown };
  }
  assert.ok(worst.corner <= brightestOnFace,
    `a sample inside a seam channel ${worst.texels.toFixed(4)} texels wide, with its pixel centre past the seam, reads bounds ${worst.bounds.slice(0, 2).map(v => v.toFixed(4)).join(',')}, seam ${worst.seam} and shows corner ${worst.corner}, ${(worst.corner / brightestOnFace).toPrecision(3)} times the brightest corner on the face (${brightestOnFace})`);
  for (const c of cases) {
    const shown = shade(c.p, c.stone, c.bounds);
    const edge = shade(c.p, c.stone, [c.seamEdge[0], c.seamEdge[1], c.bounds[2]]);
    assert.equal(shown.seam, edge.seam, `bounds ${c.bounds.slice(0, 2).join(',')} past the seam reads seam ${shown.seam}, the seam edge reads ${edge.seam}`);
    assert.equal(shown.corner, edge.corner, `bounds ${c.bounds.slice(0, 2).join(',')} past the seam shows corner ${shown.corner}, the seam edge shows ${edge.corner}`);
  }
});

test('on the face, where bounds are never negative, the corner is the glint exp(-18 ridge - 3.5 seam) of the seam distance r min(bounds.x, bounds.y), bit for bit', t => {
  const { shade, vertices, channels } = cove(t);
  const inside = channels.flatMap(corners => {
    const points = [];
    for (let i = 0; i <= 12; i++) for (let j = 0; i + j <= 12; j++) {
      const weights = [i / 12, j / 12, (12 - i - j) / 12];
      points.push({ p: blend(weights, corners.map(c => c.p)), stone: blend(weights, corners.map(c => c.stone)), bounds: blend(weights, corners.map(c => c.bounds)) });
    }
    return points;
  });
  const sweep = [];
  for (const width of [.0628319, .5654867, 9]) {
    for (const x of [0, 1e-30, 1e-7, 1e-4, 1e-3, .00251, .004, width / 2, width]) {
      for (const stoneX of [0, .02, .039, .05, .5, .956, 1]) sweep.push({ p: [0, 4.15, -13.2], stone: [stoneX, 1, 1, 0], bounds: [x, f(width - x), x] });
    }
  }
  const points = [...vertices, ...inside, ...sweep];
  assert.ok(points.length >= 5000, `${points.length} points on the face`);
  for (const { p, stone, bounds } of points) {
    assert.ok(bounds[0] >= 0 && bounds[1] >= 0, `bounds ${bounds} lie on the face`);
    const { r, ridge, seam, corner } = shade(p, stone, bounds);
    const distance = f(r * Math.min(f(bounds[0]), f(bounds[1])));
    const glint = f(Math.exp(f(f(-18 * ridge) - f(3.5 * distance))));
    assert.equal(seam, distance, `bounds ${bounds} at r ${r}: seam ${seam}, distance ${distance}`);
    assert.equal(corner, glint, `bounds ${bounds}, stone.x ${stone[0]}: corner ${corner}, glint ${glint}`);
  }
});

test('a pixel on the face whose 2x2 quad reaches past the seam keeps its lip: the lip smooths over the derivative of the seam distance r min(bounds.x, bounds.y), not of the clamped seam', t => {
  const { shade, lipInputs, lipWith, channels } = cove(t);
  const quads = channels.flatMap(quadsReachingPastTheSeam);
  assert.ok(quads.length >= 300, `${quads.length} quads with a lane past the seam`);
  let moved = 0;
  for (const q of quads) {
    const lanes = [q.here, q.across, q.below].map(lane => ({ ...lipInputs(lane.p, lane.bounds), r: shade(lane.p, [0, 1, 1, 0], lane.bounds).r, bounds: lane.bounds }));
    const distance = lane => f(lane.r * Math.min(f(lane.bounds[0]), f(lane.bounds[1])));
    const width = values => Math.abs(f(values[1] - values[0])) + Math.abs(f(values[2] - values[0]));
    const [here] = lanes;
    assert.ok(Math.min(here.bounds[0], here.bounds[1]) >= 0, `the covered lane lies on the face, bounds ${here.bounds}`);
    const shipped = lipWith(here.seam, here.separator, width(lanes.map(lane => lane.smoothed)));
    const expected = lipWith(here.seam, here.separator, width(lanes.map(distance)));
    const clamped = lipWith(here.seam, here.separator, width(lanes.map(lane => Math.max(0, distance(lane)))));
    if (clamped !== expected) moved++;
    assert.equal(shipped, expected, `a quad ${q.texels.toFixed(4)} texels across the channel, turned ${(q.turn * 180 / Math.PI).toFixed(0)} degrees, with a lane past the seam at bounds ${q.across.bounds.slice(0, 2).map(v => v.toFixed(4)).join(',')}: the covered pixel's lip is ${shipped}, on cand-6d's distance derivative it is ${expected}`);
  }
  assert.ok(moved >= 100, `${moved} of these quads would change their lip if the derivative saw the clamp`);
});
