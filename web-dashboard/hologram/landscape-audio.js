import { gustCycle, sheetTear, fenceHit, railHit, roofHit } from './worlds/farm-clock.js';
import { servicePeriod, brakingAt, closingAt, departingAt } from './worlds/metro-clock.js';
import { tramCycle, tramTrip, tramOffset, cabinTrip, haulSpeed } from './worlds/lift-clock.js';
import { burnerHeat } from './worlds/balloon-clock.js';
import { channel, tugArc, tugHeave, hornAt, hornPeriod } from './worlds/tug-clock.js';
import { bursts, cycle as eruptionCycle, thunderAge } from './worlds/eruption-clock.js';
import { landscapeSpace } from './landscape-space.js';
import { landscapeDuration, landscapeSample } from './landscape-samples.js';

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
    trainSound(from, t, live, 'brakes', brakingAt, .103, train, -.56, .21);
    if (crossed(from, t, closingAt - .58, servicePeriod)) call('platform', .069, train ?? locate(-.68, .18), 1, 0);
    trainSound(from, t, live, 'traction', departingAt, .138, train, -.78, .12);
    const drift = live * sin(1.4 * t + 11 * .17);
    const surge = live * (.5 + .5 * sin(.73 * t + .9));
    hum(.184 + live * .018 * sin(.43 * t));
    rain(.176 + near * .014 + .016 * drift);
    gutter(.148 + .022 * surge);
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
    const fence = soundPan?.[2] ?? locate(.61, -.1);
    const shed = soundPan?.[3] ?? locate(.77, -.13);
    if (crossed(from, t, sheetTear, gustCycle)) call('tin', .075, shed, 1.34, 3);
    if (crossed(from, t, fenceHit, gustCycle)) call('rail', .154 + .021 * near, fence, .79, 2);
    if (crossed(from, t, railHit, gustCycle)) call('rail', .077, fence, 1.23, 2);
    if (crossed(from, t, roofHit, gustCycle)) call('tin', .114 + .017 * near, shed, 1, 3);
    const a = live * wheatForce(t, -7, 13);
    const b = live * wheatForce(t, 7, 13);
    storm(.156 + .038 * (a + b), .36 * waist);
    barn(.158 + .044 * a);
    field(.186 + .064 * b);
    west((.182 + .066 * near) * a, locate(-.68, .32));
    east((.178 + .068 * near) * b, locate(.71, .32));
    buffet(.116 * (a * a + b * b), foot);
  };
}

function ribbon(layer, call, locate, focus) {
  const glacier = layer('glacierCreak', 0, 1);
  const cable = layer('cableSing', -.81, 1);
  const spindrift = layer('spindriftIce', .84, 1);
  const rope = focus('sheaves', 0, 1);
  const frost = focus('spindriftIce', -.42, 1.19);
  const snow = layer('powderThump', 0, 1.48);
  const thump = focus('powderThump', .18, .76);
  return (t, live, near, from, soundPan) => {
    const trip = cabinTrip(t);
    const speed = haulSpeed(t);
    const pan = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(.133 - .95 * trip, .4 + .24 * trip);
    const cabin = Number.isFinite(soundPan?.[1]) ? soundPan[1] : pan;
    const hall = trip < .5;
    if (crossed(from, t, tramTrip - tramOffset, tramCycle / 2)) call('arrival', hall ? .088 : .049, cabin, hall ? 1 : .75, 1);
    rope(live * (.108 + near * .049) * speed * (1 - .37 * trip), pan);
    const front = distance(t, 8.6);
    const gust = live * (1 - smooth((abs(front) - .05) / 1.63));
    const shed = live * smooth((t - front) / 2) * (.59 + .41 * clamp(t / 32));
    glacier(.194 + .038 * gust);
    cable(.148 + .028 * gust);
    spindrift(.158 + .044 * gust);
    frost(live * (.042 + .026 * near) + .088 * gust);
    snow(shed * .136 * burst(front - .31, .22, .69), clamp(front) - .44);
    thump(shed * .156 * burst(front - .89, .13, .32));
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
    magma((.212 + .048 * flare) * room);
    fumarole((.168 + .036 * flare) * room);
    basalt((.138 + .046 * flare) * room);
    const vent = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(-.07, -.72);
    const bolt = Number.isFinite(soundPan?.[1]) ? soundPan[1] : locate(.22, -.72);
    cinders((.096 + .042 * near) * flare, vent);
    if (thunder >= .228 && thunder - .228 < t - from) call('thunderhead', .51, bolt, 1, 1);
    crack(.794 * burst(thunder - .235, .018, .084) + .28 * burst(thunder - .356, .014, .068) + .142 * burst(thunder - .518, .022, .15), bolt);
    roll(.72 * burst(thunder - .25, .063, .76) + .215 * burst(thunder - 1.09, .26, 1.32), .33 * bolt);
    echo(.423 * burst(thunder - .49, .11, .67) + .195 * burst(thunder - 1.53, .17, .94));
    return thunder > 6 ? 1 : 1 + .94 * burst(thunder - .189, .041, .33) + .24 * burst(thunder - .46, .077, .68);
  };
}

