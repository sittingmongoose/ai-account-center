import { gustCycle, sheetTear, fenceHit, railHit, roofHit } from './worlds/farm-clock.js';
import { nozzles, fountainPeriod } from './worlds/fountain-show.js';
import { servicePeriod, brakingAt, openingAt, closingAt, departingAt } from './worlds/metro-clock.js';
import { tramCycle, tramTrip, tramOffset, cabinTrip, haulSpeed } from './worlds/lift-clock.js';
import { HERO_LEAVES } from './worlds/kyoto-maples.js';
import { burnerHeat } from './worlds/balloon-clock.js';
import { channel, tugArc, tugHeave, hornAt, hornPeriod } from './worlds/tug-clock.js';
import { bursts, cycle as eruptionCycle, thunderAge } from './worlds/eruption-clock.js';
import { landscapeDuration } from './landscape-samples.js';

const { sin, abs, exp } = Math;
const cycle = (t, period) => t - period * Math.floor(t / period);
const distance = (t, period) => cycle(t + period / 2, period) - period / 2;
const clamp = x => Math.min(1, Math.max(0, x));

function crossed(from, to, start, period) {
  return Math.floor((to - start) / period) > Math.floor((from - start) / period);
}

function smooth(x) {
  x = clamp(x);
  return x * x * (3 - 2 * x);
}

function burst(age, rise, decay) {
  return age < 0 ? 0 : smooth(age / rise) * exp(-Math.max(0, age - rise) / decay);
}

function skyline(layer, call, locate, focus) {
  const hum = layer('metroHum', 0, 1);
  const rain = layer('neonRain', .72, 1);
  const gutter = layer('drainGutter', -.68, 1);
  const left = focus('neonRain', -.79, .86);
  const right = focus('drainGutter', .75, 1.16);
  const tyre = focus('tyreSpray', 0, .64);
  const jets = focus('fountain', .02, 1);
  const spray = focus('tyreSpray', 0, 1.18);
  const crossings = [-.65, 6.4, 11.3, 18.2];
  function trainSound(from, t, live, name, start, level, train, x, z) {
    if (!live) return;
    if (from !== t && !crossed(from, t, start, servicePeriod)) return;
    const offset = cycle(t - start, servicePeriod);
    if (offset < landscapeDuration(name)) call(name, level, train ?? locate(x, z), 1, 0, offset);
  }
  return (t, live, near, from, soundPan, levels) => {
    const train = Number.isFinite(soundPan?.[0]) ? soundPan[0] : null;
    trainSound(from, t, live, 'brakes', brakingAt, .306, train, -.56, .21);
    trainSound(from, t, live, 'doors', openingAt, .279, train, -.68, .18);
    trainSound(from, t, live, 'platform', closingAt - .58, .232, train, -.68, .18);
    trainSound(from, t, live, 'traction', departingAt, .251, train, -.78, .12);
    const drift = live * sin(1.4 * t + 11 * .17);
    const surge = live * (.5 + .5 * sin(.73 * t + .9));
    let sprayGain = 0;
    for (const { seed, inner, flight, advance } of nozzles) {
      const intensity = inner ? .9 + .1 * sin(.5 * t + 1) : .66 + .34 * sin(.8 * t - .7853982 * seed);
      sprayGain += intensity * burst(cycle(t + advance - flight, fountainPeriod), .16, .46);
    }
    jets(live * (.032 + (.019 + near * .017) * sprayGain), locate(.02, .715));
    hum(.122 + live * .013 * sin(.43 * t));
    rain(.141 + near * .014 + .016 * drift);
    gutter(.107 + .022 * surge);
    left(live * (.076 + near * .038 - .022 * drift));
    right(live * (.072 + near * .042 + .024 * drift));
    let age = 12;
    for (const crossing of crossings) {
      const delta = distance(t - crossing + 31.5 / 5, 24);
      if (abs(delta) < abs(age)) age = delta;
    }
    const pan = Number.isFinite(soundPan?.[1]) ? soundPan[1] : locate(1.54 * clamp(.5 + age * .33) - .77, .37);
    const pass = live / (1 + 2.2 * age * age);
    tyre(.168 * pass, pan);
    const wet = .33 + .67 * smooth((t - 1) / 27);
    if (Number.isFinite(levels?.[1]) && Number.isFinite(levels[0])) {
      spray((.153 + .085 * near) * live * clamp(levels[1]), Math.max(-1, Math.min(1, levels[0])));
      return;
    }
    spray((.18 + .062 * near) * wet * pass
      * (burst(age + .23, .06, .21) + .8 * burst(age - .227, .06, .26)), pan);
  };
}

