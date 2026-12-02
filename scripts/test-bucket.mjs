// Select the Rust runner for Bun's cross-platform package scripts.
import { spawnSync } from 'node:child_process';
import { hostname } from 'node:os';
import { resolve } from 'node:path';

const prebuilt = process.env.AAC_XTASK_BINARY;
const args = process.argv.slice(2);

if (!prebuilt && (hostname() === 'ubuntuserver' || process.env.AAC_NO_LOCAL_RUST_BUILD === '1')) {
  console.log(`[!] Skipping test:${args[0]}: local Rust builds are disabled and no AAC_XTASK_BINARY was provided.`);
} else {
  const [command, ...commandArgs] = prebuilt
    ? [resolve(prebuilt), 'test', ...args]
    : ['cargo', 'run', '--locked', '-p', 'aac-xtask', '--', 'test', ...args];
  const result = spawnSync(command, commandArgs, { stdio: 'inherit' });
  if (result.error) console.error(`[X] Could not start the test runner: ${result.error.message}`);
  process.exitCode = result.status ?? 1;
}
