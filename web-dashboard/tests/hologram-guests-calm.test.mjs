import { controlsHidden, emerged, keepCalm, mate, mateCentre } from './fixtures/hologram-flights.mjs';

keepCalm([
  {kind:'skyline',name:'Night airship',starts:[46,54,62],jolt:1,least:8},
  {kind:'stack',name:'Balloon over the rim',starts:[42,58,74,90],jolt:5,least:2},
  {kind:'stack',name:'Red-tailed hawk',guest:'mate of the hawk',starts:[42,54,66,78],spots:mateCentre,jolt:5,surface:mate,least:2},
  {kind:'stack',name:'Red-tailed hawk',starts:[48,60,72,84],jolt:3},
  {kind:'deck',name:'Umbrella in the gust',starts:[42,46,54],jolt:1},
  {kind:'ribbon',name:'Rescue helicopter',starts:[42,54,66,78],jolt:3},
  {kind:'ribbon',name:'Rescue helicopter',guest:'helicopter with the controls hidden',starts:[42,48,54,66,78],jolt:3,pane:controlsHidden},
  {kind:'columns',name:'Tractor in the storm',starts:[42,50,58],jolt:1},
  {kind:'heat',name:'Breaching whale',starts:[49.5,57,72.5,76,79.5],spots:emerged,jolt:3},
]);