function wheatForce(t, x, z) {
  const r = Math.hypot(24 - x, -32 - z);
  const wave = .466 * r + 3.45 * t;
  const lane = (54 * (24 - x) - 37 * (-32 - z)) / r + .061 * r + .47 * t;
  const filament = sin(lane + .72 * sin(.37 * lane - .26 * t));
  const front = wave + .92 * sin(.153 * x + .094 * z + .87 * t) + .35 * filament;
  const crest = .5 + .5 * sin(front);
  const pulse = .52 + .48 * sin(.184 * r + 1.293 * t + .099 * z);
  const u = cycle(t, gustCycle);
  const age = u - 5.9 + .075 * r;
  const gust = smooth((age + .75) / 1.1) * (1 - smooth((age - 1.9) / 2.5)) * (1 - smooth((r - 42) / 26));
  const stream = smooth((filament + .61) / 1.54);
  return Math.min(1.48, .11 + (.58 * crest * crest + .22 * stream) * (.55 + .45 * pulse) + .14 * pulse
    + .051 * sin(2.26 * wave + .34 * x - .23 * z) + .52 * gust * (.8 + .2 * sin(11 * u - .35 * r)));
}

const pumpRadius = Math.hypot(46.3, -48.2);
const pumpLane = (54 * 46.3 - 37 * -48.2) / pumpRadius + .061 * pumpRadius;
const drive = [
  [1.293, 1.05, .184 * pumpRadius + .099 * 16.2],
  [3.45, 1.5, .466 * pumpRadius],
  [2.58, .72, .466 * pumpRadius - (.153 * -22.3 + .094 * 16.2) + Math.PI],
  [.47, .46, pumpLane],
  [.4488, .072, .4],
].map(([frequency, gain, phase]) => {
  const h = phase - Math.atan(frequency * 2.3);
  return [frequency, gain / Math.hypot(1, frequency * 2.3), h, Math.cos(h), sin(h) * 2.3];
});

function crank(time) {
  const t = Math.max(0, time), start = 1 - exp(-t / 2.3);
  let angle = 2 * (t - 2.3 * start);
  for (const [frequency, gain, h, cosine, rise] of drive) {
    angle += gain * ((cosine - Math.cos(frequency * t + h)) / frequency - rise * start);
  }
  return angle * .375 + .7;
}

function columns(layer, call, locate, focus) {
  const storm = layer('funnelDraw', 0, 1);
  const barn = layer('barnTimber', -.72, 1);
  const field = layer('wheatChaff', .76, 1);
  const west = focus('wheatChaff', -.68, .87);
  const east = focus('wheatChaff', .71, 1.13);
  const buffet = focus('twisterFoot', .21, 1);
  return (t, live, near, from, soundPan) => {
    const foot = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(.33, -.57);
    const waist = Number.isFinite(soundPan?.[1]) ? soundPan[1] : 0;
    const fence = Number.isFinite(soundPan?.[2]) ? soundPan[2] : locate(.61, -.1);
    const shed = Number.isFinite(soundPan?.[3]) ? soundPan[3] : locate(.77, -.13);
    if (live && t > from) {
      if (crossed(from, t, sheetTear, gustCycle)) call('tear', .218, shed, 1, 3);
      if (crossed(from, t, fenceHit, gustCycle)) call('rail', .276 + .021 * near, fence, .81, 2);
      if (crossed(from, t, railHit, gustCycle)) call('rail', .152, fence, 1.184, 2);
      if (crossed(from, t, roofHit, gustCycle)) call('tin', .197 + .018 * near, shed, 1, 3);
      const stroke = Math.floor(crank(t) / Math.PI);
      if (Math.floor(crank(from) / Math.PI) < stroke) call('pump', .137, locate(-22.3 / 51, 16.2 / 51), stroke % 2 ? .913 : 1.12);
    }
    const a = live * wheatForce(t, -7, 13);
    const b = live * wheatForce(t, 7, 13);
    storm(.156 + .038 * (a + b), .36 * waist);
    barn(.142 + .033 * a);
    field(.097 + .027 * b);
    west((.121 + .053 * near) * a, locate(-.68, .32));
    east((.124 + .046 * near) * b, locate(.71, .32));
    buffet(.099 * (a * a + b * b), foot);
  };
}

