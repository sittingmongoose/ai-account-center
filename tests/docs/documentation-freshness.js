#!/usr/bin/env node

const fs = require('fs');
const path = require('path');

const root = path.resolve(__dirname, '../..');
const failures = [];

function read(relativePath) {
  return fs.readFileSync(path.join(root, relativePath), 'utf8');
}

function requireText(relativePath, expected) {
  if (!fs.existsSync(path.join(root, relativePath))) {
    failures.push(`${relativePath} is missing`);
    return;
  }
  if (!read(relativePath).includes(expected)) {
    failures.push(`${relativePath} is missing: ${expected}`);
  }
}

function collectFiles(directory, filePattern) {
  const files = [];
  for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
    const absolutePath = path.join(directory, entry.name);
    if (entry.isDirectory()) {
      files.push(...collectFiles(absolutePath, filePattern));
    } else if (entry.isFile() && filePattern.test(entry.name)) {
      files.push(absolutePath);
    }
  }
  return files;
}

const removedGuides = [
  'docs/ccs-bar.md',
  'docs/cursor-integration.md',
  'docs/dashboard-auth-cli.md',
  'docs/session-sharing-technical-analysis.md',
  'docs/browser-automation.md',
  'docs/openai-compatible-providers.md',
  'docs/image-analysis.md',
  'docs/websearch.md',
  'docs/system-architecture/target-adapters.md',
];

// The TypeScript server tree (src/) was deleted; its retired paths must not come back.
if (fs.existsSync(path.join(root, 'src'))) failures.push('src/ is retired; the product is Rust, Leptos and the native bars');

for (const relativePath of removedGuides) {
  if (fs.existsSync(path.join(root, relativePath))) {
    failures.push(`${relativePath} is retired; maintain the current product guides instead`);
  }
}

const retainedPaths = [
  'LICENSE',
  'docs/README.md',
  'docs/codebase-summary.md',
  'docs/code-standards.md',
  'docs/project-overview-pdr.md',
  'docs/project-roadmap.md',
  'docs/release-process.md',
  'docs/codex-auth.md',
  'docs/logging-contract.md',
  'docs/activate-in-place.md',
  'docs/system-architecture/index.md',
  'docs/system-architecture/provider-flows.md',
  'crates/aac-http/src/cli.rs',
  'crates/aac-http/src/public_auth/mod.rs',
  'config/rust-service-routes.json',
  'web-dashboard/leptos/Cargo.toml',
  'web-dashboard/leptos/Cargo.lock',
  'web-dashboard/leptos/src/frame.rs',
  'web-dashboard/leptos/src/dash/controller.rs',
  'macos-bar/Package.swift',
  'macos-bar/Scripts/package_app.sh',
  'macos-bar/Scripts/install_user.sh',
  'windows-bar/CCSBar/CCSBar.csproj',
  'windows-bar/scripts/Build.ps1',
  'windows-bar/scripts/Install.ps1',
  'docker/Dockerfile',
  'docker/compose.yaml',
  'docker/entrypoint.sh',
];
for (const relativePath of retainedPaths) {
  if (!fs.existsSync(path.join(root, relativePath))) {
    failures.push(`${relativePath} is missing from the retained product`);
  }
}

for (const expected of [
  'AI Account Center',
  'sittingmongoose/ai-account-center',
  'ai-account-center dashboard',
  'ccs config',
  '~/.ccs/',
  'CCS_HOME',
  'session aliases',
  'Tam Nhu Tran',
  'Copyright (c) 2025 CCS Contributors',
]) {
  requireText('README.md', expected);
}
requireText('LICENSE', 'Copyright (c) 2025 CCS Contributors');
requireText('docs/README.md', '../web-dashboard/README.md');
requireText('docs/release-process.md', '.github/workflows/bar-release.yml');
requireText('docs/system-architecture/index.md', 'CCS_HOME');
requireText('docs/system-architecture/index.md', 'web-dashboard/leptos/src/dash/controller.rs');
requireText('web-dashboard/README.md', '=0.9.0-rc1');
requireText('web-dashboard/README.md', 'THIRD-PARTY-NOTICES.txt');
requireText('web-dashboard/README.md', 'dist/ui/');
requireText('macos-bar/README.md', './Scripts/package_app.sh');
requireText('macos-bar/README.md', './Scripts/install_user.sh');
requireText('macos-bar/README.md', '~/.ccs/bar');

// The Mac bar's stated minimum is its package's deployment target. The panel is the
// .macOS(.v26) SwiftUI glass surface, so a bare "macOS 27" in the README would promise a
// release the build neither requires nor verifies.
const barManifest = read('macos-bar/Package.swift');
const barTarget = /platforms:\s*\[\.macOS\(\.v(\d+)\)\]/.exec(barManifest);
if (!barTarget) {
  failures.push('macos-bar/Package.swift no longer declares a single .macOS(.vN) deployment target');
} else {
  // A point version ("macOS 27.2") records where a behaviour was checked; only a bare major
  // is the requirement the README states.
  const stated = [...read('macos-bar/README.md').matchAll(/macOS (\d+)(?![\d.])/g)].map((match) => match[1]);
  if (stated.length === 0) {
    failures.push(`macos-bar/README.md does not state its macOS ${barTarget[1]} deployment target`);
  }
  for (const major of stated) {
    if (major !== barTarget[1]) {
      failures.push(
        `macos-bar/README.md says macOS ${major}; macos-bar/Package.swift deploys to macOS ${barTarget[1]}`
      );
    }
  }
}

