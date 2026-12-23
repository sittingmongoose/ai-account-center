import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';

const app = new URL('../../ios-app/', import.meta.url);
const read = path => readFileSync(new URL(path, app), 'utf8').replaceAll('\r\n', '\n');
const labFlags = ['LANDSCAPE_LAB', 'MAC_TAKE_LAB', 'DUO_AUDIO_TRIAL'];

function shipped(source) {
  const branches = [];
  return source.split('\n').filter(line => {
    const [, directive, condition] = line.match(/^\s*#(if|elseif|else|endif)\b\s*(.*)$/) ?? [];
    if (!directive) return branches.every(Boolean);
    const flag = labFlags.find(name => condition.includes(name));
    assert.ok(!flag || condition === flag, `cannot tell whether "${line.trim()}" is part of the app`);
    if (directive === 'if') branches.push(!flag);
    else if (directive === 'endif') branches.pop();
    else branches[branches.length - 1] = !flag;
    return false;
  }).join('\n');
}

const files = new Map(readdirSync(new URL('AAC/', app), { recursive: true }).filter(name => name.endsWith('.swift'))
  .map(name => [name.replaceAll('\\', '/'), shipped(read('AAC/' + name))]));

test('no build of the iPhone app turns the lab parts on', () => {
  const settings = [read('AAC.xcodeproj/project.pbxproj'), read('AAC.xcconfig')].join('\n');
  const conditions = [...settings.matchAll(/SWIFT_ACTIVE_COMPILATION_CONDITIONS\s*=\s*"?([^";\n]*)/g)].map(([, words]) => words.trim());
  assert.deepEqual(conditions, ['DEBUG']);
  assert.equal(labFlags.some(flag => settings.includes(flag)), false);
});

test('the iPhone app behaves the same whatever environment or arguments it is started with', () => {
  const switches = [...files].flatMap(([name, source]) => source.split('\n')
    .filter(line => /processInfo\.(environment|arguments)|CommandLine\.|\bgetenv\(|"LANDSCAPE_/.test(line))
    .map(line => name + ': ' + line.trim()));
  assert.deepEqual(switches, []);
});

test('every source file in the iPhone app is used by the iPhone app', () => {
  const declared = source => [...source.matchAll(
    /^(?:(?:@\w+|public|private|fileprivate|final|nonisolated|indirect) )*(?:class|struct|enum|actor|protocol|typealias|func|let|var) (\w+)/gm
  )].map(([, name]) => name);
  const extended = source => [...source.matchAll(/^(?:\w+ )*extension (\w+)/gm)].map(([, name]) => name);
  const uses = (source, names) => names.some(name => RegExp(`\\b${name}\\b`).test(source));
  const waiting = new Map([...files].filter(([, source]) => source.trim()));
  const reached = [...waiting].filter(([, source]) => /^@main$/m.test(source));
  assert.equal(reached.length, 1);
  waiting.delete(reached[0][0]);
  for (const [, source] of reached) {
    for (const [name, other] of waiting) {
      if (!uses(source, declared(other).length ? declared(other) : extended(other))) continue;
      reached.push([name, other]);
      waiting.delete(name);
    }
  }
  assert.deepEqual([...waiting.keys()], []);
});
