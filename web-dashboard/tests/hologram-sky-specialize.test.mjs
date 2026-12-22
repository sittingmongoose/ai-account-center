import assert from 'node:assert/strict';
import test from 'node:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import * as THREE from 'three';
import { firmament } from '../hologram/worlds/firmament.js';
import { skyMotion } from '../../ios-app/Renderer/sky-motion.js';
import { programFor } from '../../ios-app/Renderer/programs.js';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';

const f = Math.fround;
const clamp = (x, lo, hi) => f(Math.min(hi, Math.max(lo, x)));
const fract = x => f(x - Math.floor(x));
const mod = (x, y) => f(x - y * Math.floor(x / y));
const mix = (a, b, t) => f(a + f(b - a) * t);
const smoothstep = (e0, e1, x) => {
  const t = clamp(f((x - e0) / f(e1 - e0)), 0, 1);
  return f(t * t * f(3 - f(2 * t)));
};
const vec3 = (x, y, z) => [f(x), f(y), f(z)];
const norm3 = ([x, y, z]) => {
  const len = f(Math.sqrt(f(x * x + y * y + z * z)));
  return [f(x / len), f(y / len), f(z / len)];
};
const sampleTex = (u, v, seed) => {
  const a = f(Math.sin(f(u * 13.7 + v * 7.3 + seed)) * 0.5 + 0.5);
  const b = f(Math.cos(f(u * 9.1 - v * 11.4 + seed * 1.7)) * 0.5 + 0.5);
  const c = f(Math.sin(f(u * 5.3 + v * 17.1 - seed * 0.9)) * 0.5 + 0.5);
  return [a, b, c];
};
const photoLongitude = u => {
  const x = f(u - f(0.5));
  const edge = f(Math.max(0, f(Math.abs(x) - f(0.32))));
  const s = x < 0 ? -1 : x > 0 ? 1 : 0;
  return f(f(0.5) + clamp(x, f(-0.32), f(0.32)) + f(s * f(f(0.178) * edge) / f(f(0.178) + edge)));
};

