import { landscapeSample } from './landscape-samples.js';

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

function skyline(layer) {
  const traffic = layer('wind', 0, .81);
  const rain = layer('veil', .72, .92);
  const runoff = layer('wash', -.68);
  const left = layer('drops', -.79);
  const right = layer('drops', .75, .81);
  const tyre = layer('wash', 0, .53);
  const spray = layer('bubbles', 0, 1.4);
  const crossings = [-.65, 6.4, 11.3, 18.2];
  return (t, live, near) => {
    const drift = live * sin(1.4 * t + 11 * .17);
    traffic(.207);
    rain(.15 + near * .012 + .012 * drift);
    runoff(.146);
    left(live * (.074 + near * .038 - .021 * drift));
    right(live * (.069 + near * .041 + .024 * drift));
    let age = 12;
    for (const crossing of crossings) {
      const delta = distance(t - crossing + 31.5 / 5, 24);
      if (abs(delta) < abs(age)) age = delta;
    }
    const pan = 1.54 * clamp(.5 + age * .33) - .77;
    const pass = live / (1 + 2.2 * age * age);
    tyre(.171 * pass, pan);
    const wet = .33 + .67 * smooth((t - 1) / 27);
    spray((.18 + .062 * near) * wet * pass
      * (burst(age + .23, .06, .21) + .8 * burst(age - .227, .06, .26)), pan);
  };
}

function wheatForce(t, x, z) {
  const r = Math.hypot(24 - x, -32 - z);
  const wave = .466 * r + 3.45 * t;
  const front = wave + .92 * sin(.153 * x + .094 * z + .87 * t) + .29 * sin(.426 * x - .258 * z + .51 * t);
  const crest = .5 + .5 * sin(front);
  const pulse = .52 + .48 * sin(.184 * r + 1.293 * t + .099 * z);
  return .12 + .71 * crest * crest * (.61 + .39 * pulse) + .16 * pulse + .064 * sin(2.26 * wave + .34 * x - .23 * z);
}

function columns(layer) {
  const storm = layer('wind', 0, .73);
  const air = layer('wash', -.72, .58);
  const field = layer('veil', .76, .68);
  const west = layer('seeds', -.68, .83);
  const east = layer('seeds', .71);
  const buffet = layer('earth', .21, 1.34);
  return (t, live, near) => {
    const a = live * wheatForce(t, -7, 13);
    const b = live * wheatForce(t, 7, 13);
    storm(.226 + .031 * (a + b));
    air(.14 + .04 * a);
    field(.124 + .068 * b);
    west((.187 + .069 * near) * a);
    east((.184 + .072 * near) * b);
    buffet(.112 * (a * a + b * b));
  };
}

function ribbon(layer) {
  const valley = layer('wind', 0, .91);
  const ridge = layer('hollow', -.81, 1.36);
  const air = layer('wash', .84, 1.22);
  const frost = layer('seeds', -.42, 1.11);
  const snow = layer('veil', 0, .74);
  const thump = layer('wind', .18, 1.73);
  return (t, live, near) => {
    const front = distance(t, 8.6);
    const gust = live * (1 - smooth((abs(front) - .05) / 1.63));
    const shed = live * smooth((t - front) / 2) * (.59 + .41 * clamp(t / 32));
    valley(.229 + .037 * gust);
    ridge(.111 + .016 * gust);
    air(.119 + .041 * gust);
    frost(live * (.038 + .026 * near) + .088 * gust);
    snow(shed * .133 * burst(front - .31, .22, .69), clamp(front) - .44);
    thump(shed * .153 * burst(front - .89, .13, .32));
  };
}

function ring(layer) {
  const magma = layer('earth', 0, 1.26);
  const boil = layer('wind', -.76, 1.53);
  const steam = layer('veil', .83, .48);
  const cinders = layer('bubbles', .37, .67);
  const crack = layer('wash', .28, .81);
  const roll = layer('earth', 0, .82);
  const echo = layer('wind', -.47, .62);
  const eruptions = [0, .78, 1.34, 2.45, 3.06, 4.19, 5.02, 5.64];
  const strikes = [12.3, 37.6, 55.4];
  return (t, live, near) => {
    let flare = 0, thunder = Infinity;
    if (live) {
      for (const launch of eruptions) flare += exp(-12 * distance(t - launch + .03, 6.6) ** 2);
      for (const strike of strikes) thunder = Math.min(thunder, cycle(t - strike, 86));
    }
    magma(.231 + .049 * flare);
    boil(.133 + .029 * flare);
    steam(.121 + .044 * flare);
    cinders((.091 + .039 * near) * flare);
    crack(.216 * burst(thunder - .24, .029, .16) + .084 * burst(thunder - .46, .053, .32));
    roll(.385 * burst(thunder - .25, .096, .92) + .128 * burst(thunder - 1.09, .26, 1.32));
    echo(.227 * burst(thunder - .54, .11, .67) + .124 * burst(thunder - 1.53, .17, .94));
  };
}

function stack(layer, call) {
  const basin = layer('wind', .05, 1.23);
  const arch = layer('hollow', -.66, .81);
  const sand = layer('wash', .71, 1.12);
  const dust = layer('seeds', .23, .68);
  return (t, live, near, from) => {
    const gust = live * (.5 + .33 * sin(t * .82) + .17 * sin(t * 2.13));
    basin(.222 + .037 * gust);
    arch(.117 + .058 * gust);
    sand(.126 + .056 * gust);
    dust((.096 + near * .037) * gust);
    if (crossed(from, t, 3.4, Math.PI / .21)) call('raptor', .071, .64 * sin(t * .21));
  };
}

