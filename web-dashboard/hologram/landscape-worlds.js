import { pilot, courseAt, earshot, firstSwell, followingSwell, centeredWave, followingGain } from './worlds/coast-clock.js';
import { flightPhase, rotorApproach } from './worlds/rescue-clock.js';
import { windFront, windPulse, shedLoad, snowPack } from './worlds/powder-wind.js';
import { driveBy, roadFill } from './worlds/traffic-routes.js';
import { hawkPeriod, nearPass, farPass, hawkPhase, hawkRoute, hawkEffort, wingAngle, wingReach } from './worlds/hawk-clock.js';
import { hoists, hoistPhase, hoistPose, hoistSpeed, dropIn, dropOut } from './worlds/hoist-clock.js';
import { cycle, distance, ramp } from './worlds/motion-phase.js';
import { swiftDistance, lap as swiftLap } from './worlds/swift-clock.js';
import { pumpStroke, pumpX, pumpZ, wheatForce } from './worlds/farm-wind.js';
import { gustCycle, sheetTear, fenceHit, railHit, roofHit } from './worlds/farm-clock.js';
import { nozzles, fountainPeriod, jetGain } from './worlds/fountain-show.js';
import { servicePeriod, brakingAt, openingAt, closingAt, departingAt } from './worlds/metro-clock.js';
import { tramCycle, tramTrip, tramOffset, cabinTrip, haulSpeed } from './worlds/lift-clock.js';
import { HERO_LEAVES } from './worlds/kyoto-maples.js';
import { burnerHeat } from './worlds/balloon-clock.js';
import { channel, tugArc, tugHeave, hornAt, hornPeriod } from './worlds/tug-clock.js';
import { bursts, cycle as eruptionCycle, thunderAge } from './worlds/eruption-clock.js';
import { landscapeDuration } from './landscape-samples.js';

const { sin, abs, exp } = Math;
const clamp = x => Math.min(1, Math.max(0, x));

function crossed(from, to, start, period) {
  return Math.floor((to - start) / period) > Math.floor((from - start) / period);
}

