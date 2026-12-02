#!/usr/bin/env node
'use strict';

// npm and bun run this as `postinstall`. Every check and the storage rules live in the shipped
// command (`ai-account-center --postinstall`, aac_files::install_gate); this entry only finds it.
// A checkout that has not been built yet has no command, and only prepares private storage.
const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawnSync } = require('child_process');

const root = path.resolve(__dirname, '..');
const binary = path.join(
  root,
  'dist',
  'native',
  'ai-account-center' + (process.platform === 'win32' ? '.exe' : '')
);

if (fs.existsSync(binary)) {
  const child = spawnSync(binary, ['--postinstall'], { stdio: 'inherit' });
  process.exit(child.status ?? 1);
}

const checkout = fs.existsSync(path.join(root, '.git')) || fs.existsSync(path.join(root, 'src', 'ccs.ts'));
if (!checkout) {
  console.error('[X] AI Account Center storage could not be prepared: the package has no command.');
  process.exit(1);
}

const directory = process.env.CCS_DIR
  ? path.resolve(process.env.CCS_DIR)
  : path.join(path.resolve(process.env.CCS_HOME || os.homedir()), '.ccs');
try {
  fs.mkdirSync(directory, { recursive: true, mode: 0o700 });
  console.log('[OK] AI Account Center storage is ready.');
} catch (error) {
  console.error(`[X] AI Account Center storage could not be prepared: ${error.message}`);
  process.exit(1);
}
