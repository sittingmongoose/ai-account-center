import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import * as THREE from 'three';
import { catalogue } from '../hologram/catalog.js';
import { listing, plate } from '../hologram/listing.js';
import { rowsOf, shareOut, signNames, wrapped } from '../hologram/worlds/lettering.js';
import { pageOf } from '../hologram/stage.js';
import { signFrame } from '../hologram/worlds/lagoon-signs.js';
import { crowd, homeOf } from './fixtures/account-crowd.mjs';
import { exhibit } from './browser/optics/samples.js';
import { solidScenery } from './fixtures/hologram-clearance.mjs';
import { laptop } from './fixtures/hologram-flights.mjs';
import { assertReadable, phonePositions, posed, printed, proportionalInk, windows } from './fixtures/hologram-letters.mjs';

const usage = catalogue('home', homeOf(crowd)).filter(chart => chart.kind === 'columns');
const chartOf = id => usage.find(chart => chart.id === id);
const weekly = {
  ...chartOf('home-claude'), id: 'every-weekly', label: 'Weekly usage',
  items: ['home-claude', 'home-codex', 'home-antigravity'].flatMap(id => chartOf(id).items).filter(item => item.series.endsWith('Weekly')),
};
const skyline = chart => ({ ...chart, kind: 'skyline' });

const nearby = [
  [chartOf('home-antigravity'), 0], [weekly, weekly.items.length - 1], [chartOf('home-claude'), 4],
  [{ ...weekly, id: 'two-accounts', items: weekly.items.slice(0, 2) }, 1],
];

const wide = { ...weekly, id: 'wide-letters', items: weekly.items.slice(0, 3).map((item, i) => ({ ...item, text: ['18,204 of 20,000 credits', '$1,245,310.88', '97%'][i], owner: ['WAREHOUSE.WORKSHOP', 'studio.main.box', 'MMWMMWMMW'][i] })) };

const lantern = (id, label, rows) => [{ id, label, kind: 'deck', items: rows.map(([label, text], i) => ({ id: `${id}-${i}`, label, text })) }, 0];
const totals = lantern('info-kpis', 'Usage totals', [['Total tokens', '14.82B'], ['Estimated cost', '$12,745.95'], ['Active days', '71'], ['Longest streak', '32 days'], ['Cache savings', '$98,310.44']]);
const sessions = lantern('info-recent', 'Recent sessions', [1, 2, 3, 4, 5].map(n => [`Codex · account-center-${n}${n}`, `Dec 2${n} · 8.41M · $11.83`]));
const table = name => JSON.parse(readFileSync(new URL(`../../config/tables/${name}.json`, import.meta.url), 'utf8'));
const services = Object.entries(table('providers').providers), antigravity = new Map(table('antigravity-columns').columns.map(({ key, label }) => [key, label]));
const resetsOf = (accounts, kept) => {
  const groups = services.map(([provider, { label, longLabel }]) => ({ provider, label: longLabel, rows: accounts.filter(account => account.provider.toLowerCase() === label.toLowerCase()) }));
  const lines = groups.flatMap(({ provider, rows }) => rows.flatMap(({ owner, meters }) => meters.map(({ key, label, used }) => ({
    kind: 'line', time: '12:40 AM', provider, who: owner, what: (antigravity.get('cli-' + key) ?? label) + ' limit resets', now: [{ text: `now ${used}% used` }], tip: 'Dec 26, 12:40 AM · in 2d 19h',
  }))));
  return catalogue('analytics', { version: 7, usage: {}, quota: { groups }, agenda: { a: [{ kind: 'day', day: 'Sat, Dec 26', hint: 'in 3 days' }, ...lines] } }, kept).find(({ id }) => id === 'info-agenda');
};
const resets = resetsOf(crowd), keptResets = resetsOf(crowd, true), secondLongest = resets.items.findIndex(({ label }) => label.includes(antigravity.get('cli-3p-5h')));
const bothWeekly = { key: '', label: antigravity.get('cli-gemini-weekly') + ' and ' + antigravity.get('gemini-weekly'), used: 37 };
const oneEach = [...new Map([...crowd].reverse().map(account => [account.provider, account])).values()].filter(({ meters }) => meters.length);
const longest = resetsOf(['Claude', 'Codex', 'Antigravity', 'Cursor', 'Muse Code'].map(provider => oneEach.find(account => account.provider === provider))
  .map(account => ({ ...account, meters: account.provider === 'Antigravity' ? [bothWeekly] : account.meters.slice(-1) })));
const pair = lantern('info-cache', 'Cache details', sessions[0].items.slice(0, 2).map(({ label, text }) => [label, text]));

const covers = catalogue('analytics', { version: 7, usage: {
  head: { scope: 'CLI usage logs · local time (EST) · read ', read: '12m ago', readTip: 'Logs last read Nov 30, 6:58 PM.' },
  scope: ['terminal', 'wallet', 'users', 'layers', 'clock', 'database', 'download', 'info', 'info'].map(icon => ({ icon, text: 'Usage from the programs on every computer, read once a minute. '.repeat(3).trim() })),
} }).find(chart => chart.id === 'info-scope');
const coverage = [0, 5].map(start => [{ ...covers, items: covers.items.slice(start, start + 5) }, 0]);

