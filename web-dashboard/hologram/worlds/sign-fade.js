import { sincePicture } from './frame-flight.js';

const blink = .15;

export function signFade(phase) {
  const since = sincePicture(phase), sign = { place: false, share: 0 };
  return (place, hops = true) => {
    const { passed, going } = since(phase.time?.value), runs = going && passed > 0;
    if (!runs || !sign.share || !hops && sign.share === 1) sign.place = place;
    const goal = place && sign.place === place ? 1 : 0, step = runs ? passed / blink : 1;
    sign.share = goal ? Math.min(1, sign.share + step) : Math.max(0, sign.share - step);
    if (sign.share !== goal || sign.place !== place) phase.unsettled = true;
    return sign;
  };
}
