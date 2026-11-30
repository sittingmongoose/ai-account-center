#!/usr/bin/env node
'use strict';

// Staging lives in the Rust stager (`cargo run --locked -p aac-xtask -- release stage`); this
// script keeps the installed-package verification the Docker smoke test runs.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const agent = require('./build-agent');
const cursor = require('./build-cursor-account');

const root = path.resolve(__dirname, '..');
const releaseTargets = [
  'x86_64-unknown-linux-gnu',
  'aarch64-apple-darwin',
  'x86_64-pc-windows-msvc',
];

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, 'utf8'));
}

/** Verify the full release payload in an installed package, against this release checkout. */
function verifyReleaseArtifacts(installed) {
  const catalog = 'config/agent-artifacts.json';
  const pins = readJson(path.join(root, catalog));
  assert.deepEqual(
    readJson(path.join(installed, catalog)),
    pins,
    'Installed agent catalog differs'
  );

  const agentDir = path.join(installed, 'dist/agent');
  const cursorDir = path.join(installed, 'dist/native/aac-cursor-account');
  const agents = agent.verifyDist(agentDir);
  const readers = cursor.verifyDist(cursorDir);
  assert(agents.present, 'Missing installed agent manifest');
  assert(readers.present, 'Missing installed Cursor reader manifest');
  assert.deepEqual(agents.missing, [], 'Installed package is missing trusted agent pins');
  const agentManifest = readJson(path.join(agentDir, 'manifest.json'));
  const readerManifest = readJson(path.join(cursorDir, 'manifest.json'));
  assert.equal(agentManifest.sourceSha256, agent.sourceHash(), 'Installed agent source mismatch');
  assert.equal(
    readerManifest.sourceSha256,
    cursor.sourceHash(),
    'Installed Cursor reader source mismatch'
  );
  for (const target of releaseTargets) {
    assert(agents.targets.includes(target), `Missing installed agent for ${target}`);
    assert(
      pins.artifacts.some((entry) => entry.target === target),
      `Missing agent pin for ${target}`
    );
    assert(readers.targets.includes(target), `Missing installed Cursor reader for ${target}`);
    assert.equal(readerManifest.targets[target].file, `${target}/${cursor.binaryName(target)}`);
  }

  return releaseTargets;
}

if (require.main === module) {
  const [command, first, ...extra] = process.argv.slice(2);
  if (command === '--verify-release-artifacts' && first && !extra.length) {
    const targets = verifyReleaseArtifacts(path.resolve(first));
    console.log(`Installed exact pinned agents and Cursor readers: ${targets.join(', ')}`);
  } else {
    console.error(
      'Usage: node scripts/stage-dashboard-package.js --verify-release-artifacts <installed-package>'
    );
    process.exitCode = 1;
  }
}