requireText('windows-bar/README.md', './scripts/Build.ps1');
requireText('windows-bar/README.md', 'connection.dpapi');
requireText('docker/README.md', 'ai-account-center:local');
requireText('docker/README.md', '127.0.0.1');
requireText('docker/README.md', '/home/node/.ccs');
requireText('docker/README.md', 'CCS_SESSION_SECRET');
requireText('.github/ISSUE_TEMPLATE/documentation.yml', 'docs/README.md');
requireText('.github/ISSUE_TEMPLATE/config.yml', 'sittingmongoose/ai-account-center');
// rw-max-L1: the migration guide names the drive-relative difference and the named refusals.
requireText('docs/README.md', 'config-migration.md');
requireText('docs/config-migration.md', 'C:fixture');
requireText('docs/config-migration.md', "drive's own current directory");
requireText('docs/config-migration.md', 'relative root requires an absolute base');
requireText('docs/config-migration.md', 'store root must be absolute');

const practicalGuidanceFiles = [
  path.join(root, 'README.md'),
  path.join(root, 'CLAUDE.md'),
  path.join(root, 'CONTRIBUTING.md'),
  path.join(root, 'SECURITY.md'),
  path.join(root, 'docker', 'README.md'),
  path.join(root, 'macos-bar', 'README.md'),
  ...collectFiles(path.join(root, 'docs'), /\.mdx?$/),
  ...collectFiles(path.join(root, '.github', 'ISSUE_TEMPLATE'), /\.(md|ya?ml)$/),
];

for (const staleGuidePath of removedGuides) {
  for (const guidancePath of practicalGuidanceFiles) {
    if (read(path.relative(root, guidancePath)).includes(staleGuidePath)) {
      failures.push(
        `${path.relative(root, guidancePath)} references deleted guide: ${staleGuidePath}`
      );
    }
  }
}

const markdownFiles = [
  path.join(root, 'README.md'),
  path.join(root, 'CLAUDE.md'),
  path.join(root, 'CONTRIBUTING.md'),
  path.join(root, 'SECURITY.md'),
  path.join(root, 'tests', 'README.md'),
  path.join(root, 'tests', 'npm', 'README.md'),
  path.join(root, 'web-dashboard', 'README.md'),
  path.join(root, 'docker', 'README.md'),
  path.join(root, 'macos-bar', 'README.md'),
  path.join(root, 'windows-bar', 'README.md'),
  ...collectFiles(path.join(root, 'docs'), /\.mdx?$/),
];
const linkPattern = /!?\[[^\]]*]\(([^)]+)\)/g;

// Code is not a link: drop fenced blocks and inline code spans before scanning, so prose that
// quotes Markdown such as `[link](url)` is not read as a link.
function withoutCode(text) {
  return text
    .replace(/^(```|~~~)[^\n]*\n[\s\S]*?^\1[^\n]*$/gm, '')
    .replace(/\\`/g, '')
    .replace(/(`+)[^`\n]*?\1/g, '');
}

for (const markdownPath of markdownFiles) {
  const source = withoutCode(fs.readFileSync(markdownPath, 'utf8'));
  for (const match of source.matchAll(linkPattern)) {
    let target = match[1].trim().replace(/^<|>$/g, '');
    if (!target || target.startsWith('#') || /^(https?:|mailto:|tel:)/i.test(target)) {
      continue;
    }

    target = target.split('#', 1)[0].split('?', 1)[0];
    try {
      target = decodeURIComponent(target);
    } catch {
      failures.push(`${path.relative(root, markdownPath)} has invalid link encoding: ${match[1]}`);
      continue;
    }

    const resolved = path.resolve(path.dirname(markdownPath), target);
    // A link outside the checkout (an absolute path, or one that climbs out) may resolve on the
    // machine that wrote it, but never on CI or for a reader: fail it everywhere.
    const inside = path.relative(root, resolved);
    if (
      path.isAbsolute(target) ||
      inside === '..' ||
      inside.startsWith(`..${path.sep}`) ||
      path.isAbsolute(inside)
    ) {
      failures.push(
        `${path.relative(root, markdownPath)} links outside the repository: ${match[1]}`
      );
      continue;
    }
    if (!fs.existsSync(resolved)) {
      failures.push(`${path.relative(root, markdownPath)} has missing relative link: ${match[1]}`);
    }
  }
}

if (failures.length > 0) {
  console.error('[X] Documentation freshness checks failed:');
  for (const failure of failures) {
    console.error(`    ${failure}`);
  }
  process.exit(1);
}

console.log('[OK] Documentation pointers, retained contracts, and relative links are current.');
