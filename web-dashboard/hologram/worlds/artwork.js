import { barn, farmhouse } from './farm-buildings.js';
import { tractor } from './farm-tractor.js';
import { rainforest } from './cove-rainforest.js';
import { beacon } from './sculptures/beacon.js';
import { chalet } from './sculptures/chalet.js';
import { fastback } from './sculptures/fastback.js';
import { tug } from './sculptures/tug.js';

import * as tower from './tower-optics.js';
import * as coast from './beacon-optics.js';
import * as surf from './breakers-light.js';
import * as hour from './hour-optics.js';
import * as alps from './alpenglow.js';
import * as station from './metro-terminal.js';
import * as blocks from './district-architecture.js';
import { interiors } from './district-interiors.js';
import { finishes } from './district-finishes.js';
import { promenade } from './promenade.js';
import { merchantQuarter } from './kyoto-machiya.js';
import * as hotel from './marina.js';
import * as waterfront from './port-city.js';
import { neighborhood } from './kyoto-neighborhood.js';
import * as night from './night-district.js';
import { breakersSky } from './outer-coast.js';
import { cutters } from './cutters.js';
import * as elevator from './elevator.js';
import { crown } from './lagoon-crown.js';
import { tideClock } from './tide-clock.js';
import { fountain } from './fountain.js';
import { evening } from './evening.js';
import * as fish from './cove-fish.js';
import * as seawall from './seawall-light.js';
import * as lagoon from './lagoon-light.js';
import * as reef from './volcano-reef-light.js';
import { arch } from './canyon-arch.js';
import { rim, foothills } from './canyon-arch-rim.js';
import { cascades } from './cove-cascades.js';
import { understory } from './volcano-flora.js';
import { tyreHeights } from './tyre-heights.js';

import { redTail, raptorShadow } from './red-tail.js';
import { flock } from './canyon-swifts.js';
import { mountainRescue } from './alpine-air.js';
import { spottedRay } from './cove-ray.js';
import { volcanicRelief } from './volcano-rock.js';
import { autumn, heroRippleCalls } from './kyoto-maples.js';

export const artwork = {
  redTail, raptorShadow, flock, mountainRescue, spottedRay, volcanicRelief, autumn, heroRippleCalls,
  tyreHeights, barn, farmhouse, tractor, rainforest, arch, rim, foothills, cascades, understory, alps, station, blocks, interiors, finishes, promenade, merchantQuarter, neighborhood, hotel, waterfront, night, cutters, elevator, crown, tideClock, fountain, breakersSky, evening, fish, seawall, reef, lagoon, tower, hour, coast, surf };

for (const [name, source] of Object.entries({ beacon, chalet, fastback, tug })) {
  if (typeof source === 'function') {
    let model;
    Object.defineProperty(artwork, name, {
      enumerable: true,
      configurable: true,
      get: () => model ??= source(),
      set(value) {
        Object.defineProperty(this, name, { value, configurable: true, enumerable: true, writable: true });
      },
    });
  } else artwork[name] = source;
}