function smooth(x) {
  return ramp(0,1,x);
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
    for (const nozzle of nozzles) {
      const age = cycle(t + nozzle.advance - nozzle.flight, fountainPeriod);
      sprayGain += jetGain(t,nozzle) * burst(age, .16, .46);
    }
    jets(live * (.032 + (.019 + near * .017) * sprayGain), locate(.02, .715));
    hum(.122 + live * .013 * sin(.43 * t));
    rain(.141 + near * .014 + .016 * drift);
    gutter(.107 + .022 * surge);
    left(live * (.076 + near * .038 - .022 * drift));
    right(live * (.072 + near * .042 + .024 * drift));
    const age = driveBy(t);
    const pan = Number.isFinite(soundPan?.[1]) ? soundPan[1] : locate(1.54 * clamp(.5 + age * .33) - .77, .37);
    const pass = live / (1 + 2.2 * age * age);
    tyre(.168 * pass, pan);
    const wet = .33 + .67 * roadFill(t);
    if (Number.isFinite(levels?.[1]) && Number.isFinite(levels[0])) {
      spray((.153 + .085 * near) * live * clamp(levels[1]), Math.max(-1, Math.min(1, levels[0])));
      return;
    }
    spray((.18 + .062 * near) * wet * pass
      * (burst(age + .23, .06, .21) + .8 * burst(age - .227, .06, .26)), pan);
  };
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
      const stroke = pumpStroke(t);
      if (pumpStroke(from) < stroke) call('pump', .137, locate(pumpX / 51, pumpZ / 51), stroke % 2 ? .913 : 1.12);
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
  return (t, live, near, from, soundPan, levels) => {
    const trip = cabinTrip(t);
    const speed = haulSpeed(t);
    const pan = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(.133 - .95 * trip, .4 + .24 * trip);
    const cabin = Number.isFinite(soundPan?.[1]) ? soundPan[1] : pan;
    const hall = trip < .5;
    if (live && crossed(from, t, tramTrip - tramOffset, tramCycle / 2)) call('arrival', hall ? .223 : .162, cabin, hall ? 1 : .75, 1);
    rope(live * (.164 + near * .049) * speed * (1 - .37 * trip), pan);
    const route = flightPhase(t) * 2 * Math.PI;
    const craft = Number.isFinite(soundPan?.[2]) ? soundPan[2] : locate(.94 * sin(route - .315), .69 * Math.cos(route - .315) + .075);
    const approach = Number.isFinite(levels?.[0]) ? clamp(levels[0]) : rotorApproach(t);
    rotor(live * (.018 + (.174 + .054 * near) * approach), craft);
    const front = windFront(t);
    const gust = live * windPulse(front);
    const shed = live * shedLoad(t,front) * (.59 + .41 * snowPack(t));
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
    const flight = hawkPhase(t);
    let hawk = soundPan?.[2];
    if (!Number.isFinite(hawk)) {
      const phase = 2 * Math.PI * hawkRoute(flight) - .529;
      hawk = locate(.853 * sin(phase), .428 * Math.cos(phase));
    }
    const wingbeat = wingReach(wingAngle(2 * Math.PI * flight));
    const effort = hawkEffort(flight);
    wings(live * (.082 + .055 * near) * effort * wingbeat * wingbeat, hawk);
    if (live && crossed(from, t, nearPass * hawkPeriod, hawkPeriod)) call('raptor', .143, hawk, 1, 2);
    if (live && crossed(from, t, farPass * hawkPeriod, hawkPeriod)) call('raptor', .124, hawk, .911, 2);
    if (live && crossed(swiftDistance(from), swiftDistance(t), 27.5, swiftLap)) {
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
  const cranes = hoists.map((hoist, i) => ({
    hoist, anchor: 2+i, move: focus('winch', -.48*hoist.side, i ? 1.13 : .94),
  }));
  const load = {};
  let px, pz;
  const point = { set(x, z) { px = x; pz = z; } };
  return (t, live, near, from, soundPan) => {
    const turn = channel(point, tugArc(t));
    const heave = tugHeave(t);
    let winches = 0;
    for (const {hoist, anchor, move} of cranes) {
      const {period, offset, x, z} = hoist;
      const u = hoistPhase(t,hoist);
      let where = soundPan?.[anchor];
      if (!Number.isFinite(where)) {
        hoistPose(u,hoist,load);
        where = locate((x + load.along * Math.cos(load.yaw)) / 51, (z - load.along * sin(load.yaw)) / 51);
      }
      const speed = hoistSpeed(u);
      move(live * (.176 + near * .057) * speed, where);
      winches += speed;
      if (live && crossed(from, t, (dropIn - offset) * period, period)) call('container', .183, where, anchor === 2 ? 1 : .889, anchor);
      if (live && crossed(from, t, (dropOut - offset) * period, period)) call('container', .219, where, anchor === 2 ? .824 : 1.068, anchor);
    }
    const pan = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(px / 51, pz / 51);
    const stern = Number.isFinite(soundPan?.[1]) ? soundPan[1] : pan;
    diesel(.158 + live * .022 * turn);
    quay(.127 - live * heave * .36);
    rigging(.123 + live * .027 * winches);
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
    const main = centeredWave(t,firstSwell);
    const second = centeredWave(t,followingSwell);
    const wave = (delay, rise, decay) => live * (burst(main - delay, rise, decay) + followingGain * burst(second - delay, rise, decay));
    const impact = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(.32, -.15);
    const wash = Number.isFinite(soundPan?.[1]) ? soundPan[1] : locate(.42, -.12);
    const angle = courseAt(t,pilot);
    const radius = pilot[1] / earshot;
    const px = radius * sin(angle), pz = -radius * Math.cos(angle);
    const boat = Number.isFinite(soundPan?.[2]) ? soundPan[2] : locate(px, pz);
    const depth = Number.isFinite(levels?.[2]) ? levels[2] : pz;
    const proximity = .22 + .78 * smooth((depth + .89) / 1.87);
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
