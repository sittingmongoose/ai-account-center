// Private output destination guard for `--set realPins=1` (TOOL-ISSUES status-regression-R1-L1).
// Real-pins runs capture live thread/sheet words and optional screenshots into `t.run.dir`;
// keeping that directory outside any Git checkout prevents accidental staging or upload.
import fs from 'node:fs';
import path from 'node:path';

/**
 * Resolve `targetPath` to a canonical path even when trailing segments do not exist yet
 * or pass through symlinks (including a dangling symlink pointing into a Git checkout).
 */
function canonicalizePath(targetPath, depth = 0) {
  let probe = path.resolve(targetPath);
  const tail = [];
  while (true) {
    const stat = fs.lstatSync(probe, { throwIfNoEntry: false });
    if (stat) {
      if (stat.isSymbolicLink() && !fs.existsSync(probe)) {
        if (depth >= 16) break;
        const linkTarget = path.resolve(path.dirname(probe), fs.readlinkSync(probe));
        return canonicalizePath(path.join(linkTarget, ...tail), depth + 1);
      }
      const real = fs.realpathSync(probe);
      return tail.length ? path.join(real, ...tail) : real;
    }
    const parent = path.dirname(probe);
    if (parent === probe) break;
    tail.unshift(path.basename(probe));
    probe = parent;
  }
  return tail.length ? path.join(probe, ...tail) : probe;
}

/** Return the enclosing Git checkout root (dir with `.git` directory or file), or null. */
export function findGitCheckoutRoot(targetPath) {
  let cur = canonicalizePath(targetPath);
  while (true) {
    if (fs.lstatSync(path.join(cur, '.git'), { throwIfNoEntry: false })) {
      return cur;
    }
    const parent = path.dirname(cur);
    if (parent === cur) return null;
    cur = parent;
  }
}

/**
 * Refuse any `--set realPins=1` output directory that resolves inside a Git checkout
 * (normal clone, worktree, submodule, or symlink into one). Returns the canonical path.
 */
export function assertSafeRealPinsOutputDir(dir) {
  if (typeof dir !== 'string' || !dir.trim()) {
    throw new Error('realPins: an output directory outside any Git checkout is required');
  }
  const canonical = canonicalizePath(dir);
  const gitRoot = findGitCheckoutRoot(canonical);
  if (gitRoot) {
    throw new Error(
      `realPins: refusing to write private captures inside Git checkout "${gitRoot}" (output: "${dir}"). ` +
        'Pass --out outside any Git checkout (for example /tmp/browser-check or ~/.cache/aac/...) ' +
        'and keep real-pins captures out of repository artifacts and CI uploads.'
    );
  }
  return canonical;
}
