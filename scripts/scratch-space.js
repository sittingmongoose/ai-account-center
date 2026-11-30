#!/usr/bin/env node
'use strict';

// Lane scratch guard (TOOL-ISSUES `nas1-tmp-quota`, and row 43 for the VM): the landing gate
// `gate-r54d` stopped with "Disk quota exceeded" because the build host's /tmp is a 10 GB tmpfs
// with one per-user quota shared by every lane running as the same user, and stale lane folders
// (soak targets, test homes, bundles) had filled it. A lane keeps scratch under ~/aac-lanes and
// deletes it; this is the check before a run starts, and the report that says whose folder it is.
//
//   node scripts/scratch-space.js [--path DIR] [--require GB] [--top N]
//
// Exit 1 only when `--require` names more free space than the folder has. The report is bounded:
// each top-level entry stops counting at MAX_FILES so a runaway folder cannot hang the check.
const fs = require('node:fs');
const path = require('node:path');

const MAX_FILES = 20000;

function freeGb(dir) {
  const stats = fs.statfsSync(dir);
  return (stats.bavail * stats.bsize) / 1e9;
}

/** Apparent size of one entry, stopping at MAX_FILES; a symlink is never followed. */
function entryBytes(target) {
  const seen = { bytes: 0, files: 0, capped: false };
  const walk = (file) => {
    if (seen.files >= MAX_FILES) {
      seen.capped = true;
      return;
    }
    let stats;
    try {
      stats = fs.lstatSync(file);
    } catch {
      return;
    }
    if (stats.isSymbolicLink()) return;
    if (stats.isDirectory()) {
      let entries = [];
      try {
        entries = fs.readdirSync(file);
      } catch {
        return;
      }
      for (const entry of entries) walk(path.join(file, entry));
      return;
    }
    seen.files += 1;
    seen.bytes += stats.size;
  };
  walk(target);
  return seen;
}

function ageDays(file) {
  try {
    return (Date.now() - fs.statSync(file).mtimeMs) / 86400000;
  } catch {
    return 0;
  }
}

/** Free space plus the biggest top-level entries, largest first. */
function check({ dir = process.env.TMPDIR || '/tmp', requireGb = 0, top = 5 } = {}) {
  const free = freeGb(dir);
  let names = [];
  try {
    names = fs.readdirSync(dir);
  } catch {
    /* An unreadable scratch folder has nothing to report; free space still counts. */
  }
  const entries = names
    .map((name) => {
      const file = path.join(dir, name);
      const seen = entryBytes(file);
      return { name, bytes: seen.bytes, capped: seen.capped, ageDays: ageDays(file) };
    })
    .filter((entry) => entry.bytes > 0)
    .sort((one, other) => other.bytes - one.bytes)
    .slice(0, top);
  return { dir, freeGb: free, entries, requireGb, ok: free >= requireGb };
}

const MIB = 1024 * 1024;

function report(result) {
  const size = (bytes) => `${Math.max(1, Math.round(bytes / MIB))} MiB`;
  console.log(`scratch ${result.dir}: ${result.freeGb.toFixed(1)} GB free`);
  for (const entry of result.entries) {
    console.log(`  ${size(entry.bytes).padStart(8)}  ${Math.round(entry.ageDays)}d  ${entry.name}${entry.capped ? ' (count stopped)' : ''}`);
  }
  if (!result.ok) {
    console.error(`[X] ${result.dir} has ${result.freeGb.toFixed(1)} GB free, under the ${result.requireGb} GB this run needs.`);
    console.error('[i] Lanes keep scratch under ~/aac-lanes (disk), never this folder, and delete it when done.');
    console.error('[i] Delete only your own lane folders; never another lane\'s slot, queue entry or job.');
  }
}

const USAGE = 'Usage: node scripts/scratch-space.js [--path DIR] [--require GB] [--top N]';

/** The three flags, each with the value that follows it; anything else is a usage error. */
function parse(argv) {
  const options = { dir: process.env.TMPDIR || '/tmp', requireGb: 0, top: 5 };
  for (let index = 0; index < argv.length; index += 2) {
    const [flag, value] = [argv[index], argv[index + 1]];
    if (value === undefined) return null;
    if (flag === '--path') options.dir = path.resolve(value);
    else if (flag === '--require') options.requireGb = Number(value);
    else if (flag === '--top') options.top = Number(value);
    else return null;
    if (flag !== '--path' && !Number.isFinite(Number(value))) return null;
  }
  return options;
}

if (require.main === module) {
  const options = parse(process.argv.slice(2));
  if (!options) {
    console.error(USAGE);
    process.exitCode = 1;
  } else {
    const result = check(options);
    report(result);
    if (!result.ok) process.exitCode = 1;
  }
}

module.exports = { check, freeGb, entryBytes };