const holders = owners => homeOf(owners.map((owner, i) => ({ id: 'holder-' + i, provider: 'Claude', owner, status: 'Live', meters: [{ key: 'five_hour', label: '5-hour', fullLabel: '5-hour usage', used: 10 + i }] })));
const limitsOf = owners => {
  const chart = catalogue('home', holders(owners)).find(({ id }) => id === 'home-claude');
  return { ...chart, items: chart.items.filter(({ series }) => series === '5-hour') };
};
const accountsOf = owners => catalogue('analytics', { version: 7, usage: {}, quota: { groups: [{ label: 'Claude', rows: owners.map((owner, i) => ({ id: 'holder-' + i, label: owner, hasValue: true, valueText: String(10 + i) })) }] } }).find(chart => chart.id === 'info-quota');
const crowdedNames = ['lighthouse.keeper@example.com', 'ferry.office@example.com', 'tide.table@example.net', 'old.mill', 'north.pier@example.org', 'lighthouse.keeper@example.org'];
const twins = [limitsOf(crowdedNames), accountsOf(crowdedNames)];

const shares = exhibit('ring'), datedNames = ['claude-opus-5-6-20261104', 'gpt-6.1-codex-max', 'gemini-3.5-pro-preview', 'claude-sonnet-5-6-20261104'];
const longShares = { ...shares, items: shares.items.map((item, i) => ({ ...item, label: datedNames[i] ?? item.label, state: 'partial' })) };
const longestShares = { ...shares, items: shares.items.map(item => ({ ...item, label: datedNames[3] })) };
const cacheRing = { ...shares, id: 'cache', items: shares.items.slice(0, 4).map(({ share, ...item }) => ({ ...item, text: '316,074,274', state: 'partial' })) };

const interval = (id, at, series, text, value) => ({ id, at, end: at + 1, value, text, series, label: `Partial · Dec ${at + 10}, 10:41 PM to 11:41 PM`, state: 'partial' });
const trend = { id: 'trend', kind: 'ribbon', unit: 'USD', max: 100, items: [...Array(12).keys()].flatMap(at => [
  interval(`claude-${at}`, at, 'Claude · studio.main.box', '$1,245.38', 20 + 6 * at), interval(`codex-${at}`, at, 'Codex · north.office', '$98.31', 70 - 5 * at),
]) };
const hours = heatView => ({ ...exhibit('heat'), heatView, items: exhibit('heat').items.map(item => ({ ...item, text: '$1,245.38', state: 'partial' })) });

const worlds = {
  'night city': [[skyline(chartOf('home-antigravity')), 0], [skyline(weekly), weekly.items.length - 1], [skyline(chartOf('home-codex')), chartOf('home-codex').items.length - 1], [skyline(wide), 1], [skyline(twins[0]), 0]],
  farm: [...nearby, [twins[0], 0], [twins[0], 5]],
  'row of lanterns': [totals, sessions, [resets, secondLongest], [resets, secondLongest + 5], [resets, resets.items.length - 1], [keptResets, secondLongest], [longest, 0], [longest, 2], pair, ...coverage, [twins[1], 0], [twins[1], 5]],
  volcano: [[shares, 0], [longShares, 0], [longShares, 1], [longestShares, 0], [cacheRing, 0]],
  Alps: [[trend, 0], [trend, 11], [trend, 22]],
  'lighthouse dial': [[hours('dial'), 0], [hours('dial'), 80]],
  'lighthouse day': [[hours('day'), 80]],
};

for (const [world, charts] of Object.entries(worlds)) for (const [position, glass] of Object.entries({ ...phonePositions, ...windows })) {
  test(`every name, limit and amount in the ${world} is at least 9 points high on the ${position}`, t => {
    proportionalInk(t);
    for (const [chart, chosen] of charts) {
      const look = printed(t, chart, glass, chosen);
      for (const turn of [0, -60, 60]) assertReadable(look({ turn }), { least: 9, size: glass[1], top: glass[1].top, bottom: glass[1].bottom, where: `${chart.id}, turned ${turn}` });
    }
  });
}

const days = (total, state) => ({ ...exhibit('stack'), items: exhibit('stack').items.map(item => ({ ...item, state, stackTotal: total, label: `FRI, DEC ${11 + item.col}, 2026` })) });
const calendars = [[days('$1,245.38', 'partial'), 13], [days('$62.00', 'measured'), 0]];
for (const [position, glass] of Object.entries({ ...phonePositions, ...windows })) {
  test(`every date and total in the canyon is at least 9 points high on the ${position}`, t => {
    proportionalInk(t);
    const turns = glass[0].tabletop === undefined ? [0] : [0, -30, 30, -45, 45, -60, 60];
    for (const [chart, chosen] of calendars) {
      const look = printed(t, chart, glass, chosen);
      for (const turn of turns) assertReadable(look({ turn }), { least: 9, size: glass[1], top: glass[1].top, bottom: glass[1].bottom, where: `${chart.items[0].stackTotal}, turned ${turn}` });
    }
  });
}

