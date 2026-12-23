import assert from 'node:assert/strict';
import test from 'node:test';
import { squallField } from '../hologram/worlds/squall-field.js';
import { squallVolume } from '../hologram/worlds/squall-volume.js';

function frameAngles(update, profile, seconds) {
  update(seconds);
  const data = profile.image.data, angles = [];
  for (let i = 0; i < data.length / 4; i++) angles.push(Math.atan2(data[i*4+3]/127.5-1, data[i*4+2]/127.5-1));
  return angles;
}

const wrap = a => Math.atan2(Math.sin(a), Math.cos(a));

function profileRates() {
  const { profile, update, field, shadow } = squallField();
  const levels = profile.image.width, from = Math.round(55/82*(levels-1)), to = Math.round(80/82*(levels-1));
  let pitch = 0, spin = 0, samples = 0;
  for (let k = 0; k < 37; k++) {
    const seconds = 3.1+k*(2*Math.PI/.34)/37;
    const now = frameAngles(update, profile, seconds), later = frameAngles(update, profile, seconds+.1);
    let turn = 0;
    for (let i = from; i < to; i++) turn += wrap(now[i+1]-now[i]);
    pitch += turn/((to-from)*82/(levels-1));
    for (let i = from; i <= to; i++) spin += wrap(later[i]-now[i])/.1;
    samples++;
  }
  field.dispose(); shadow.dispose(); profile.dispose();
  return { pitch: pitch/samples, spin: spin/samples/(to-from+1) };
}

test('the funnel turns about its axis at the established rate while its texture frame stays nearly upright', () => {
  const { pitch, spin } = profileRates();
  assert.ok(Math.abs(spin+.62) < .02, `spin ${spin}`);
  const { material, geometry } = squallVolume({});
  const shaderPitch = Number(material.fragmentShader.match(/float twistA = ([\d.]+)\*py\*\(1\.-\.38\*h\)-\.415\*seconds;/)[1]);
  assert.ok(pitch > 0 && pitch+shaderPitch < .1, `texture frame twists ${pitch+shaderPitch} rad per unit height`);
  geometry.dispose();
  material.dispose();
});

test('Prairie volume features are prefiltered by the march footprint and keep their density when resolved', () => {
  const { material, geometry } = squallVolume({});
  const source = material.fragmentShader;
  assert.match(source, /float reach = sw\*across\*invWidth;/);
  assert.match(source, /float angularStep = reach\/max\(\.6,rM\);/);
  const band = [...source.matchAll(/edge(\d) = max\(([\d.]+),([\d.]+)\+\.5\*reach\)/g)];
  assert.equal(band.length, 2);
  for (const [, index, rest, inner] of band) {
    const gain = Number(source.match(new RegExp(`\\(([\\d.]+)/\\(${inner.replace('.','\\.')}\\+edge${index}\\)\\)`))[1]);
    assert.ok(Math.abs(gain-(Number(inner)+Number(rest))) < 1e-9, `band ${index} gain ${gain} at rest edge ${rest}`);
  }
  assert.match(source, /float soft = max\(0\.,reach-\.68\)\*\.5;/);
  assert.match(source, /smoothstep\(\.35-soft,1\.03\+soft,coreEdge\)/);
  assert.match(source, /fluteDepth = \.20\/\(1\.\+2\.7\*angularStep\*angularStep\)/);
  assert.match(source, /strands\.x\/\(1\.\+10\.8\*angularStep\*angularStep\)/);
  geometry.dispose();
  material.dispose();
});

test('Prairie relief lobes turn with the funnel body and tilt the sunlit surface by their own slope', () => {
  const { material, geometry } = squallVolume({});
  const source = material.fragmentShader;
  assert.match(source, /float spinA = -\.62\*seconds;/);
  assert.match(source, /lobeU = windM\(offset\*invR,wind\(extraRot,spin\)\);/);
  assert.match(source, /relief = \(\.14\*lobeU\.y\+fluteDepth\*flute\.x\)\*keep;/);
  assert.match(source, /reliefSlope = \(\.14\*lobeU\.x-3\.\*fluteDepth\*flute\.y\)\*keep;/);
  assert.match(source, /coreEdge = rM-\.11\*rib-relief-\.87\*turb;/);
  assert.match(source, /lit = \(facing-tilt\*tangentSun\)\*inversesqrt\(1\.\+tilt\*tilt\);/);
  assert.match(source, /\.01\+\.66\*lit\+/);
  assert.equal(source.match(/textureLod\(/g).length, 4);
  geometry.dispose();
  material.dispose();
});
