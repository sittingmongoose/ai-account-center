import { flock, flockCentres, keepCalm } from './fixtures/hologram-flights.mjs';

keepCalm([
  {kind:'beams',name:'Harbor gulls',starts:[40,46,52,64],spots:flockCentres,jolt:10,surface:flock,least:2},
  {kind:'heat',name:'Gulls around the frame',starts:[40,52,58,70],spots:flockCentres,jolt:7,surface:flock,least:2},
]);
