const movement = {
  tap: [.32, .26],
  grab: [.26, .05],
  on: [-.19, .22, 0],
  chart: [-.78, -.48, .08, .68, .49],
  replay: [-.38, .5, -.36, .21, -.06, 0],
  style: [-.29, .32, .05],
  spin: [-.75, .84, -.77, .69, -.42, .21, 0],
  expand: [.02, .42, .88],
  collapse: [.88, .39, .02],
};

const gains = { tap: 1, grab: .86, style: .85, on: .92, spin: .74, chart: .87, replay: .82, expand: .72, collapse: .72 };
const contact = { ribbon: .69, stack: .81 };

export function cuePattern(kind, name) {
  if (!Object.hasOwn(movement, name)) return;
  const pair = name === 'expand' || name === 'collapse';
  const gain = name === 'tap' ? contact[kind] ?? gains.tap : gains[name];
  return { pair, gain, path: movement[name] };
}

export function playCue(context, destination, bank, name, when, direction = 1, kind = 'skyline', finished) {
  const clip = bank.clips.get(kind + '-' + name);
  const pattern = cuePattern(kind, name);
  if (!clip || !pattern) return;
  const { pair, gain, path } = pattern;
  const gate = context.createGain();
  gate.gain.value = gain;
  gate.connect(destination);
  const voices = new Set();
  let closing = false;
  function cancel() {
    if (closing || !voices.size) return;
    closing = true;
    const now = context.currentTime;
    gate.gain.setTargetAtTime(0, now, .00125);
    for (const source of voices) source.stop(now + .008);
  }
  function play(side, delay) {
    const source = context.createBufferSource();
    const pan = context.createStereoPanner();
    source.connect(pan);
    pan.connect(gate);
    const at = when + delay;
    pan.pan.setValueAtTime(side * path[0], at);
    for (let i = 1; i < path.length; i++) {
      pan.pan.linearRampToValueAtTime(side * path[i], at + clip.duration * i / (path.length - 1));
    }
    voices.add(source);
    source.onended = () => {
      source.onended = null;
      source.disconnect();
      pan.disconnect();
      voices.delete(source);
      if (!voices.size) {
        gate.disconnect();
        finished?.(cancel);
      }
    };
    clip.play(source, at);
  }
  play(direction, 0);
  if (pair) play(-direction, .017);
  return cancel;
}
