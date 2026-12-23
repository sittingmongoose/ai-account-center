import fs from 'node:fs';
import path from 'node:path';
import { createHash } from 'node:crypto';

const isCommit = (text) => /^[0-9a-f]{7,40}$/.test(text);

export function readLivePages(dir, requested) {
  const wanted = String(requested ?? '').toLowerCase();
  if (!isCommit(wanted)) {
    throw new Error('liveUi: name the release commit with the setting: --set liveUi=<packaged live release dist/ui>@<release commit>');
  }
  const manifestPath = path.join(dir, 'ui-build-manifest.json');
  if (!fs.existsSync(path.join(dir, 'app', 'index.html')) || !fs.existsSync(manifestPath)) {
    throw new Error(`liveUi: no packaged release UI at ${dir} (expected app/index.html and ui-build-manifest.json)`);
  }
  const manifest = JSON.parse(fs.readFileSync(manifestPath, 'utf8'));
  const commit = String(manifest.commit ?? '').toLowerCase();
  if (!isCommit(commit)) throw new Error(`liveUi: ${manifestPath} carries no release commit`);
  if (!commit.startsWith(wanted) && !wanted.startsWith(commit)) {
    throw new Error(`liveUi: ${manifestPath} is release ${commit}, not the requested commit ${wanted}`);
  }
  const files = Array.isArray(manifest.files) ? manifest.files : [];
  if (!files.length || !manifest.wasm?.path || !manifest.wasm.sha256) {
    throw new Error(`liveUi: ${manifestPath} lists no packaged files`);
  }
  const altered = [manifest.wasm, ...files]
    .filter(({ path: name, sha256 }) => {
      const file = path.join(dir, name);
      return !fs.existsSync(file) || createHash('sha256').update(fs.readFileSync(file)).digest('hex') !== sha256;
    })
    .map(({ path: name }) => name);
  if (altered.length) {
    throw new Error(`liveUi: not the packaged release pages; missing or changed: ${[...new Set(altered)].join(', ')}`);
  }
  return { manifest, commit };
}
