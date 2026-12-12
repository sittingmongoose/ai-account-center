export const defaults = {
	mode: 'flat',
	widthMm: 110.93,
	heightMm: 157.72,
	angle: 105,
	hinge: 0.5,
	stripMm: 0,
	eyeX: 0,
	eyeY: 260,
	eyeZ: 350,
};

export function defaultEye(config = {}) {
	const { eyeX = defaults.eyeX, eyeY = defaults.eyeY, eyeZ = defaults.eyeZ } = config;
	return { x: eyeX, y: eyeY, z: eyeZ };
}

export const clamp = (v, lo, hi) => Math.max(lo, Math.min(hi, v));

function rotationOf(config) {
  return config.mode === 'flat' ? 0
    : config.camera === 'floor' ? -Math.PI / 2 : (90 - config.angle) * Math.PI / 180;
}

export function cameraDistance(config) {
  const { y, z } = defaultEye(config);
  const rotation = rotationOf(config);
  return z * Math.cos(rotation) - y * Math.sin(rotation);
}

export function applyMotion(config, offset, world = false) {
  const eye = defaultEye(config);
  const rotation = world ? 0 : rotationOf(config);
  const cos = Math.cos(rotation), sin = Math.sin(rotation);
  const dx = offset.x * (config.mirror ? -1 : 1);
  return {
    x: clamp(eye.x + dx, -70, 70),
    y: clamp(eye.y + offset.y * cos - offset.z * sin, 180, 380),
    z: clamp(eye.z + offset.y * sin + offset.z * cos, 240, 490),
  };
}

const axes = ['x', 'y', 'z'];

function velocity(previous, sample, now) {
  if (!previous?.valid || now - sample.time > 50) return null;
  const elapsed = sample.time - previous.time;
  if (elapsed < 6 || elapsed > 55) return null;
  const speed = {};
  for (const axis of axes) {
    const step = sample[axis] - previous[axis];
    speed[axis] = Math.abs(step) >= 1.2 ? step / elapsed : 0;
  }
  return speed;
}

function consistentSpeed(before, current) {
  if (!before || !current || Math.abs(current) < 0.08) return 0;
  const ratio = current / before;
  return ratio >= 0.5 && ratio <= 2 && Math.abs(current) <= 1 ? current : 0;
}

export function eyeFilter() {
  let latest, speed, priorSpeed;
  const pose = { x: 0, y: 0, z: 0 };
  const reset = () => {
    latest = speed = priorSpeed = null;
    pose.x = pose.y = pose.z = 0;
  };
  return {
    reset,
    capture() { return {latest,speed,priorSpeed,pose:{...pose}}; },
    restore(snapshot) {
      ({latest,speed,priorSpeed}=snapshot);
      Object.assign(pose,snapshot.pose);
    },
    receive(sample,now) {
      if (sample.valid && [sample.time, sample.x, sample.y, sample.z].every(Number.isFinite)
          && sample.time <= now + 5 && now - sample.time < 420 && (!latest || sample.time >= latest.time)) {
        priorSpeed = speed;
        speed = velocity(latest, sample, now);
        latest = sample;
      } else if (!sample.valid && latest) {
        speed = priorSpeed = null;
        latest = { ...latest, valid: false };
      }
    },
    sample(now, delta, config) {
      const age = latest ? Math.max(0, now - latest.time) : null;
      const valid = Boolean(latest?.valid && age < 420);
      const leadMs = valid ? Math.min(age, 18, Math.max(0, 60 - age)) : 0;
      const offset = {};
      for (const axis of axes) {
        const error = (valid ? latest[axis] : 0) - pose[axis];
        const rate = valid && age < 60 ? consistentSpeed(priorSpeed?.[axis], speed?.[axis]) : 0;
        const acquisition = (Math.abs(error) - 3) / 7;
        const motion = clamp(Math.max(acquisition, (Math.abs(rate) - 0.08) / 0.22), 0, 1);
        const tau = valid ? 64 / (1 + 7 * motion) : 170;
        pose[axis] += error * (1 - Math.exp(-Math.min(delta, 60) / tau));
        offset[axis] = pose[axis] + clamp(rate * leadMs, -5, 5);
      }
      return {
        eye: applyMotion(config, offset, latest?.world), valid, age,
        inferenceMs: valid ? latest.inferenceMs : null,
      };
    },
  };
}