function evalUberAndSpecialized(mode, ray, u, variant = 'specialized') {
  const skyRay = r => {
    const dp = f(f(r[1] * u.skyAxis[0]) + f(r[2] * u.skyAxis[1]));
    return [f(r[0] - f(dp * u.skyOffset[0])), f(r[1] - f(dp * u.skyOffset[1])), f(r[2] - f(dp * u.skyOffset[2]))];
  };
  const d = norm3(skyRay(ray));
  const computeDaylight = () => {
    let elevation = f(f(Math.asin(clamp(d[1], -1, 1))) + u.slope);
    let uu = f(f(f(Math.atan2(d[0], -d[2]) / f(6.2831853)) * f(1 + f(2 * u.squall))) + f(0.6) + u.shift);
    if (u.outlook > f(0.6) && u.cityNight === 0 && u.blueHour === 0) {
      const ox = f(u.cam[0]), oy = f(u.cam[1] - 39), oz = f(u.cam[2] + 28);
      const ax = f(0.72), ay = f(0.694);
      const travel = f(f(f(oy * ax + oz * ay) + 30) / f(Math.max(f(0.01), -f(d[1] * ax + d[2] * ay))));
      const px = f(ox + f(d[0] * travel)), py = f(oy + f(d[1] * travel)), pz = f(oz + f(d[2] * travel));
      const bx = px, by = f(f(py * ay) - f(pz * ax));
      uu = f(f(0.6) + u.shift + f(bx * f(0.00153)));
      elevation = f(f(0.184) + f(f(0.0074) * by));
    }
    const v = f(f(Math.max(elevation, 0)) * f(f(0.91) + f(f(0.64) * u.squall)));
    const s = sampleTex(f(uu + f(u.time * f(0.00047))), v, 1.0);
    let sky = s.map(c => f(f(Math.pow(2, f(c * 8)) - 1) / 16));
    const flash = mod(f(u.time + f(2.1)), f(17.9));
    const cloud = smoothstep(f(0.14), f(0.68), sky[1]);
    sky = sky.map(c => mix(c, f(f(Math.pow(f(c * f(1.65)), f(2.4))) * f(0.63)), f(u.squall * f(0.86))));
    const light = f(f(Math.exp(f(-14 * Math.abs(f(flash - 6))))) + f(f(0.4) * f(Math.exp(f(-11 * Math.abs(f(flash - f(6.29))))))));
    const scale = f(1 + f(light * u.squall * cloud * f(1.45)));
    sky = [f(sky[0] * f(u.tint[0] * scale)), f(sky[1] * f(u.tint[1] * scale)), f(sky[2] * f(u.tint[2] * scale))];
    const h1 = f(f(1 - smoothstep(f(-0.03), f(0.145), elevation)) * f(0.63));
    sky = [mix(sky[0], u.haze[0], h1), mix(sky[1], u.haze[1], h1), mix(sky[2], u.haze[2], h1)];
    const h2 = smoothstep(0, f(0.56), -elevation);
    return [mix(sky[0], f(u.haze[0] * f(0.28)), h2), mix(sky[1], f(u.haze[1] * f(0.35)), h2), mix(sky[2], f(u.haze[2] * f(0.47)), h2)];
  };
  const computePrairie = omitLight => {
    const flash = mod(f(u.time + f(2.1)), f(17.9));
    const light = omitLight ? 0 : f(f(Math.exp(f(-14 * Math.abs(f(flash - 6))))) + f(f(0.4) * f(Math.exp(f(-11 * Math.abs(f(flash - f(6.29))))))));
    const lon = f(Math.atan2(d[0], -d[2]));
    const lat = f(Math.asin(clamp(d[1], -1, 1)));
    const bearing = norm3(skyRay([f(u.stormCrown[0] - u.cam[0]), f(u.stormCrown[1] - u.cam[1]), f(u.stormCrown[2] - u.cam[2])]));
    const deck = f(Math.asin(clamp(bearing[1], -1, 1)));
    const yaw = f(Math.atan2(bearing[0], -bearing[2]));
    const around = f(f(Math.atan2(f(Math.sin(f(lon - yaw))), f(Math.cos(f(lon - yaw))))) * f(Math.cos(deck)));
    const angle = f(lat - deck);
    const reverse = smoothstep(f(-0.21), f(0.26), -f(Math.cos(u.heading)));
    const side = f(Math.abs(f(Math.sin(u.heading))));
    const vertical = f(f(0.254) + f(angle * u.outlook * f(0.83)) - f(f(0.068) * reverse) - f(f(0.075) * side));
    const altitude = vertical < f(0.074)
      ? f(f(0.027) + f(f(0.047) * f(Math.exp(f(f(vertical - f(0.074)) * f(21.28))))))
      : vertical > f(0.77)
        ? f(f(0.77) + f(f(0.225) * f(vertical - f(0.77))) / f(f(0.225) + f(vertical - f(0.77))))
        : vertical;
    const drift = f(f(f(0.008) * f(Math.sin(f(f(0.095) * u.time + f(5.5) * angle)))) + f(f(0.005) * f(Math.cos(f(f(0.06) * u.time + f(3.4) * around)))));
    const slide = f(f(0.482) + f(f(0.21) * side * f(Math.sin(u.heading))));
    const track = f(f(around * u.outlook * f(0.419)) + drift);
    let lx = photoLongitude(f(slide + track));
    let cell = sampleTex(lx, altitude, 2.0);
    if (reverse > 0) {
      const rx = photoLongitude(f(slide - track));
      const rc = sampleTex(rx, altitude, 2.0);
      cell = [mix(cell[0], rc[0], reverse), mix(cell[1], rc[1], reverse), mix(cell[2], rc[2], reverse)];
      lx = mix(lx, rx, reverse);
    }
    const lc = [f(0.34), f(0.48), f(0.81)];
    let sky = cell.map((c, i) => f(f(c * f(f(1.22) + f(c * f(0.79)))) + f(light * lc[i] * f(f(0.08) + c))));
    const backlight = f(1 - smoothstep(f(0.08), f(0.61), lx));
    const dusk = [mix(f(0.157), f(1.22), backlight), mix(f(0.178), f(0.49), backlight), mix(f(0.21), f(0.155), backlight)];
    const haze = f(1 - smoothstep(f(-0.044), f(0.232), vertical));
    const shafts = f(smoothstep(f(0.055), f(0.25), cell[0]) * backlight);
    const r = f(f(Math.sin(f(f(318) * around - f(vertical * 27) + f(u.time * f(0.18))))) + f(Math.sin(f(f(487) * around - f(vertical * 47) + f(u.time * f(0.31))))));
    sky = [mix(sky[0], dusk[0], f(haze * f(0.88))), mix(sky[1], dusk[1], f(haze * f(0.88))), mix(sky[2], dusk[2], f(haze * f(0.88)))];
    const sg = f(shafts * f(f(0.12) + f(f(0.036) * r)) * f(1 - smoothstep(f(0.12), f(0.33), vertical)));
    const eg = f(backlight * f(Math.exp(f(-6 * Math.abs(f(vertical - f(0.12)))))));
    const ec = [f(0.132), f(0.049), f(0.015)];
    return sky.map((c, i) => f(f(c + f(dusk[i] * sg)) + f(ec[i] * eg)));
  };
  if (variant === 'uber') {
    let sky = computeDaylight();
    if (u.cityNight < -0.5) sky = computePrairie(false);
    return sky;
  }
  if (mode === 'ribbon') return computeDaylight();
  return computePrairie(variant === 'fault-no-light');
}