function deck(layer, call) {
  const alley = layer('wind', .08, 1.84);
  const gutter = layer('wash', -.68, 1.31);
  const drizzle = layer('veil', .66, .74);
  const eaves = layer('stone', -.73);
  const paving = layer('drops', .54, .68);
  return (t, live, near, from) => {
    alley(.211);
    gutter(.146);
    drizzle(.137);
    eaves(live * (.105 + near * .047 + .028 * sin(t - .14 * 9)));
    paving(live * (.092 + near * .044 + .023 * sin(t + .14 * 7)));
    if (crossed(from, t, 4.8, 17.13)) call('bell', .072, .47);
    if (crossed(from, t, 5.53, 34.26)) call('bell', .033, .4, .983);
  };
}

function beams(layer, call) {
  const channel = layer('wind', 0, .88);
  const tide = layer('wash', .68, .77);
  const breeze = layer('veil', -.68, .51);
  const wake = layer('bubbles', -.52, .82);
  const bow = layer('wash', -.32, 1.47);
  const half = 12.8 + Math.PI * 4.65;
  return (t, live, near, from) => {
    const arc = t * 1.89 + 5;
    const bend = clamp((arc % half - 12.8) / 4.65 / Math.PI);
    const turn = sin(Math.PI * bend);
    const heave = .044 * sin(2.07 * t) + .023 * sin(3.43 * t + .47);
    channel(.226);
    tide(.132 - live * heave * .34);
    breeze(.128);
    wake(live * (.088 + .056 * turn + .043 * near));
    bow(live * (.073 + .043 * turn - .61 * heave), -.39 + .26 * (arc % (2 * half) < half ? turn : -turn));
    if (crossed(from, t, (12.8 - 5) / 1.89, 2 * half / 1.89)) call('horn', .124, -.31);
  };
}

function heat(layer) {
  const atlantic = layer('wind', 0, 1.06);
  const crosswind = layer('wash', -.72, .87);
  const spray = layer('veil', .73, .94);
  const swell = layer('earth', -.18, 1.58);
  const crash = layer('wash', .27, .64);
  const foam = layer('bubbles', .53, 1.36);
  const retreat = layer('veil', -.49, .52);
  return (t, live, near) => {
    const main = distance(t + 1, 5.6);
    const second = distance(t - 1.65, 5.6);
    const wave = (delay, rise, decay) => live * (burst(main - delay, rise, decay) + .68 * burst(second - delay, rise, decay));
    atlantic(.218);
    crosswind(.142);
    spray(.143 + .088 * wave(.21, .32, .6));
    swell(.183 * wave(-.93, .81, .39));
    crash(.224 * wave(0, .128, .43) + .089 * wave(.29, .11, .39));
    foam((.145 + near * .051) * wave(.34, .22, .78));
    retreat(.116 * wave(.86, .34, .82));
  };
}

const worlds = { skyline, columns, ribbon, ring, stack, deck, beams, heat };

export function landscapeAudio(context, destination, kind) {
  const voices = new Set();
  let stopped = false, now, last, moving;

  function voice(name, pan, rate, loop) {
    const source = context.createBufferSource();
    const volume = context.createGain();
    const stereo = context.createStereoPanner();
    source.buffer = landscapeSample(context, name);
    source.loop = loop;
    source.playbackRate.value = rate;
    volume.gain.value = 0;
    stereo.pan.value = pan;
    source.connect(volume);
    volume.connect(stereo);
    stereo.connect(destination);
    function release() {
      source.onended = null;
      source.disconnect();
      volume.disconnect();
      stereo.disconnect();
      voices.delete(handle);
    }
    const handle = { source, volume, release };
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

  function call(name, gain, pan, rate = 1) {
    const { source, volume } = voice(name, pan, rate, false);
    volume.gain.value = gain;
    source.start(context.currentTime);
  }

  const update = Object.hasOwn(worlds, kind) ? worlds[kind](layer, call) : null;
  const start = context.currentTime + .005;
  let offset = 0;
  for (const { source } of voices) {
    source.start(start, offset % source.buffer.duration);
    offset += 1.347;
  }

  function frame(seconds, live, closeup = 0) {
    if (!update || stopped || !Number.isFinite(seconds)) return;
    const elapsed = seconds - last;
    if (moving === live && (!live || elapsed >= 0 && elapsed < 1 / 36)) return;
    now = context.currentTime;
    if (moving && (!live || elapsed < 0 || elapsed >= .25)) {
      for (const { source, volume } of voices) {
        if (source.loop) continue;
        volume.gain.setTargetAtTime(0, now, .008);
        source.stop(now + .05);
      }
    }
    const from = moving && live && elapsed > 0 && elapsed < .25 ? last : seconds;
    update(seconds, live ? 1 : 0, clamp(closeup || 0), from);
    last = seconds;
    moving = live;
  }

  function stop() {
    if (stopped) return;
    stopped = true;
    for (const { source, release } of voices) {
      source.stop();
      release();
    }
  }

  frame(0, false);
  return { frame, stop };
}
