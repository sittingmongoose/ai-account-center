import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import { archiveSeal, archiveStages, validateArchive } from '../../scripts/hologram/metal/archive.mjs';

const shipped = JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz', import.meta.url))));
const key = archiveStages(shipped.metal).find(({ stage, source }) => stage === 'f' && source.includes('discard_fragment();')).key;

function baked() {
  const archive = {
    digest: shipped.digest,
    layouts: { [key]: structuredClone(shipped.layouts[key]) },
    styles: structuredClone(shipped.styles.filter(style => style.key === key)),
    metal: archiveStages(shipped.metal).filter(stage => stage.key === key).map(({ source }) => source).join(''),
  };
  return { ...archive, seal: archiveSeal(archive) };
}

const rewrite = (archive, from, to) => {
  const metal = archive.metal.replace(from, to);
  assert.notEqual(metal, archive.metal);
  return { ...archive, metal };
};

const altered = {
  'one other number in a shader': archive => rewrite(archive, /\d\.\d+/, '9.0'),
  'a pixel that is no longer discarded': archive => rewrite(archive, 'discard_fragment();', ''),
  'a setting read from another place': archive => {
    const moved = structuredClone(archive);
    const last = moved.layouts[key].uniforms.at(-1);
    last.offset += last.type === 'float' || last.type === 'int' ? 4 : 16;
    moved.layouts[key].bytes += 16;
    return moved;
  },
  'other source programs': archive => ({ ...archive, digest: '0'.repeat(64) }),
  'no seal': ({ seal, ...archive }) => archive,
};

test('The build takes a shader archive exactly as it was baked, also after it was packed and read back', () => {
  assert.equal(validateArchive(baked()).length, 2);
  assert.equal(validateArchive(JSON.parse(JSON.stringify(baked()))).length, 2);
});

for (const [name, alter] of Object.entries(altered)) {
  test('The build refuses a shader archive with ' + name, () => {
    assert.throws(() => validateArchive(alter(baked())), /not what the bake wrote/);
  });
}

test('A broken archive still says what is broken', () => {
  assert.throws(() => validateArchive(rewrite(baked(), `[[host_name("${key}_v")]]`, '[[host_name("p0000000000000000_v")]]')), /entry point does not match/);
});

test('The shader archive in the repository is what the bake wrote', () => {
  assert.equal(validateArchive(shipped).length, 2 * Object.keys(shipped.layouts).length);
});
