import { describe, expect, test } from 'bun:test';
import { type Outcome, addWorkflow, installLabs, makeLab, pushCiSource, runTool } from './gh-test-lab';

installLabs();

const lane = { script: 'echo fine' };
const workflow = (on: string) => `name: Another\non:\n${on}jobs:\n  work:\n    runs-on: ubuntu-latest\n    steps:\n      - run: 'true'\n`;
const say = (what: string, done: Outcome) =>
  console.log(`REV2 ${what}: exit ${done.status}, pushed ${done.run !== undefined}, says ${done.stderr.trim().slice(0, 230)}`);

describe('rev2: a script lane and push-ci.yml itself', () => {
  test('refuses a push-ci.yml that does not load', async () => {
    const done = await runTool(makeLab('on:\n  push:\njobs: [\n'), lane);
    say('push-ci.yml broken', done);
    expect(done.status).toBe(2);
    expect(done.stderr).toContain('push-ci.yml');
    expect(done.run).toBeUndefined();
  });
  test('refuses a push-ci.yml with a duplicate key', async () => {
    const done = await runTool(makeLab(pushCiSource.replace('permissions:\n', 'permissions: {}\npermissions:\n')), lane);
    say('push-ci.yml duplicate key', done);
    expect(done.status).toBe(2);
    expect(done.stderr).toContain('push-ci.yml');
  });
  test('refuses a push-ci.yml that starts on every push', async () => {
    const done = await runTool(makeLab(workflow('  push:\n')), lane);
    say('push-ci.yml on every push', done);
    expect(done.status).toBe(2);
    expect(done.stderr).toContain('push-ci.yml');
  });
  test('neighbour: the sound push-ci.yml goes through', async () => {
    const done = await runTool(makeLab(), lane);
    say('push-ci.yml sound', done);
    expect(done.status).toBe(0);
  });
  test('neighbour: any other broken file is refused', async () => {
    const done = await runTool(addWorkflow(makeLab(), 'other.yml', 'on:\n  push:\njobs: [\n'), lane);
    say('other.yml broken', done);
    expect(done.status).toBe(2);
    expect(done.stderr).toContain('other.yml');
  });
});

describe('rev2: which pushes start a workflow', () => {
  const cases: [string, string, number][] = [
    ['only tags', "  push:\n    tags: ['v*']\n", 0],
    ['a yes and a no that spares the lanes', "  push:\n    branches: ['**', '!lane/**']\n", 0],
    ['branches-ignore names the lanes', "  push:\n    branches-ignore: ['lane/**']\n", 0],
    ['a star that stops at a slash', "  push:\n    branches: ['*']\n", 0],
    ['a branch that is made', '  create:\n', 2],
    ['branches-ignore names main', '  push:\n    branches-ignore: [main]\n', 2],
    ['every push', '  push:\n', 2],
    ['only main', '  push:\n    branches: [main]\n', 0],
    ['tags beside branches-ignore', "  push:\n    tags: ['v*']\n    branches-ignore: [main]\n", 2],
    ['tags beside branches-ignore of the lanes', "  push:\n    tags: ['v*']\n    branches-ignore: ['lane/**']\n", 0],
    ['a no and then a yes again', "  push:\n    branches: ['**', '!lane/**', 'lane/f*']\n", 2],
    ['a no and then a yes for others', "  push:\n    branches: ['**', '!lane/**', 'release/**']\n", 0],
    ['letters in brackets', "  push:\n    branches: ['lane/[a-z]**']\n", 2],
    ['a letter and a plus', "  push:\n    branches: ['[a-z]+/**']\n", 2],
    ['a letter and a question mark', "  push:\n    branches: ['lanes?/**']\n", 2],
    ['a no in brackets', "  push:\n    branches: ['**', '!lane/[0-9]**']\n", 2],
    ['branches-ignore in brackets', "  push:\n    branches-ignore: ['lane/[0-9]**']\n", 2],
    ['only a tag that is ignored', "  push:\n    tags-ignore: ['v*']\n", 0],
  ];
  for (const [what, on, want] of cases) {
    test(what, async () => {
      const done = await runTool(addWorkflow(makeLab(), 'other.yml', workflow(on)), lane);
      say(what, done);
      expect(done.status).toBe(want);
      expect(done.stderr.includes('other.yml')).toBe(want === 2);
    });
  }
});