for (const [position, glass] of Object.entries(phonePositions).filter(([, [config]]) => config.tabletop === undefined)) {
  test(`turned to the side, every date and total in the canyon stays clear of the controls and close to half its size on the ${position}`, t => {
    proportionalInk(t);
    for (const [chart, chosen] of calendars) {
      const look = printed(t, chart, glass, chosen), straight = Math.min(...look().flatMap(({ lines }) => lines.map(({ points }) => points)));
      for (const turn of [-60, -45, -30, -15, 15, 30, 45, 60]) assertReadable(look({ turn }), { least: .45 * straight, size: glass[1], top: glass[1].top, bottom: glass[1].bottom, where: `${chart.items[0].stackTotal}, turned ${turn}` });
    }
  });
}

for (const [position, glass] of Object.entries(windows)) {
  test(`turned in the ${position}, no rock stands in front of a date or total of the canyon`, t => {
    proportionalInk(t);
    const look = printed(t, calendars[0][0], glass, calendars[0][1]);
    for (const turn of [-75, -60, -45, -30, 0, 30, 45, 60, 75]) {
      const signs = look({ turn, behind: 'Navajo sandstone' });
      assert.equal(signs.length, 9);
      for (const { text, hidden } of signs.flatMap(({ lines }) => lines)) assert.ok(!hidden, `turned ${turn}: a rock stands in front of "${text}"`);
    }
  });
}

const models = ['workshop-pro-88', 'account-5-pro', 'studio-41-max', 'north-3-pro-preview', 'north-3.1-pro-preview-ui', 'studio-5-mini', 'workshop-lite-4', 'harbor-small2', 'harbor-k2-thinking-2', 'account-5.2-high', 'workshop-4-6', 'north-3-flash'];
const spend = ['$12,745.95', '$9,310.44', '$7,204.18', '$4,981.07', '$3,146.52', '$1,704.33', '$786.41', '$262.09', '$52.48', '$22.95', '$9.44', '$0.42'];
const fleet = (priced, [reading] = exhibit('beams').items) => ({ ...exhibit('beams'), items: models.map((label, i) => i < priced
  ? { ...reading, id: `model-${i}`, label, state: 'partial', text: spend[i], value: Number(spend[i].replace(/[$,]/gu, '')) / 130 }
  : { ...reading, id: `model-${i}`, label, state: 'unavailable', text: 'Not priced', value: null }) });
for (const [position, glass] of Object.entries({ ...phonePositions, ...windows })) {
  test(`every name and amount in the harbour is at least 9 points high on the ${position}`, t => {
    proportionalInk(t);
    const turns = glass[0].window && glass[0].tabletop ? [0, -30, 30] : [0];
    for (const priced of [models.length, 6]) for (const chosen of [0, 10]) {
      const look = printed(t, fleet(priced), glass, chosen);
      for (const turn of turns) {
        const signs = look({ turn });
        assert.equal(signs.length, chosen ? 6 : 18);
        assertReadable(signs, { least: 9, size: glass[1], top: glass[1].top, bottom: glass[1].bottom, where: `${priced} models with a price, ${models[chosen]} chosen, turned ${turn}` });
      }
    }
  });
}

test('half folded, a long name in the harbour and the small amounts on its page share the room evenly', t => {
  proportionalInk(t);
  const page = fourth => {
    const chart = fleet(models.length), names = models.toSorted((a, b) => a.length - b.length).slice(0, 9).with(3, fourth);
    return { ...chart, items: [...chart.items.slice(0, 9), ...names.map((label, i) => ({ ...chart.items[0], id: `small-${i}`, label, text: `$0.0${9 - i}`, value: (9 - i) / 1e4 }))] };
  };
  const smallest = fourth => {
    const lines = printed(t, page(fourth), phonePositions['half folded Duo'], 10)().flatMap(sign => sign.lines);
    return [false, true].map(amounts => Math.min(...lines.filter(({ text }) => text.startsWith('Partial') === amounts).map(({ points }) => points)));
  };
  const [name, amount] = smallest('north-3.1-pro-preview-ui'), [, undisturbed] = smallest('north-3-flash');
  assert.ok(Math.abs(name - amount) < .1, `the long name has ${name.toFixed(1)} points, the smallest amount ${amount.toFixed(1)}`);
  assert.ok(Math.min(name, amount) > 7.8, `both are down to ${amount.toFixed(1)} points`);
  assert.ok(undisturbed > 8.9, `beside short names the amounts have ${undisturbed.toFixed(1)} points`);
});