function ribbon(layer, call, locate, focus) {
  const glacier = layer('glacierCreak', 0, 1);
  const cable = layer('cableSing', -.81, 1);
  const spindrift = layer('spindriftIce', .84, 1);
  const rope = focus('sheaves', 0, 1);
  const rotor = focus('rotor', -.34, 1);
  const frost = focus('spindriftIce', -.42, 1.19);
  const snow = layer('powderThump', 0, 1.48);
  const thump = focus('powderThump', .18, .76);
  return (t, live, near, from, soundPan) => {
    const trip = cabinTrip(t);
    const speed = haulSpeed(t);
    const pan = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(.133 - .95 * trip, .4 + .24 * trip);
    const cabin = Number.isFinite(soundPan?.[1]) ? soundPan[1] : pan;
    const hall = trip < .5;
    if (live && crossed(from, t, tramTrip - tramOffset, tramCycle / 2)) call('arrival', hall ? .223 : .162, cabin, hall ? 1 : .75, 1);
    rope(live * (.164 + near * .049) * speed * (1 - .37 * trip), pan);
    const a = (t / 42 - .18) * 2 * Math.PI;
    const route = .097 * 2 * Math.PI + a - .59 * sin(a) - .142 * sin(2 * a) - .027 * sin(3 * a);
    const x = .94 * sin(route - .315), z = .69 * Math.cos(route - .315) + .075;
    const craft = Number.isFinite(soundPan?.[2]) ? soundPan[2] : locate(x, z);
    const approach = smooth((z + .42) / 1.177) ** 1.65;
    rotor(live * (.018 + (.174 + .054 * near) * approach), craft);
    const front = distance(t, 8.6);
    const gust = live * (1 - smooth((abs(front) - .05) / 1.63));
    const shed = live * smooth((t - front) / 2) * (.59 + .41 * clamp(t / 32));
    glacier(.178 + .038 * gust);
    cable(.116 + .028 * gust);
    spindrift(.131 + .044 * gust);
    frost(live * (.042 + .026 * near) + .088 * gust);
    snow(shed * .136 * burst(front - .31, .22, .69), clamp(front) - .44);
    thump(shed * .224 * burst(front - .89, .13, .32));
  };
}

function ring(layer, call, locate, focus) {
  const magma = layer('magmaVent', 0, 1);
  const fumarole = layer('fumaroleJet', -.76, 1);
  const basalt = layer('basaltCrackle', .83, 1);
  const cinders = focus('basaltCrackle', .37, .79);
  const crack = focus('boltRip', .28, 1.08);
  const roll = layer('magmaVent', 0, .68);
  const echo = layer('boltRip', -.47, .58);
  return (t, live, near, from, soundPan) => {
    let flare = 0, thunder = Infinity;
    if (live) {
      for (const launch of bursts) flare += exp(-12 * distance(t - launch + .03, eruptionCycle) ** 2);
      thunder = thunderAge(t);
    }
    const room = 1 - .41 * burst(thunder - .148, .079, .25);
    magma((.156 + .042 * flare) * room);
    fumarole((.108 + .041 * flare) * room);
    basalt((.106 + .032 * flare) * room);
    const vent = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(-.07, -.72);
    const bolt = Number.isFinite(soundPan?.[1]) ? soundPan[1] : locate(.22, -.72);
    cinders((.119 + .048 * near) * flare, vent);
    if (live && t > from) {
      for (let i = 0; i < bursts.length; i++) {
        if (crossed(from, t, bursts[i], eruptionCycle)) {
          const weight = i === 0 || i === 3 || i === 5 ? .206 : .103;
          call('ventBurst', weight + .028 * near, vent, .836 + .041 * i, 0);
        }
      }
    }
    if (thunder >= .228 && thunder - .228 < t - from) call('thunderhead', .361, bolt, 1, 1);
    crack(.292 * burst(thunder - .235, .018, .084) + .164 * burst(thunder - .356, .014, .068) + .142 * burst(thunder - .518, .022, .15), bolt);
    roll(.254 * burst(thunder - .25, .063, .76) + .215 * burst(thunder - 1.09, .26, 1.32), .33 * bolt);
    echo(.168 * burst(thunder - .49, .11, .67) + .195 * burst(thunder - 1.53, .17, .94));
    return thunder > 6 ? 1 : 1 + .242 * burst(thunder - .189, .041, .33) + .113 * burst(thunder - .46, .077, .68);
  };
}