function stack(layer, call, locate, focus) {
  const mesa = layer('mesaDraft', .05, 1);
  const arch = layer('archFlute', -.66, 1);
  const scree = layer('screeGrains', .71, 1);
  const dust = focus('screeGrains', .23, .81);
  const flame = focus('burnerJet', -.48, .86);
  const hiss = focus('burnerJet', -.48, 1.54);
  const distant = focus('burnerJet', .12, .62);
  return (t, live, near, from, soundPan) => {
    const breath = clamp(.38 + .42 * sin(t * .61) + .26 * sin(t * 1.47 + .8));
    const gust = live * breath ** 1.35;
    mesa(.176 + .046 * gust);
    arch(.166 + .064 * gust);
    scree(.142 + .056 * gust);
    dust((.094 + near * .042) * gust);
    const fire = live * burnerHeat(t, 0);
    const pan = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(-.49 + .12 * sin(.082 * t + .101 * sin(.32 * t)), -.54);
    flame((.166 + .038 * near) * fire, pan);
    hiss(.116 * fire * fire, pan);
    distant(.094 * live * burnerHeat(t, 1), Number.isFinite(soundPan?.[1]) ? soundPan[1] : locate(.121 + .08 * sin(t * .061), -.84));
    if (crossed(from, t, 3.4, Math.PI / .21)) call('raptor', .071, locate(.64 * sin(t * .21), -.47));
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
    roof(.194 + live * .018 * sin(.67 * t + .7));
    drizzle(.146 - live * .012 * sway);
    chain(live * (.126 + near * .054 + .03 * sway), drip);
    paving(live * (.096 + near * .044 + .024 * sin(1.07 * t + .98)));
    if (crossed(from, t, 4.8, 17.13)) call('bell', .072, temple ?? locate(.47, -.36), 1, 0);
    if (crossed(from, t, 5.53, 34.26)) call('bell', .033, temple ?? locate(.4, -.38), 1.002, 0);
  };
}