test('the date on a canyon sign of three rows keeps clear of the metal rim', t => {
  proportionalInk(t);
  const [{ sign }] = printed(t, days('$1,245.38', 'partial'), phonePositions['half folded Duo'], 13)(), rim = .026;
  const boards = sign.children.filter(node => node.name === 'Survey label').map(node => node.material.map.image);
  assert.equal(boards.length, 9);
  for (const { height, lines } of boards) {
    const [{ text, y, pixels }] = lines, capital = .72 * pixels;
    assert.equal(lines.length, 3);
    assert.ok(y - capital / 2 - rim * height > .27 * capital, `"${text}" touches the rim`);
  }
});

const chosenLantern = ({ parent }) => parent.scale.x === Math.max(...parent.parent.children.filter(node => node.userData.motionId).map(node => node.scale.x));
for (const [world, charts, whole] of [['farm', nearby], ['row of lanterns', [totals, sessions, [resets, secondLongest], [longest, 2], pair], chosenLantern]]) {
  test(`every line in the ${world} is at least 11 points high when the viewer steps closer on the half folded Duo`, t => {
    proportionalInk(t);
    const glass = phonePositions['half folded Duo'];
    for (const [chart, chosen] of charts) {
      const look = printed(t, chart, glass, chosen);
      for (const turn of [0, -60, 60]) assertReadable(look({ turn, closeup: 1 }), { least: 11, size: glass[1], where: `${chart.id}, close, turned ${turn}`, whole });
    }
  });
}

const lanternsOf = signs => [...new Set(signs.map(({ sign }) => sign))].map(sign => {
  const at = new THREE.Vector3().setFromMatrixPosition(sign.matrixWorld), size = new THREE.Vector3().setFromMatrixScale(sign.matrixWorld).x;
  return { x: at.x, y: at.y, size };
});
test('the chosen lantern is the largest where there is room, and gives its extra size away where longer names need it', t => {
  proportionalInk(t);
  const sizes = (chart, position, chosen) => lanternsOf(printed(t, chart, phonePositions[position], chosen)()).map(({ size }) => size);
  const [chart] = totals, roomy = sizes(chart, 'open Duo', 2), narrow = sizes(resets, 'closed Duo on its side', secondLongest + 2);
  assert.ok(roomy.every((size, i) => i === 2 || size < .7 * roomy[2]), roomy.join(' '));
  assert.ok(narrow[2] < Math.min(narrow[0], narrow[1]), narrow.join(' '));
});

for (const position of ['closed Duo', 'closed Duo on its side', 'iPhone']) {
  test(`the lanterns with the longest names swing without touching each other on the ${position}`, t => {
    proportionalInk(t);
    const look = printed(t, resets, phonePositions[position], secondLongest + 2), paper = { side: 9.94, top: 12.32, bottom: 9.8 };
    for (let clock = 46; clock < 58; clock += .8) {
      const lanterns = lanternsOf(look({ clock }));
      lanterns.forEach((one, i) => lanterns.slice(i + 1).forEach(other => {
        const [high, low] = one.y > other.y ? [one, other] : [other, one];
        assert.ok(Math.abs(one.x - other.x) > paper.side * (one.size + other.size) || high.y - low.y > paper.bottom * high.size + paper.top * low.size, `two lanterns touch at ${clock.toFixed(1)}`);
      }));
    }
  });
}

