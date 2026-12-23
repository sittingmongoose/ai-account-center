import { createStage } from './stage.js';
import { artwork as registry } from './worlds/artwork.js';

const original = Object.getOwnPropertyDescriptors(registry);
export const artwork = Object.defineProperties({}, original);

export function installArtwork(resources) {
  const next = {};
  for (const key of Object.keys(resources.artwork)) {
    const source = original[key];
    if (source?.get && source.get === Object.getOwnPropertyDescriptor(resources.artwork, key).get) {
      Object.defineProperty(next, key, source);
    } else next[key] = resources.artwork[key];
  }
  const properties = Object.getOwnPropertyDescriptors(next);
  for (const name of ['beacon', 'chalet', 'fastback', 'tug']) {
    const model = properties[name];
    if (!model?.get && !(typeof model?.value === 'string' && model.value.length)) throw Error('Incomplete landscape artwork.');
  }
  Object.defineProperties(registry, properties);
  registry.map = resources.aacWorldMap;
  return createStage;
}
