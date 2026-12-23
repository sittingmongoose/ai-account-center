import { afterAll, beforeAll, expect, test } from 'bun:test';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '../../..');
const proxyPath = path.join(repo, 'web-dashboard/tests/browser/device/fixture-proxy.mjs');
const design = JSON.parse(fs.readFileSync(path.join(repo, 'web-dashboard/leptos/fixtures/status-design-view.json'), 'utf8'));
const card = design.cards.open[0];

const forwarded = [];
let signedIn = true;
let upstream = null;
let proxy = null;
let base = '';

function freePort() {
  return new Promise((resolve, reject) => {
    const probe = net.createServer();
    probe.once('error', reject);
    probe.listen(0, '127.0.0.1', () => {
      const { port } = probe.address();
      probe.close(() => resolve(port));
    });
  });
}

function waitForStart(child) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('the fixture proxy did not start')), 15000);
    child.stdout.on('data', (chunk) => {
      if (String(chunk).includes('fixture proxy on')) {
        clearTimeout(timer);
        resolve();
      }
    });
    child.once('exit', (code) => {
      clearTimeout(timer);
      reject(new Error(`the fixture proxy exited with ${code}`));
    });
  });
}

async function startProxy(environment = {}) {
  const listen = await freePort();
  const child = spawn(process.execPath, [proxyPath, String(listen), String(upstream.address().port)], {
    cwd: repo,
    stdio: 'pipe',
    env: { ...process.env, ...environment },
  });
  await waitForStart(child);
  return { child, base: `http://127.0.0.1:${listen}` };
}

beforeAll(async () => {
  upstream = http.createServer((req, res) => {
    forwarded.push(`${req.method} ${req.url}`);
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(req.url === '/api/auth/check' ? JSON.stringify({ authenticated: signedIn }) : '{"from":"stub"}');
  });
  await new Promise((resolve) => upstream.listen(0, '127.0.0.1', resolve));
  ({ child: proxy, base } = await startProxy());
});

afterAll(() => {
  proxy?.kill();
  upstream?.close();
});

const send = (body) =>
  fetch(`${base}/api/status/answers`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', cookie: 'aac_session=fixture' },
    body: JSON.stringify(body),
  });

test('the fixture card is recorded and the send never reaches the real server', async () => {
  forwarded.length = 0;
  signedIn = true;
  const response = await send({
    sendId: 'fixture-send',
    answers: [
      {
        cardId: card.id,
        cardSeq: card.seq,
        cardSha256: card.cardSha256,
        kind: 'done',
        choice: [],
        note: '',
        via: 'iPhone',
      },
    ],
  });
  expect(response.status).toBe(200);
  expect(await response.json()).toEqual({
    results: [{ cardId: card.id, outcome: 'recorded', code: '', error: '' }],
  });
  expect(forwarded).toEqual(['GET /api/auth/check']);
});

test('a card this view does not hold comes back card_changed, not recorded', async () => {
  signedIn = true;
  const response = await send({
    answers: [
      { cardId: card.id, cardSeq: card.seq + 1, cardSha256: card.cardSha256, kind: 'done', choice: [], note: '', via: 'iPhone' },
      { cardId: 'no-such-card', cardSeq: 1, cardSha256: 'x', kind: 'done', choice: [], note: '', via: 'iPhone' },
    ],
  });
  const body = await response.json();
  expect(body.results.map((result) => result.outcome)).toEqual(['card_changed', 'card_changed']);
  expect(body.results[0].code).toBe('card_changed');
});

test('an answer is only taken from a signed-in browser', async () => {
  forwarded.length = 0;
  signedIn = false;
  const response = await send({ answers: [{ cardId: card.id, cardSeq: card.seq, cardSha256: card.cardSha256 }] });
  expect(response.status).toBe(401);
  expect(await response.json()).toMatchObject({ code: 'auth_required' });
  expect(forwarded).toEqual(['GET /api/auth/check']);
});

test('GET /api/status still answers from the design fixture', async () => {
  signedIn = true;
  const response = await fetch(`${base}/api/status`, { headers: { cookie: 'aac_session=fixture' } });
  expect(response.status).toBe(200);
  const view = await response.json();
  expect(view.cards.open.map((entry) => entry.id)).toEqual(design.cards.open.map((entry) => entry.id));
});

const builderStandIn = `
const fs = require('node:fs');
const line = Buffer.alloc(4096);
const { socketPath } = JSON.parse(line.toString('utf8', 0, fs.readSync(0, line)));
fs.writeFileSync(socketPath, '');
setInterval(() => {}, 60000);
`;

for (const accounts of ['plain', 'rich', 'deep']) {
  test(`the ${accounts} accounts offer the Home view that the builder behind them serves`, async () => {
    const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'aac-proxy-'));
    const standIn = path.join(folder, 'builder.cjs');
    fs.writeFileSync(standIn, builderStandIn);
    const { child, base: address } = await startProxy({
      AAC_FIXTURE_ACCOUNTS: accounts,
      AAC_FIXTURE_RUST_HOME: Bun.which('node'),
      NODE_OPTIONS: `--require ${JSON.stringify(standIn)}`,
    });
    try {
      const response = await fetch(`${address}/api/accounts/dashboard`, { headers: { cookie: 'aac_session=fixture' } });
      const dashboard = await response.json();
      expect(dashboard.accounts.length).toBeGreaterThan(0);
      expect(dashboard.server.views).toContain('home');
    } finally {
      child.kill();
      fs.rmSync(folder, { recursive: true, force: true });
    }
  });
}