const rigged = scene => {
  const hemp = scene.getObjectByName('Braided hemp'), stand = hemp.parent, silks = stand.getObjectsByProperty('name', 'Ribbed silk'), part = new THREE.Matrix4();
  const ends = i => {
    hemp.getMatrixAt(i, part);
    return [-.5, .5].map(y => new THREE.Vector3(0, y, 0).applyMatrix4(part));
  };
  const rope = Array.from({ length: 18 }, (_, i) => ends(2 * silks.length + i));
  const [arms, brackets, posts] = [[-18, -16], [-17, -15], [-14, -7]].map(parts => parts.map(i => ends(hemp.count + i)));
  return { stand, silks, hooks: silks.map((_, i) => ends(i)[0]), rope, tips: [rope[0][0], rope.at(-1)[1]], arms, brackets, posts };
};
const postShadows = ({ stand }) => {
  const { supports: { value: { x: c, y: s } }, sockets: { value: socket } } = stand.parent.getObjectByName('Rain polished flagstones').material.uniforms;
  return [-42, 42].map(side => new THREE.Vector3(side * c - s * socket, 0, -side * s - c * socket).applyMatrix4(stand.matrix.clone().invert()));
};
const thickness = 4.7 * .13;
const touches = (stand, silk, [from, to]) => {
  const { position } = silk.geometry.attributes, place = stand.matrixWorld.clone().invert().multiply(silk.matrixWorld), wood = new THREE.Line3(from, to), point = new THREE.Vector3(), near = new THREE.Vector3();
  return Array.from({ length: position.count }, (_, i) => i).some(i => wood.closestPointToPoint(point.fromBufferAttribute(position, i).applyMatrix4(place), true, near).distanceTo(point) < thickness);
};
const meets = (place, [from, to]) => new THREE.Line3(from, to).closestPointToPoint(place, true, new THREE.Vector3()).distanceTo(place) < .05;
const props = ([low, high], post, arm) => meets(low, post) && meets(high, arm) && low.distanceTo(high) > .6 * Math.min(12, arm[0].distanceTo(arm[1]));
for (const [position, glass] of Object.entries(phonePositions)) {
  test(`whichever way the town is turned, every lantern hangs from the rope and swings clear of both posts and their arms on the ${position}`, t => {
    proportionalInk(t);
    const faults = new Set();
    for (const [chart, chosen] of [[resets, secondLongest], totals]) {
      const { scene, show } = posed(t, chart, glass, chosen);
      for (const turn of [0, 60, -60, 120, 180]) for (const [clock, closeup] of [[46, 0], [47.7, 0], [49.4, 0], [46, .5], [46, 1]]) {
        show({ turn, clock, closeup });
        const rig = rigged(scene), { stand, silks, hooks, rope, tips, arms, brackets, posts } = rig, fault = words => faults.add(`${chart.id}, turned ${turn}, ${closeup} close: ${words}`);
        hooks.forEach((hook, i) => {
          const held = rope.find(([from, to]) => from.x <= hook.x && hook.x <= to.x);
          if (!held) fault(`the string of lantern ${i + 1} ends in the air`);
          else if (Math.abs(THREE.MathUtils.mapLinear(hook.x, held[0].x, held[1].x, held[0].y, held[1].y) - hook.y) > .02) fault(`the string of lantern ${i + 1} misses the rope`);
          if ([...posts, ...arms, ...brackets].some(wood => touches(stand, silks[i], wood))) fault(`lantern ${i + 1} swings into a post or its arm`);
        });
        posts.forEach(([foot, top], i) => {
          if (arms[i][0].distanceTo(top) > .1 || arms[i][1].distanceTo(tips[i]) > .1) fault('the rope hangs on no post');
          if (!props(brackets[i], posts[i], arms[i])) fault('an arm sticks out with no bracket under it');
          if (Math.abs(tips[i].x) > 42.01 && !hooks.some(({ x }) => x / tips[i].x > .9)) fault('an arm reaches out with no lantern on it');
          if (postShadows(rig)[i].distanceTo(foot) > 1e-4) fault('a shadow lies beside its post');
        });
      }
    }
    assert.deepEqual([...faults], []);
  });
}
const smallWindow = [laptop, { width: 960, height: 624, top: 61, bottom: 560, bufferWidth: 1920, bufferHeight: 1248 }];
const alongside = ([from, to], steps) => Array.from({ length: steps + 1 }, (_, i) => from.clone().lerp(to, i / steps));
for (const [position, glass] of Object.entries({ ...phonePositions, 'Mac window': windows['Mac window'], 'small Mac window': smallWindow })) {
  test(`however wide the lanterns hang, posts, arms and rope stand clear of houses, trees and garden and of the title and buttons on the ${position}`, t => {
    proportionalInk(t);
    const faults = new Set();
    for (const [chart, chosen] of [[resets, secondLongest], totals]) {
      const { scene, display, size, show, passes } = posed(t, chart, glass, chosen);
      let town;
      for (let turn = -165; turn <= 180; turn += 15) {
        show({ turn });
        const { stand, rope, tips: [tip], arms, brackets, posts } = rigged(scene), eye = stand.worldToLocal(passes()[0].camera.position.clone()), fault = words => faults.add(`${chart.id}, turned ${turn}: ${words}`);
        const heights = parts => parts.flatMap(part => alongside(part, 20)).map(place => display(stand.localToWorld(place))).filter(([x]) => x >= 0 && x <= 1).map(([, y]) => y * size.height);
        town ??= solidScenery(stand.parent, ['Braided hemp', 'Ribbed silk', 'Momiji on the wind'], 1.5);
        for (const [name, parts] of Object.entries({ post: posts, arm: [...arms, ...brackets], rope })) {
          const points = parts.flatMap(part => alongside(part, Math.ceil(2 * part[0].distanceTo(part[1])))).map(place => place.applyMatrix4(stand.matrix).toArray()).filter(([, y]) => y > 1.5);
          const { distance, from } = town.distance(new Float32Array(points.flat()), undefined, 2);
          if (distance < thickness) fault(`the ${name} stands in ${from}`);
        }
        for (const [, top] of posts) {
          const above = top.y - tip.y - (eye.y - tip.y) * (top.z - tip.z) / (eye.z - tip.z);
          if (Math.abs(above) > .1) fault(`a post ends ${above.toFixed(1)} above the rope in the picture`);
        }
        const wood = heights([...arms, ...brackets]);
        if (Math.min(...wood) < Math.min(...heights(rope)) - 1) fault('an arm rises over the rope to the buttons');
        if (Math.max(...wood) > size.bottom) fault('an arm hangs down to the title');
      }
    }
    assert.deepEqual([...faults], []);
  });
}
test('the posts stand beside the lanterns and carry the rope themselves while the row fits between them', t => {
  proportionalInk(t);
  const [chart, chosen] = totals, { scene, show } = posed(t, chart, phonePositions['open Duo'], chosen);
  for (const turn of [0, 30, 180]) {
    show({ turn });
    const { tips, arms, posts } = rigged(scene);
    assert.deepEqual(posts.map(([{ x, y, z }]) => [x, y, Math.abs(z)]), [[-42, 0, 0], [42, 0, 0]]);
    tips.forEach((tip, i) => assert.ok(tip.distanceTo(posts[i][1]) < .1 && arms[i][0].distanceTo(arms[i][1]) < .1));
  }
});

