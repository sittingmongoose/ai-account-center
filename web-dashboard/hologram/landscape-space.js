export const reflectionPaths = {
  skyline: [10.9, 18.4, 4230, .23],
  columns: [24.2, 14.8, 2420, .153],
  ribbon: [35.4, 63.6, 2950, .213],
  ring: [27.8, 52.4, 2480, .189],
  stack: [71.5, 39.8, 3550, .272],
  deck: [4.9, 9.5, 4880, .267],
  beams: [29.7, 18.1, 3360, .202],
  heat: [15.7, 36.8, 2810, .169],
};

export function landscapeSpace(context, destination, kind) {
  const [left, right, cutoff, amount] = reflectionPaths[kind];
  const input = context.createBiquadFilter();
  input.type = 'highpass';
  input.frequency.value = 124;
  input.Q.value = -.8;
  const output = context.createGain();
  output.gain.value = 0;
  output.connect(destination);
  const nodes = [input, output];
  const reach = Math.max(left, right);
  function path(metres, side) {
    const delay = context.createDelay(.25);
    delay.delayTime.value = metres / 343;
    const low = context.createBiquadFilter();
    low.type = 'lowpass';
    low.frequency.value = cutoff * (1 - .36 * metres / reach);
    low.Q.value = -1.4;
    const level = context.createGain();
    level.gain.value = amount * (1 - .44 * metres / reach);
    const pan = context.createStereoPanner();
    pan.pan.value = side;
    input.connect(delay);
    delay.connect(low);
    low.connect(level);
    level.connect(pan);
    pan.connect(output);
    nodes.push(delay, low, level, pan);
  }
  path(left, -.86);
  path(right, .81);
  let target = 0, resume = 0;
  return {
    input,
    mix(time, live, near, seek) {
      if (seek) resume = time + reach / 343;
      const next = live && time >= resume ? 1 - .49 * near : 0;
      if (next !== target) output.gain.setTargetAtTime(next, time, next ? .049 : .006);
      target = next;
    },
    stop() {
      for (const node of nodes) node.disconnect();
    },
  };
}
