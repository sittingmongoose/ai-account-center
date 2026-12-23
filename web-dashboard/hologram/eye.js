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

export const measuredSide = 115;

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

export const seatBounds = { x: [-measuredSide, measuredSide], y: [150, 680], z: [120, 680] };
export const manualBounds = { x: [-70,70], y: [180,380], z: [240,490] };
export const foldedTravel = { y: 60, approach: 70, retreat: 130 };
export const viewerTravel = { x: 55, y: 42, z: 180 };
export const windowLean = { gain: 1.5, tremor: 1, reach: 150, pace: .002, ease: 0, nearing: 0 };
export const foldedLean = { gain: .5, tremor: .5, reach: 300, pace: .0004, ease: 18, nearing: Math.log(1.12) / 150 };
const displayBounds = { x: [-400,400], y: [-320,320], z: [180,1500] };

export function nearWindowDepth(distance) {
  return Math.max(displayBounds.z[0], distance - viewerTravel.z);
}

export function displayWindow(config) {
  return config?.mode === 'flat' && config.window === true;
}

export function limitOffset(config, axis, offset) {
  const [min,max] = (displayWindow(config) ? displayBounds : seatBounds)[axis];
  const origin = axis === 'x' ? (config.eyeX ?? defaults.eyeX)*(config.mirror ? -1 : 1)
    : axis === 'y' ? (config.eyeY ?? defaults.eyeY) : (config.eyeZ ?? defaults.eyeZ);
  return clamp(offset,min-origin,max-origin);
}

