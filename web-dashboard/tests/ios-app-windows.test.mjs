import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = name => readFileSync(new URL('../../ios-app/AAC/' + name, import.meta.url), 'utf8').replaceAll('\r\n', '\n');
const dashboard = read('Dashboard.swift');
const lines = text => text.split('\n').map(line => line.trim());
const body = opening => {
  const start = dashboard.indexOf(opening);
  return start < 0 ? '' : dashboard.slice(start, dashboard.indexOf('\n    }\n', start));
};
const windows = body('private func openWindow(');

test('a script gets its new window from the same place as a link', () => {
  const asks = /openWindow\(url, askedBy: action\.sourceFrame\)/;
  assert.match(body('func webView(_ webView: WKWebView, createWebViewWith configuration'), asks, 'window.open reaches nobody');
  assert.match(body('func webView(_ webView: WKWebView, decidePolicyFor action'), asks);
  assert.deepEqual(lines(dashboard).filter(line => /prompt = \.external/.test(line)), ['case .browser: prompt = .external(url)']);
  assert.match(windows, /guard trusted, source\.isMainFrame, source\.webView === browser, prompt == nil/);
});

test('an address of the dashboard opens inside the app, signed in, without the native part and with a way back', () => {
  const app = read('AccountCenterApp.swift');
  assert.match(windows, /case \.dashboard: window = DashboardWindow\(address: url\)/, 'the file goes to a browser without the session');
  assert.match(windows, /window == nil else \{ return \}/);
  assert.match(app, /\.fullScreenCover\(item: \$dashboard\.window\) \{ window in\n +DashboardView\(origin: dashboard\.origin, opened: window, cameraAllowed: \.constant\(false\)\) \{ dashboard\.window = nil \}\n/);
  assert.match(app, /private var wayOut: String \{ isWindow \? "Close" : "Change address" \}/);
  assert.match(app, /private var showsBar: Bool \{ \(isWindow \|\| /);
  assert.deepEqual(lines(dashboard).filter(line => line.includes('websiteDataStore')), ['configuration.websiteDataStore = DashboardData.store(for: origin)']);
  assert.deepEqual(lines(dashboard).filter(line => line.includes('.userContentController.add(')), ['if opened == nil { configuration.userContentController.add(self, name: Self.handler) }']);
  assert.match(dashboard, /DashboardSurface\(browser: view, showsScenes: opened == nil\)/);
});

test('an unencrypted link is offered to the browser like any other', () => {
  assert.match(read('DashboardOrigin.swift'), /let isWeb = \["https", "http"\]\.contains\(url\.scheme\?\.lowercased\(\)\)/, 'an http link is refused');
  assert.match(windows, /case \.nowhere: prompt = \.notice\(/);
});

test('the reason the app gives for a refused address stays on the screen', () => {
  const failed = body('private func navigationFailed(');
  assert.ok(failed.indexOf('guard failure == nil') >= 0, 'WebKit\'s "Frame load interrupted" replaces the reason');
  assert.ok(failed.indexOf('guard failure == nil') < failed.indexOf('error.localizedDescription'));
  assert.match(body('private func fail('), /recovery\.refused\(\)\n +show\(message\)/, 'coming back to the app replaces the reason');
  assert.match(body('func webViewWebContentProcessDidTerminate('), /guard failure == nil else \{ return \}\n/, 'iOS closing the page replaces the reason');
  assert.equal(lines(dashboard).filter(line => /\bfail\("|return fail\("/.test(line)).length, 3, 'a refused address forgets its reason');
  assert.match(body('private func connect()'), /failure = nil/);
  assert.match(body('func webView(_ webView: WKWebView, didStartProvisionalNavigation'), /connect\(\)/);
  assert.match(body('func reload()'), /connect\(\)/);
});

test('a page that iOS closed, or that lost its connection, opens again by itself where it was', () => {
  assert.match(body('func webViewWebContentProcessDidTerminate('), /follow\(recovery\.closed\(\), /, 'a closed page waits for a tap');
  assert.match(body('private func navigationFailed('), /follow\(recovery\.unreachable\(\), /, 'a lost connection waits for a tap');
  assert.match(body('func phaseChanged('), /if recovery\.reopensAfter\(active: active\) \{ reopen\(\) \}/, 'coming back opens nothing');
  assert.match(body('func followNetwork('), /in NWPathMonitor\(\) where recovery\.reopensAfter\(network: path\.status == \.satisfied \? path : nil\) \{\n +reopen\(\)\n/);
  assert.match(body('private func follow('), /case \.wait: connect\(\)\n +case \.reopen: reopen\(\)\n +case \.show: show\(message\)\n/);
  assert.match(body('func reload()'), /connect\(\)\n +load\(start\)/, 'Try again and Reload lead to the start page');
  assert.match(read('AccountCenterApp.swift'), /\.task \{ await dashboard\.followNetwork\(\) \}/, 'nobody follows the network');
  assert.match(body('func webView(_ webView: WKWebView, didStartProvisionalNavigation'), /recovery\.started\(\)/);
  assert.match(body('private func reopen()'), /backForwardList\.currentItem\?\.url[^]*origin\.matches\(\$0\)/, 'the page starts over on Home');
});

test('the screen stays awake exactly as long as the camera steers the scene', () => {
  const awake = lines(dashboard).filter(line => line.includes('isIdleTimerDisabled'));
  assert.match(dashboard, /@Published private\(set\) var cameraOn = false \{\n +didSet \{/, 'nothing keeps the screen awake');
  assert.deepEqual(awake, ['didSet { if cameraOn != oldValue { UIApplication.shared.isIdleTimerDisabled = cameraOn } }'],
    'a file window that closes lets the screen sleep while the page tracks');
  assert.deepEqual(lines(dashboard).filter(line => /\bcameraOn = (true|false)$/.test(line)), ['cameraOn = false', 'cameraOn = true']);
  assert.match(body('private func startIfReady('), /cameraOn = true/);
  assert.match(body('private func end('), /cameraOn = false/);
});