test('a lantern saves rows only while its letters stay large enough', () => {
  const split = ({ label, text }) => shareOut([[label, 3.28], [text, 5.2]].map(([words, most]) => ({ words, most, size: .84 })), 15.7, 12.7);
  const smallest = parts => Math.min(...parts.map(({ letters }) => letters));
  assert.ok(smallest(split(longest.items[2])) > 1.1);
  assert.deepEqual(split({ label: 'Input cost', text: '$253.57' }).map(({ rows }) => rows), [1, 1]);
});

test('a lantern with a whole paragraph stays on the glass and leaves its neighbours readable', t => {
  proportionalInk(t);
  const paragraph = 'Usage from the programs on every computer, read once a minute. '.repeat(7).trim();
  const [chart] = lantern('info-scope', 'What this page covers', [['Coverage', paragraph], ...totals[0].items.slice(1).map(({ label, text }) => [label, text])]);
  for (const chosen of [0, 1]) for (const [position, glass] of Object.entries(phonePositions)) {
    const signs = printed(t, chart, glass, chosen)(), view = { size: glass[1], top: glass[1].top, bottom: glass[1].bottom, where: `${position}, ${chosen} chosen` };
    assertReadable(signs, { least: 0, ...view });
    assertReadable(signs.filter(({ sign }) => sign.children.every(node => !node.userData.text?.startsWith('Usage from'))), { least: 9, ...view });
  }
});

test('the farm paints names on the light half of a board and amounts on the dark half, however many rows they take', t => {
  proportionalInk(t);
  const rows = new Set();
  for (const [chart, chosen] of nearby) for (const { sign, lines } of printed(t, chart, phonePositions.iPhone, chosen)()) {
    const { position, enamel } = sign.getObjectByName('Enamel nameplate').geometry.attributes;
    const heights = [...Array(position.count).keys()].map(i => [enamel.getY(i), position.getY(i)]).sort((a, b) => a[0] - b[0]);
    const above = heights.findIndex(([painted]) => painted > -.27), [[, dark], [, light]] = [heights[above - 1], heights[above]];
    const words = sign.children.find(node => node.material.map?.image.lines[0].text === lines[0].text);
    const top = words.position.y + words.geometry.parameters.height / 2, bottom = words.position.y - words.geometry.parameters.height / 2;
    const middle = (dark + light) / 2, name = words === sign.children[1];
    assert.ok(name ? bottom > middle && top < heights.at(-1)[1] : top < middle && bottom > heights[0][1], `"${lines[0].text}" leaves its half`);
    rows.add(lines.length);
  }
  assert.ok(rows.has(1) && Math.max(...rows) >= 3);
});

test('every line of a city sign ends half a letter before the edge of its glass', t => {
  proportionalInk(t);
  for (const [chart, chosen] of worlds['night city']) for (const { sign } of printed(t, chart, phonePositions['half folded Duo'], chosen)()) {
    const edge = sign.getObjectByName('Rain glass').geometry.parameters.width / 2;
    for (const { geometry, material: { map } } of sign.children.filter(node => node.material.map?.image.lines)) {
      const unit = geometry.parameters.width / map.image.width;
      for (const { text, width, pixels } of map.image.lines) assert.ok(edge - width * unit / 2 > .28 * pixels * unit, `"${text}" touches the edge`);
    }
  }
});