export function applyMotion(config, offset, world = false) {
  const eye = defaultEye(config);
  const rotation = world ? 0 : rotationOf(config);
  const cos = Math.cos(rotation), sin = Math.sin(rotation);
  const dx = offset.x * (config.mirror ? -1 : 1);
  if (displayWindow(config) || world && config.mode === 'duo' && config.auto) {
    const bounds = displayWindow(config) ? displayBounds : seatBounds;
    return {
      x: clamp(eye.x + dx, bounds.x[0], bounds.x[1]),
      y: clamp(eye.y + offset.y, bounds.y[0], bounds.y[1]),
      z: clamp(eye.z + offset.z, bounds.z[0], bounds.z[1]),
    };
  }
  return {
    x: clamp(eye.x + dx, manualBounds.x[0], manualBounds.x[1]),
    y: clamp(eye.y + offset.y * cos - offset.z * sin, manualBounds.y[0], manualBounds.y[1]),
    z: clamp(eye.z + offset.y * sin + offset.z * cos, manualBounds.z[0], manualBounds.z[1]),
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

export function measuredEye(config) {
  return displayWindow(config) && config.auto || config?.mode === 'duo' && config.auto &&
    (config.eyeY ?? defaults.eyeY) === defaults.eyeY && (config.eyeZ ?? defaults.eyeZ) === defaults.eyeZ;
}

export function settleSeat(elapsed) {
  const t = clamp((elapsed-1250)/950,0,1);
  return t*t*(3-2*t);
}

export function rejoinDuration(gap) {
  return clamp(gap*3.65,240,680);
}

export function eyeFilter() {
  let absent, latest, speed, priorSpeed, seated, stopped, shown;
  const pose = { x: 0, y: 0, z: 0 };
  const reset = config => {
    seated = Boolean(seated && measuredEye(config));
    absent = stopped = null;
    latest = speed = priorSpeed = null;
    pose.x = 0;
    if (!seated) pose.y = pose.z = 0;
  };
  return {
    reset,
    stop(config, centerSide = false) {
      reset(config);
      if (seated && shown) {
        stopped={x:centerSide ? config.eyeX : shown.x,control:config.eyeX,y:shown.y,z:shown.z,elapsed:0};
        pose.y=shown.y-defaults.eyeY;
        pose.z=shown.z-defaults.eyeZ;
      }
    },
    capture() { return {absent,latest,speed,priorSpeed,seated,shown,stopped,pose:{...pose}}; },
    restore(snapshot) {
      ({absent,latest,speed,priorSpeed,seated,shown,stopped}=snapshot);
      Object.assign(pose,snapshot.pose);
    },
    receive(sample,now) {
      if (sample.valid && [sample.time, sample.x, sample.y, sample.z].every(Number.isFinite)
          && sample.time <= now + 5 && now - sample.time < 420 && (!latest || sample.time >= latest.time)) {
        if (seated && shown && !stopped && latest && (absent || sample.time-latest.time>145)) {
          const gap=Math.hypot(sample.x-pose.x,sample.y-pose.y,sample.z-pose.z);
          if (gap>5) stopped={...shown,elapsed:0,duration:rejoinDuration(gap)};
        }
        absent = null;
        priorSpeed = speed;
        speed = velocity(latest, sample, now);
        latest = {...sample,delivered:now};
      } else if (!sample.valid && latest) {
        speed = priorSpeed = null;
        latest = { ...latest, valid: false };
      }
    },
    sample(now, delta, config) {
      const age = latest ? Math.max(0, now - latest.time) : null;
      const valid = Boolean(latest?.valid && age < 420);
      seated = Boolean((latest?.world ?? seated) && measuredEye(config));
      if (stopped && seated && latest && !latest.valid) {
        stopped=null;
        pose.y=shown.y-defaults.eyeY;
        pose.z=shown.z-defaults.eyeZ;
      }
      if (stopped && seated) {
        if (stopped.control!==undefined && config.eyeX!==stopped.control) stopped.x=stopped.control=config.eyeX;
        if (!valid) {
          if (!stopped.elapsed) shown={x:stopped.x,y:stopped.y,z:stopped.z};
          return {eye:shown,valid:false,age:null,inferenceMs:null};
        }
        if (!stopped.elapsed) pose.x=(stopped.x-config.eyeX)*(config.mirror?-1:1);
      }
      if (seated && shown && latest && !latest.valid) {
        absent ??= shown;
        const amount=settleSeat(now-(latest.delivered??latest.time));
        const side=config.eyeX??0;
        shown={...absent,x:absent.x+(side-absent.x)*amount};
        pose.x=(shown.x-side)*(config.mirror?-1:1);
        return {eye:shown,valid:false,age,inferenceMs:null};
      }
      const leadMs = valid ? Math.min(age, 18, Math.max(0, 60 - age)) : 0;
      const offset = {};
      for (const axis of axes) {
        const error = valid ? latest[axis] - pose[axis] : seated && axis !== 'x' ? 0 : -pose[axis];
        const rate = valid && age < 60 ? consistentSpeed(priorSpeed?.[axis], speed?.[axis]) : 0;
        const acquisition = (Math.abs(error) - 3) / 7;
        const motion = clamp(Math.max(acquisition, (Math.abs(rate) - 0.08) / 0.22), 0, 1);
        const tau = valid ? 64 / (1 + 7 * motion) : 170;
        pose[axis] += error * (1 - Math.exp(-Math.min(delta, 60) / tau));
        if (seated && valid && axis !== 'x' && Math.abs(latest[axis]-pose[axis]) < .02) pose[axis] = latest[axis];
        offset[axis] = pose[axis] + clamp(rate * leadMs, -5, 5);
      }
      shown=applyMotion(config,offset,seated || latest?.world);
      if (stopped && seated) {
        stopped.elapsed+=clamp(delta,0,40);
        const t=stopped.elapsed/(stopped.duration??240);
        if (t<1) {
          const blend=t*t*(3-2*t);
          for (const axis of axes) shown[axis]=stopped[axis]+(shown[axis]-stopped[axis])*blend;
        } else stopped=null;
      } else stopped=null;
      return {
        eye:shown, valid, age,
        inferenceMs: valid ? latest.inferenceMs : null,
      };
    },
  };
}
