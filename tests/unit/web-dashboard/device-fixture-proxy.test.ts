import { afterAll, beforeAll, expect, test } from 'bun:test';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

// TOOL-ISSUES row 38: the device proxy answered GET /api/status from the design fixture, but a
// POST /api/status/answers went to the real server, which has none of those cards, so Review and
// send on a simulator always ended "Sent 0". The proxy now answers the send itself; this holds the
// decision, the sign-in rule and the fact that the send never leaves the proxy. Starts the real
// proxy with a stub dashboard on loopback: fixture data only, no browser, no real home.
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

beforeAll(async () => {
  upstream = http.createServer((req, res) => {
    forwarded.push(`${req.method} ${req.url}`);
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(req.url === '/api/auth/check' ? JSON.stringify({ authenticated: signedIn }) : '{"from":"stub"}');
  });
  await new Promise((resolve) => upstream.listen(0, '127.0.0.1', resolve));
  const dashboard = upstream.address().port;
  const listen = await freePort();
  proxy = spawn(process.execPath, [proxyPath, String(listen), String(dashboard)], { cwd: repo, stdio: 'pipe' });
  await waitForStart(proxy);
  base = `http://127.0.0.1:${listen}`;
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