function stack(layer, call, locate, focus) {
  const mesa = layer('mesaDraft', .05, 1);
  const arch = layer('archFlute', -.66, 1);
  const scree = layer('screeGrains', .71, 1);
  const dust = focus('screeGrains', .23, .81);
  const wings = focus('feathers', 0, 1);
  const flame = focus('burnerJet', -.48, .86);
  const hiss = focus('burnerJet', -.48, 1.54);
  const distant = focus('burnerJet', .12, .62);
  return (t, live, near, from, soundPan) => {
    const breath = clamp(.38 + .42 * sin(t * .61) + .26 * sin(t * 1.47 + .8));
    const gust = live * breath ** 1.35;
    mesa(.149 + .046 * gust);
    arch(.133 + .057 * gust);
    scree(.137 + .058 * gust);
    dust((.057 + near * .038) * gust);
    const fire = live * burnerHeat(t, 0);
    const pan = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(-.49 + .12 * sin(.082 * t + .101 * sin(.32 * t)), -.54);
    flame((.284 + .053 * near) * fire, pan);
    hiss(.092 * fire * fire, pan);
    distant(.146 * live * burnerHeat(t, 1), Number.isFinite(soundPan?.[1]) ? soundPan[1] : locate(.121 + .08 * sin(t * .061), -.84));
    const flight = cycle(t, 66) / 66;
    const arc = 2 * Math.PI * flight;
    const phase = arc + 2 * Math.PI * (.0605 * (sin(arc - .82) + .7311) + .0119 * (sin(2 * arc - 1.63) + .9982));
    const hawk = Number.isFinite(soundPan?.[2]) ? soundPan[2] : locate(.853 * sin(phase - .529), .428 * Math.cos(phase - .529));
    const wingbeat = .5 + .5 * sin(174 * arc - .45);
    const effort = smooth(1 - abs(flight - .3) / .14) + .6 * smooth(1 - abs(flight - .721) / .058);
    wings(live * (.082 + .055 * near) * effort * wingbeat * wingbeat, hawk);
    if (live && crossed(from, t, .088 * 66, 66)) call('raptor', .143, hawk, 1, 2);
    if (live && crossed(from, t, .631 * 66, 66)) call('raptor', .124, hawk, .911, 2);
    const swift = time => time * 3.54 + .198 * sin(.51) + .49 * sin(time * .885);
    if (live && crossed(swift(from), swift(t), 27.5, 76.2005831094749)) {
      call('swifts', .132, locate(-.323, -.581), 1);
    }
  };
}

function deck(layer, call, locate, focus) {
  const alley = layer('alleyStill', .08, 1);
  const roof = layer('ceramicRoof', -.68, 1);
  const drizzle = layer('silkDrizzle', .66, 1);
  const chain = focus('rainChain', -.73, 1);
  const paving = focus('ceramicRoof', .54, 1.29);
  return (t, live, near, from, soundPan) => {
    const temple = Number.isFinite(soundPan?.[0]) ? soundPan[0] : null;
    const drip = Number.isFinite(soundPan?.[1]) ? soundPan[1] : -.73;
    const sway = live * sin(.87 * t - 1.26);
    alley(.152 + live * .014 * sin(.49 * t));
    roof(.124 + live * .018 * sin(.67 * t + .7));
    drizzle(.122 - live * .012 * sway);
    chain(live * (.132 + near * .054 + .03 * sway), drip);
    paving(live * (.096 + near * .044 + .024 * sin(1.07 * t + .98)));
    if (!live || from === t) return;
    for (let i = 0; i < HERO_LEAVES.length; i++) {
      const [,,,x,,z,period,phase,landing] = HERO_LEAVES[i];
      if (crossed(from, t, (landing - phase) * period, period)) {
        const gain = (.083 + .041 * near) / (1 + .017 * Math.hypot(x, z));
        call('mapleDrop', gain, locate(x / 33, z / 42), .861 + .063 * i);
      }
    }
    if (crossed(from, t, 4.8, 17.13)) call('bell', .167, temple ?? locate(.47, -.36), 1, 0);
    if (crossed(from, t, 5.53, 34.26)) call('bell', .047, temple ?? locate(.4, -.38), 1.002, 0);
  };
}