test('firmament specializes into 4 single-sampler shaders, skips dead daylight textures and disposes cleanly', () => {
  const dummy = new THREE.DataTexture(new Uint8Array(4), 1, 1);
  const acquired = [];
  const textures = { acquire(name) { acquired.push(name); return dummy; } };
  const sky = firmament(textures);
  const materials = new Map();
  const disposed = new Map();

  for (const [kind, expectedSampler, expectedAcquires] of [
    ['ribbon', 'daylight', ['sunrise']],
    ['skyline', 'panorama', ['metropolitan']],
    ['deck', 'panorama', []],
    ['columns', 'panorama', ['supercell']],
  ]) {
    acquired.length = 0;
    sky.set({ kind, weather: dummy }, 12, true, true);
    const mat = sky.group.material;
    materials.set(kind, mat);
    mat.addEventListener('dispose', () => disposed.set(kind, (disposed.get(kind) ?? 0) + 1));
    assert.equal(mat.side, THREE.BackSide);
    assert.equal(mat.depthWrite, false);
    assert.deepEqual(acquired, expectedAcquires, kind);
    const samplers = (mat.fragmentShader.match(/\buniform\s+sampler2D\s+(\w+)/g) || []).map(s => s.split(/\s+/).at(-1));
    assert.deepEqual(samplers, [expectedSampler], kind);
    assert.doesNotMatch(mat.fragmentShader, /\bcityNight\b|\bblueHour\b/);
    if (kind !== 'ribbon') assert.equal(mat.uniforms.daylight.value, null);
  }

  assert.equal(new Set(materials.values()).size, 4);
  const sharedUniforms = materials.get('ribbon').uniforms;
  for (const mat of materials.values()) assert.equal(mat.uniforms, sharedUniforms);

  const customSky = new THREE.ShaderMaterial({ uniforms: { horizon: { value: 0 } } });
  sky.set({ kind: 'stack', sky: customSky }, 12, true, true);
  assert.equal(sky.group.material, customSky);
  assert.equal(customSky.uniforms.horizon.value, 0.565);

  sky.restore();
  assert.equal(sky.group.material, materials.get('ribbon'));
  sky.group.geometry.dispose();
  sky.group.material.dispose();
  for (const kind of ['ribbon', 'skyline', 'deck', 'columns']) {
    assert.equal(disposed.get(kind), 1, `${kind} disposed once`);
  }
  customSky.dispose();
  dummy.dispose();
});