const namesOnSigns = (t, chart) => {
  const names = {};
  for (let first = 0; first < chart.items.length; first += pageOf(chart, chart.items[first].id).items.length) {
    const words = new Map();
    for (const { sign, lines } of printed(t, chart, phonePositions.iPhone, first)()) words.set(sign, [...words.get(sign) ?? [], ...lines.map(({ text }) => text)]);
    for (const texts of words.values()) names[texts.find(text => text.endsWith('%'))] = texts.filter(text => !text.endsWith('%')).join('\n').replace(/\n@/gu, '@').split(/ · |\n/u).filter(word => word !== 'Claude' && word !== '5-hour').join(' · ');
  }
  return Object.values(names);
};
const signed = { 'the farm': limitsOf, 'the night city': owners => skyline(limitsOf(owners)), 'the row of lanterns': accountsOf };
for (const [world, chartFor] of Object.entries(signed)) {
  test(`an account keeps one name of its own on every page of ${world}`, t => {
    proportionalInk(t);
    const between = ['lee@example.com', 'kim@example.com', 'sam@example.com', 'ann@example.com'], short = ['lee', 'kim', 'sam', 'ann'];
    const named = (first, last) => namesOnSigns(t, chartFor([first, ...between, last]));
    assert.deepEqual(named('pat@example.com', 'pat@example.org'), ['pat@example.com', ...short, 'pat@example.org']);
    assert.deepEqual(named('pat@example.com', 'pat@example.com'), ['1 · pat', ...short, '2 · pat']);
    assert.deepEqual(named('pat@example.com', 'joe@example.org'), ['pat', ...short, 'joe']);
  });
}

for (const [accounts, chart] of Object.entries({ 'a crowd of accounts': resets, 'one address at every service': resetsOf(oneEach.map(account => ({ ...account, owner: 'pat@example.com' }))) })) {
  test(`with ${accounts} an upcoming reset has the same name on its sign, its card and in the list, and shares it with no other account`, () => {
    const words = (...texts) => texts.filter(Boolean).join(' · ').split(' · ').map(word => word.split('@')[0]).sort().join(' · ');
    const listed = new Map(listing(chart).groups.flatMap(({ title, rows }) => rows.map(({ item, name }) => [item, words(title, name)])));
    const signs = signNames(chart), holders = new Map();
    chart.items.forEach((item, i) => {
      const sign = signs[i].title, card = plate(chart, item), [, [service, owner]] = JSON.parse(item.id), holder = service + ' ' + owner;
      assert.equal(holders.get(sign) ?? holder, holder, `"${sign}" names two accounts`);
      holders.set(sign, holder);
      assert.equal(words(card.name, card.about), words(sign));
      assert.equal(listed.get(item), words(sign));
    });
  });
}

test('every limit of an account carries the same number, and equal limits of one account are counted instead', () => {
  const reading = (accountId, series, provider = 'Claude') => ({ id: accountId + series, accountId, owner: 'pat@example.com', provider, series, label: 'pat@example.com · ' + series });
  const said = items => signNames({ items, label: 'Every limit' }).map(({ name, window }) => [name, window]);
  assert.deepEqual(said([reading('a', '5-hour'), reading('a', 'Weekly'), reading('b', 'Weekly')]), [['1 · pat', 'Claude · 5-hour'], ['1 · pat', 'Claude · Weekly'], ['2 · pat', 'Claude · Weekly']]);
  assert.deepEqual(said([reading('a', 'Weekly'), reading('b', 'Weekly', 'Codex')]), [['pat', 'Claude · Weekly'], ['pat', 'Codex · Weekly']]);
  assert.deepEqual(said([reading('a', 'Monthly'), reading('a', 'Monthly')]), [['pat', '1 · Claude · Monthly'], ['pat', '2 · Claude · Monthly']]);
});

test('the signs beside the chosen share say Partial or Cached exactly when their own reading is', t => {
  proportionalInk(t);
  const said = (...states) => printed(t, { ...shares, items: shares.items.map((item, i) => ({ ...item, state: states[i] ?? 'measured' })) }, phonePositions.iPhone)()
    .flatMap(({ lines }) => lines.map(({ text }) => text)).filter(text => text.endsWith('%'));
  assert.deepEqual(said('measured', 'partial', 'cached'), ['41%', 'Partial 22%', 'Cached 13%']);
  assert.deepEqual(said('partial'), ['41%', '22%', '13%']);
});

const platesOf = ([{ sign }]) => {
  let root = sign;
  while (root.parent) root = root.parent;
  return root.getObjectByName('Lagoon callouts').material.uniforms.panels.value.filter(plate => plate.z);
};
const evenShares = { ...longShares, items: longShares.items.slice(0, 5).map(item => ({ ...item, value: 20, share: '20.0%' })) };
for (const position of ['closed Duo on its side', 'iPhone']) {
  test(`the plates of the volcano stay readable, whole and apart on the ${position}, however far the island is turned`, t => {
    proportionalInk(t);
    const glass = phonePositions[position];
    for (const [chart, chosen] of [[shares, 0], [longShares, 1], [longestShares, 0], [evenShares, 2]]) {
      const look = printed(t, chart, glass, chosen);
      for (let turn = -180; turn < 180; turn += 15) {
        const signs = look({ turn }), where = `${chart.items[chosen].label}, turned ${turn}`;
        assertReadable(signs, { least: 9, size: glass[1], top: glass[1].top, bottom: glass[1].bottom, where });
        const plates = platesOf(signs);
        assert.equal(plates.length, 3, where);
        plates.forEach((one, i) => plates.slice(i + 1).forEach(other => assert.ok(Math.abs(one.x - other.x) >= one.z + other.z || Math.abs(one.y - other.y) >= one.w + other.w, `${where}: a plate lies on another`)));
      }
    }
  });
}