function beams(layer, call, locate, focus) {
  const diesel = layer('harborDiesel', 0, 1);
  const quay = layer('quaySlap', .68, 1);
  const rigging = layer('yardRigging', -.68, 1);
  const wake = focus('tugWake', -.52, .94);
  const bow = focus('quaySlap', -.32, 1.32);
  const cranes = [
    [17.9, .02, -24.7, 2, focus('winch', -.48, .94)],
    [19.7, .39, 24.7, 3, focus('winch', .48, 1.13)]
  ];
  let px, pz;
  const point = { set(x, z) { px = x; pz = z; } };
  return (t, live, near, from, soundPan) => {
    const turn = channel(point, tugArc(t));
    const heave = tugHeave(t);
    let hoist = 0;
    for (const [period, offset, x, anchor, move] of cranes) {
      const u = cycle(t / period + offset, 1);
      const travel = smooth((u - .16) / .22) - smooth((u - .62) / .22);
      const spot = x - Math.sign(x) * (11.43 - 6.7 * travel);
      const where = Number.isFinite(soundPan?.[anchor]) ? soundPan[anchor] : locate(spot / 51, -29.87 / 51);
      const phase = u < .55 ? (u - .13) / .27 : (u - .62) / .24;
      const speed = sin(Math.PI * clamp(phase)) ** 2;
      move(live * (.176 + near * .057) * speed, where);
      hoist += speed;
      if (live && crossed(from, t, (.4 - offset) * period, period)) call('container', .183, where, anchor === 2 ? 1 : .889, anchor);
      if (live && crossed(from, t, (.86 - offset) * period, period)) call('container', .219, where, anchor === 2 ? .824 : 1.068, anchor);
    }
    const pan = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(px / 51, pz / 51);
    const stern = Number.isFinite(soundPan?.[1]) ? soundPan[1] : pan;
    diesel(.158 + live * .022 * turn);
    quay(.127 - live * heave * .36);
    rigging(.123 + live * .027 * hoist);
    wake(live * (.128 + .062 * turn + .046 * near), stern);
    bow(live * (.082 + .048 * turn - .64 * heave), pan);
    if (live && crossed(from, t, hornAt, hornPeriod)) call('horn', .251, pan, 1, 0);
  };
}

function heat(layer, call, locate, focus) {
  const atlantic = layer('oceanTrough', 0, 1);
  const shingle = layer('shingleWash', -.72, 1);
  const spindrift = layer('saltSpindrift', .73, 1);
  const swell = layer('oceanTrough', -.18, 1.36);
  const crash = focus('breakerCrash', .27, 1);
  const foam = focus('brineFoam', .53, 1);
  const retreat = focus('shingleWash', -.49, .82);
  const vessel = focus('pilotHull', -.84, 1);
  let previous;
  return (t, live, near, from, soundPan, levels) => {
    const day = Number.isFinite(levels?.[0]) ? clamp(levels[0]) : previous ?? 0;
    if (live && t > from && previous !== undefined && levels?.[1]) {
      const dawn = levels[1] > 0;
      if (dawn ? previous <= .075 && day > .075 : previous >= .075 && day < .075) call('escapement', .143, -.33, 784 / 1175);
      if ((day >= .5) !== (previous >= .5)) call('escapement', .079, 0, 1175 / 1175);
      if (dawn ? previous <= .925 && day > .925 : previous >= .925 && day < .925) call('escapement', .093, .33, 1568 / 1175);
    }
    previous = day;
    const main = distance(t + 1, 5.6);
    const second = distance(t - 1.65, 5.6);
    const wave = (delay, rise, decay) => live * (burst(main - delay, rise, decay) + .68 * burst(second - delay, rise, decay));
    const impact = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(.32, -.15);
    const wash = Number.isFinite(soundPan?.[1]) ? soundPan[1] : locate(.42, -.12);
    const angle = 4.16 + t * .019 * 1.91;
    const px = .971 * sin(angle), pz = -.971 * Math.cos(angle);
    const boat = Number.isFinite(soundPan?.[2]) ? soundPan[2] : locate(px, pz);
    const proximity = .22 + .78 * smooth((pz + .89) / 1.87);
    vessel(live * (.163 + .082 * near + .038 * sin(t * 2.12)) * proximity, boat);
    atlantic(.17 - .052 * day);
    shingle(.103 + .027 * day);
    spindrift(.114 + .039 * day + (.086 + .034 * day) * wave(.21, .32, .6));
    swell(.183 * wave(-.93, .81, .39), wash * .46);
    crash(.294 * wave(0, .128, .43) + .089 * wave(.29, .11, .39), impact);
    foam((.145 + near * .051 + day * .047) * wave(.34, .22, .78), wash);
    retreat(.116 * wave(.86, .34, .82), wash * .67);
  };
}

export const worlds = { skyline, columns, ribbon, ring, stack, deck, beams, heat };
