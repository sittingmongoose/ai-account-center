import { distancesMeasuredIn, surfacesBuiltIn } from './fixtures/hologram-work.mjs';
import { keepMapsReady, keepPlanningLight } from './fixtures/hologram-flights.mjs';

keepPlanningLight(distancesMeasuredIn,[
  {kind:'heat',name:'Breaching whale',from:68,to:80,most:1500},
  {kind:'beams',name:'Hoisted container',from:66,to:84,most:7000},
]);

keepMapsReady(surfacesBuiltIn,['skyline','stack','heat','beams','ribbon']);