test('the half folded Duo fits the signs of the volcano on its two panes by size, so they keep their distance from the crater', t => {
  proportionalInk(t);
  const look = printed(t, shares, phonePositions['half folded Duo']), { x: distance } = signFrame(new THREE.Vector3(0, 0, 1), new THREE.Vector3(), new THREE.Vector3(), new THREE.Vector2());
  const farthest = Math.max(...Array.from({ length: 24 }, (_, i) => platesOf(look({ turn: 15 * i })).map(({ x }) => Math.abs(x))).flat());
  assert.ok(farthest > .99 * distance, `${farthest.toFixed(1)} of ${distance}`);
});

test('a sign leaves out what the title of its chart already says, and nothing else', () => {
  const named = signNames;
  assert.deepEqual(named(chartOf('home-claude')).slice(0, 3).map(sign => sign.window), ['5-hour', 'Weekly', 'Fable']);
  assert.deepEqual(named(chartOf('home-antigravity')).slice(1, 3).map(sign => sign.window), ['Gemini Models · Weekly', 'Claude and GPT models · 5-hour']);
  assert.ok(named(weekly).some(sign => sign.window === 'Antigravity · Gemini Models'));
  assert.ok(named(weekly).every(sign => !/weekly/iu.test(sign.window)));
  assert.ok(named(chartOf('home-cards')).some(sign => sign.name === 'Cursor' && sign.window === 'Included'));
  const bare = signNames({ items: chartOf('home-claude').items });
  assert.ok(bare.every((sign, i) => sign.window === 'Claude · ' + chartOf('home-claude').items[i].series));
});

test('a reading without an account keeps its own label, behind its provider unless the chart or the label says it', () => {
  const said = (item, label) => signNames({ items: [item], label }).map(({ name, window }) => [name, window])[0];
  assert.deepEqual(said({ label: 'Hours billed', series: 'Numeric series' }, 'Every limit'), ['Hours billed', '']);
  assert.deepEqual(said({ label: '5-hour', provider: 'Claude' }, 'Every limit'), ['Claude · 5-hour', '']);
  assert.deepEqual(said({ label: '5-hour', provider: 'Claude' }, 'Claude limits'), ['5-hour', '']);
  assert.deepEqual(said({ label: 'Claude 5-hour', provider: 'Claude' }, 'Every limit'), ['Claude 5-hour', '']);
});

test('a name loses its mail domain only while no other name reads the same', () => {
  const titles = labels => signNames({ items: labels.map(label => ({ label })) }).map(({ title }) => title);
  const same = ['studio@example.com · 5-hour', 'studio@example.org · 5-hour', 'office@example.com · 5-hour'];
  assert.deepEqual(titles(same), [same[0], same[1], 'office · 5-hour']);
  assert.deepEqual(titles([same[0], same[2], 'Account 4 · 5-hour']), ['studio · 5-hour', 'office · 5-hour', 'Account 4 · 5-hour']);
  assert.deepEqual(titles([same[0], 'studio@example.org · Weekly', 'Studio']), [same[0], 'studio@example.org · Weekly', 'Studio']);
  assert.deepEqual(titles(['@handle', 'mail @ home', 'model@2']), ['@handle', 'mail @ home', 'model@2']);
});

test('long words wrap into the fewest rows, at a separator first, and lose no letter', () => {
  assert.equal(wrapped('Weekly', 17), 'Weekly');
  assert.equal(wrapped('Gemini Models · Weekly', 17), 'Gemini Models\nWeekly');
  assert.equal(wrapped('studio.main.box@example.com', 17), 'studio.main.box\n@example.com');
  assert.equal(wrapped('pat@example.com · 5-hour', 14), 'pat\n@example.com\n5-hour');
  assert.equal(wrapped('pat@example.com · 5-hour', 17), 'pat@example.com\n5-hour');
  assert.equal(wrapped('@workshop.example.com', 14), '@workshop.\nexample.com');
  assert.equal(wrapped('workspace.owner.12345', 17), 'workspace.\nowner.12345');
  assert.equal(wrapped('unbreakableaccountname', 17), 'unbreakableaccountname');
  assert.equal(wrapped('$1,234,567.89', 12), '$1,234,567.89');
  assert.equal(wrapped('Partial $1,234,567.89', 12), 'Partial\n$1,234,567.89');
  assert.equal(wrapped('Account 4 · 5-hour limit resets', 14), 'Account 4\n5-hour limit\nresets');
  assert.equal(wrapped('Today · Tue, Dec 22 · 10:41 PM', 17), 'Today · Tue,\nDec 22 · 10:41 PM');
  const long = 'Antigravity · Claude and GPT models · 5-hour';
  assert.equal(rowsOf(wrapped(long, 17)), 3);
  assert.equal(wrapped(long, 17).replace(/[\s·]/gu, ''), long.replace(/[\s·]/gu, ''));
});
