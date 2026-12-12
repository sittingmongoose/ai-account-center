import { artwork } from './worlds/artwork.js';
import { createStage } from './stage.js';

export function bindScenery(resources) {
  const { beacon, chalet, fastback, tug } = resources.artwork;
  if (![beacon, chalet, fastback, tug].every(value => typeof value === 'string' && value.length) ||
      typeof resources.aacWorldMap !== 'function') throw new Error('Incomplete landscape artwork.');
  Object.assign(artwork, { beacon, chalet, fastback, tug, map: resources.aacWorldMap });
  return createStage;
}