function beams(layer, call, locate, focus) {
  const diesel = layer('harborDiesel', 0, 1);
  const quay = layer('quaySlap', .68, 1);
  const rigging = layer('yardRigging', -.68, 1);
  const wake = focus('tugWake', -.52, .94);
  const bow = focus('quaySlap', -.32, 1.32);
  let px, pz;
  const point = { set(x, z) { px = x; pz = z; } };
  return (t, live, near, from, soundPan) => {
    const turn = channel(point, tugArc(t));
    const heave = tugHeave(t);
    const hoist = .5 + .5 * sin(t * .39 + 1.31);
    const pan = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(px / 51, pz / 51);
    const stern = Number.isFinite(soundPan?.[1]) ? soundPan[1] : pan;
    diesel(.184 + live * .022 * turn);
    quay(.156 - live * heave * .36);
    rigging(.162 + live * .028 * (hoist - .5));
    wake(live * (.094 + .062 * turn + .046 * near), stern);
    bow(live * (.082 + .048 * turn - .64 * heave), pan);
    if (crossed(from, t, hornAt, hornPeriod)) call('horn', .124, pan, 1, 0);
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
  let previous;
  return (t, live, near, from, soundPan, levels) => {
    const day = Number.isFinite(levels?.[0]) ? clamp(levels[0]) : previous ?? 0;
    if (live && t > from && previous !== undefined && levels?.[1]) {
      const dawn = levels[1] > 0;
      if (dawn ? previous <= .075 && day > .075 : previous >= .075 && day < .075) call('escapement', .058, -.33, 784 / 1175);
      if ((day >= .5) !== (previous >= .5)) call('escapement', .046, 0, 1175 / 1175);
      if (dawn ? previous <= .925 && day > .925 : previous >= .925 && day < .925) call('escapement', .049, .33, 1568 / 1175);
    }
    previous = day;
    const main = distance(t + 1, 5.6);
    const second = distance(t - 1.65, 5.6);
    const wave = (delay, rise, decay) => live * (burst(main - delay, rise, decay) + .68 * burst(second - delay, rise, decay));
    const impact = Number.isFinite(soundPan?.[0]) ? soundPan[0] : locate(.32, -.15);
    const wash = Number.isFinite(soundPan?.[1]) ? soundPan[1] : locate(.42, -.12);
    atlantic(.218 - .052 * day);
    shingle(.144 + .034 * day);
    spindrift(.138 + .046 * day + (.086 + .034 * day) * wave(.21, .32, .6));
    swell(.183 * wave(-.93, .81, .39), wash * .46);
    crash(.224 * wave(0, .128, .43) + .089 * wave(.29, .11, .39), impact);
    foam((.145 + near * .051 + day * .047) * wave(.34, .22, .78), wash);
    retreat(.116 * wave(.86, .34, .82), wash * .67);
  };
}

const worlds = { skyline, columns, ribbon, ring, stack, deck, beams, heat };
const shelves = {
  skyline: [3400, 3.8],
  columns: [3800, 1.4],
  ribbon: [3850, 3.6],
  ring: [3260, 4.4],
  stack: [3600, 2.2],
  deck: [3450, 3.1],
  beams: [3300, 2.9],
  heat: [3200, 3.4],
};

export function landscapeMix(context, destination, kind) {
  const air = context.createBiquadFilter();
  const [freq, gain] = shelves[kind] ?? [3260, 3.4];
  air.type = 'highshelf';
  air.frequency.value = freq;
  air.gain.value = gain;
  const pressure = kind === 'ring' ? context.createGain() : null;
  air.connect(pressure ?? destination);
  pressure?.connect(destination);
  const bed = landscapeAudio(context, air, kind);
  let level = 1;
  function frame(clock, live, closeup, turn, pan, levels) {
    const accent = bed.frame(clock, live, closeup, turn, pan, levels);
    if (pressure && accent !== undefined && accent !== level) {
      pressure.gain.setTargetAtTime(accent, context.currentTime, accent > level ? .009 : .028);
      level = accent;
    }
  }
  return {
    frame,
    stop() {
      bed.stop();
      pressure?.disconnect();
      air.disconnect();
    },
  };
}

export function landscapeAudio(context, destination, kind) {
  const space = Object.hasOwn(worlds, kind) ? landscapeSpace(context, destination, kind) : null;
  const voices = new Set();
  let stopped = false, now, last, moving, daylight;

  function voice(name, pan, rate, loop, reflected = !loop) {
    const source = context.createBufferSource();
    const volume = context.createGain();
    const stereo = context.createStereoPanner();
    source.buffer = landscapeSample(context, name);
    source.loop = loop;
    source.playbackRate.value = rate;
    volume.gain.value = 0;
    stereo.pan.value = pan;
    source.connect(volume);
    if (reflected) volume.connect(space.input);
    volume.connect(stereo);
    stereo.connect(destination);
    function release() {
      source.onended = null;
      source.disconnect();
      volume.disconnect();
      stereo.disconnect();
      voices.delete(handle);
    }
    const handle = { source, volume, release, stereo };
    voices.add(handle);
    source.onended = release;
    let level = 0;
    handle.set = (gain, position = pan) => {
      if (gain !== level) volume.gain.setTargetAtTime(gain, now, .022);
      if (position !== pan) stereo.pan.setTargetAtTime(position, now, .034);
      level = gain;
      pan = position;
    };
    return handle;
  }

  function layer(name, pan, rate = 1) {
    return voice(name, pan, rate, true).set;
  }

  function focus(name, pan, rate = 1) {
    return voice(name, pan, rate, true, true).set;
  }

  function call(name, gain, pan, rate = 1, anchor, offset = 0) {
    const handle = voice(name, pan, rate, false);
    handle.anchor = anchor;
    const { source, volume } = handle;
    if (offset > 0) volume.gain.setTargetAtTime(gain, now, .003);
    else volume.gain.value = gain;
    source.start(now, offset);
  }

  let cosine = 1, sine = 0;
  const locate = (x, z) => Math.max(-1, Math.min(1, cosine * x + sine * z));
  const update = Object.hasOwn(worlds, kind) ? worlds[kind](layer, call, locate, focus) : null;
  const start = context.currentTime + .005;
  let offset = 0;
  for (const { source } of voices) {
    source.start(start, offset % source.buffer.duration);
    offset += 1.347;
  }

  function frame(seconds, live, closeup = 0, turn = 0, soundPan, levels) {
    if (!update || stopped || !Number.isFinite(seconds)) return;
    const elapsed = seconds - last;
    const light = kind === 'heat' && Number.isFinite(levels?.[0]) ? levels[0] : daylight;
    if (moving === live && (!live ? daylight === light : elapsed >= 0 && elapsed < 1 / 36)) return;
    daylight = light;
    const angle = live && Number.isFinite(turn) ? turn : 0;
    cosine = Math.cos(angle);
    sine = sin(angle);
    now = context.currentTime;
    const seek = moving && (!live || elapsed < 0 || elapsed >= .25);
    const near = clamp(closeup || 0);
    space.mix(now, live, near, seek);
    if (seek) {
      for (const { source, volume } of voices) {
        if (source.loop) continue;
        volume.gain.setTargetAtTime(0, now, .008);
        source.stop(now + .05);
      }
    }
    if (soundPan && live && !seek) {
      for (const { anchor, stereo } of voices) {
        if (anchor !== undefined && Number.isFinite(soundPan[anchor])) stereo.pan.setTargetAtTime(soundPan[anchor], now, .034);
      }
    }
    const from = moving && live && elapsed > 0 && elapsed < .25 ? last : seconds;
    const accent = update(seconds, live ? 1 : 0, near, from, soundPan, levels);
    last = seconds;
    moving = live;
    return accent;
  }

  function stop() {
    if (stopped) return;
    stopped = true;
    space?.stop();
    for (const { source, release } of voices) {
      source.stop();
      release();
    }
  }

  frame(0, false);
  return { frame, stop };
}