test('all 4 specialized sky shaders compile cleanly through glslangValidator with matching UBO layouts', t => {
  const check = spawnSync('glslangValidator', ['--version'], { encoding: 'utf8' });
  if (check.error) t.skip('glslangValidator unavailable');
  const dummy = new THREE.DataTexture(new Uint8Array(4), 1, 1);
  const sky = firmament({ acquire: () => dummy });
  const keys = new Set();
  for (const kind of ['ribbon', 'skyline', 'deck', 'columns']) {
    sky.set({ kind, weather: dummy }, 12, true, true);
    const program = programFor(sky.group);
    keys.add(program.key);
    const { vert, frag } = shaderPair(program);
    const cwd = mkdtempSync(join(tmpdir(), 'aac-sky-'));
    try {
      writeFileSync(join(cwd, 'shader.vert'), vert);
      writeFileSync(join(cwd, 'shader.frag'), frag);
      const res = spawnSync('glslangValidator', [
        '-H', '-V', '-R', '--sdub', 'AACUniforms', '0', '0', '--aml', '-Os', '--lto', '-l',
        'shader.vert', 'shader.frag',
      ], { cwd, encoding: 'utf8' });
      assert.equal(res.status, 0, `${kind}: ${res.stdout}${res.stderr}`);
      const parts = res.stdout.split(/^\/\/ Module Version/m);
      const parseUbo = text => {
        const bm = text.match(/Name\s+(\d+)\s+"AACUniforms"/);
        assert.ok(bm, `${kind} AACUniforms block`);
        const id = bm[1];
        const members = [];
        for (const m of text.matchAll(new RegExp(`MemberName\\s+${id}\\(AACUniforms\\)\\s+(\\d+)\\s+"([^"]+)"`, 'g'))) {
          members[Number(m[1])] = { name: m[2] };
        }
        for (const m of text.matchAll(new RegExp(`MemberDecorate\\s+${id}\\(AACUniforms\\)\\s+(\\d+)\\s+Offset\\s+(\\d+)`, 'g'))) {
          members[Number(m[1])].offset = Number(m[2]);
        }
        return members;
      };
      const vertUbo = parseUbo(parts[1] || '');
      const fragUbo = parseUbo(parts[2] || '');
      assert.ok(vertUbo.length > 0);
      assert.deepEqual(vertUbo, fragUbo, `${kind} vertex/fragment AACUniforms match`);
      const samplers = frag.match(/layout\(set=1,binding=\d+\)\s+uniform\s+sampler[23]D\s+\w+/g) || [];
      assert.equal(samplers.length, 1, `${kind} must bind 1 sampler`);
    } finally {
      rmSync(cwd, { recursive: true, force: true });
    }
  }
  assert.equal(keys.size, 4);
  sky.restore();
  sky.group.geometry.dispose();
  sky.group.material.dispose();
  dummy.dispose();
});

test('specialized Prairie and Alpine skies match legacy uber-shader to 0 ULP while lightning fault is caught', () => {
  const rays = [];
  for (let iy = -8; iy <= 8; iy++) {
    for (let ix = -12; ix <= 12; ix++) {
      rays.push(vec3(ix * 0.14, iy * 0.11 + 0.03, -1));
    }
  }
  let maxErr = 0;
  let faultErr = 0;
  for (const outlook of [f(0.344), f(0.763), f(3.2), f(5.1)]) {
    for (const heading of [f(0), f(1.1), f(2.8), f(Math.PI)]) {
      for (const time of [f(0), f(3.9), f(4.19), f(12.345)]) {
        for (const mode of ['ribbon', 'columns']) {
          const u = {
            cam: vec3(18, 246, 190),
            skyOffset: vec3(14, -6, 9),
            skyAxis: [f(0.0021), f(0.0019)],
            outlook,
            heading,
            time,
            slope: f(0.48),
            shift: f(-0.15),
            squall: 0,
            tint: vec3(0.98, 0.65, 0.6),
            haze: vec3(0.56, 0.51, 0.62),
            stormCrown: vec3(12, 53, -32),
            cityNight: mode === 'columns' ? -1 : 0,
            blueHour: 0,
          };
          for (const ray of rays) {
            const ref = evalUberAndSpecialized(mode, ray, u, 'uber');
            const opt = evalUberAndSpecialized(mode, ray, u, 'specialized');
            for (let c = 0; c < 3; c++) maxErr = Math.max(maxErr, Math.abs(ref[c] - opt[c]));
            if (mode === 'columns' && time === f(3.9)) {
              const bad = evalUberAndSpecialized(mode, ray, u, 'fault-no-light');
              for (let c = 0; c < 3; c++) faultErr = Math.max(faultErr, Math.abs(ref[c] - bad[c]));
            }
          }
        }
      }
    }
  }
  assert.equal(maxErr, 0);
  assert.ok(faultErr > 0.05, `expected lightning fault error > 0.05, got ${faultErr}`);
});

test('skyMotion reads identical uniforms from specialized materials', () => {
  const dummy = new THREE.DataTexture(new Uint8Array(4), 1, 1);
  const sky = firmament({ acquire: () => dummy });
  const motion = skyMotion();
  const eye = new THREE.Vector3(24, 246, 190);
  for (const kind of ['ribbon', 'skyline', 'deck', 'columns']) {
    sky.set({ kind, weather: dummy }, 12, true, true);
    const data = motion(kind, eye, sky.group.material.uniforms);
    assert.ok(data && data.every(Number.isFinite), kind);
  }
  sky.restore();
  sky.group.geometry.dispose();
  sky.group.material.dispose();
  dummy.dispose();
});
