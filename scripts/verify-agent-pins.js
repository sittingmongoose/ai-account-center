#!/usr/bin/env node
'use strict';

// The landing gate's agent-pin check (TOOL-ISSUES `gate-misses-agent-hash`): this tree's agent
// sources must be the exact sources its pinned prebuilt agents were built from. Release 54 stopped
// at packaging because `19ef032a1` changed an EMBEDDED file (web-dashboard/public/computers.json):
// every prebuilt agent went stale, `build agent --copy-only` shipped none of them, and the gate had
// compared nothing, so the miss surfaced only when the package was staged.
//
//   node scripts/verify-agent-pins.js [<checkout holding crates/aac-agent/prebuilt>]
//
// The prebuilt agents are ignored build output collected on Nas1, the Mac and the Windows host, not
// tracked files, so a fresh gate clone has none: the gate names the release checkout that holds
// them. One line per catalog pin; exit 1 when this tree cannot produce a pinned agent.
const fs = require('node:fs');
const path = require('node:path');
const { sourceHash, CRATES, EMBEDDED, binaryName } = require('./build-agent');

const ROOT = path.resolve(__dirname, '..');
const AGENT_DIR_PREFIX = 'dist/agent/';

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, 'utf8'));
}

/** The agent closure as the build sees it: the production crates' sources plus the files they embed. */
function closurePaths() {
  return [...CRATES.map((crate) => `${crate}/src/`), ...EMBEDDED];
}

/**
 * Every catalog agent pin against this tree's sources.
 * `pinned` - the note next to the prebuilt binary records this tree's hash and the catalog's sha;
 * `stale`  - the prebuilt agent was built from other sources, so `--copy-only` ships nothing;
 * `unpinned` - the note names other bytes than the catalog pins;
 * `missing` - no prebuilt agent for a pinned target.
 */
function checkPins(root = ROOT, prebuiltRoot = root) {
  const current = sourceHash(root);
  const pins = readJson(path.join(root, 'config', 'agent-artifacts.json')).artifacts.filter(
    (artifact) => artifact.file.startsWith(AGENT_DIR_PREFIX)
  );
  const rows = pins.map((artifact) => {
    const file = path.join(
      prebuiltRoot,
      'crates',
      'aac-agent',
      'prebuilt',
      artifact.target,
      binaryName(artifact.target)
    );
    let note = null;
    try {
      note = readJson(`${file}.json`);
    } catch {
      /* A pin whose note is gone has no sources left to compare. */
    }
    const builtFrom = note ? note.sourceSha256 : null;
    const state = !note
      ? 'missing'
      : builtFrom !== current
        ? 'stale'
        : note.sha256 !== artifact.sha256
          ? 'unpinned'
          : 'pinned';
    return { target: artifact.target, sha256: artifact.sha256, builtFrom, state };
  });
  return { sourceSha256: current, rows, ok: rows.length > 0 && rows.every((row) => row.state === 'pinned') };
}

function report(result) {
  const short = (hash) => (hash ? hash.slice(0, 12) : 'none');
  console.log(`agent sources: ${short(result.sourceSha256)}`);
  for (const row of result.rows) {
    const note = row.state === 'pinned' ? short(result.sourceSha256) : short(row.builtFrom);
    console.log(`  ${row.target.padEnd(26)} ${row.state.padEnd(8)} note ${note}`);
  }
  if (!result.rows.length) {
    console.error('[X] config/agent-artifacts.json pins no agent under dist/agent/.');
    return;
  }
  if (result.ok) {
    console.log('[OK] Every pinned agent was built from this tree\'s agent sources.');
    return;
  }
  console.error('[X] This tree cannot produce the pinned aac-agent binaries:');
  for (const row of result.rows.filter((entry) => entry.state !== 'pinned')) {
    console.error(`    ${row.target}: ${row.state} (note ${short(row.builtFrom)}, tree ${short(result.sourceSha256)})`);
  }
  const closure = closurePaths();
  console.error(`[i] Agent closure (scripts/build-agent.js CRATES + EMBEDDED), ${closure.length} paths:`);
  console.error(`    ${closure.join(' ')}`);
  console.error('[i] A change to any of them makes every prebuilt agent stale: revert it, or rebuild');
  console.error('    with `bun run agent:build` on Nas1, the Mac and the Windows host, then pin again.');
}

if (require.main === module) {
  const [prebuiltRoot, ...extra] = process.argv.slice(2);
  if (extra.length) {
    console.error('Usage: node scripts/verify-agent-pins.js [<checkout holding crates/aac-agent/prebuilt>]');
    process.exitCode = 1;
  } else {
    const result = checkPins(ROOT, prebuiltRoot ? path.resolve(prebuiltRoot) : ROOT);
    report(result);
    if (!result.ok) process.exitCode = 1;
  }
}

module.exports = { checkPins, closurePaths };
