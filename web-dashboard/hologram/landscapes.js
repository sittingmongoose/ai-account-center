import { artwork } from './worlds/artwork.js';
import { samples } from './worlds/traffic-routes.js';
import { finish } from './worlds/district-palette.js';
import { createStage } from './stage.js';

export function bindScenery(resources) {
  const { redTail, raptorShadow, flock, mountainRescue, spottedRay, volcanicRelief, autumn, heroRippleCalls,
    tyreHeights, barn, farmhouse, tractor, rainforest, arch, rim, foothills, cascades, understory, alps, beacon, chalet, fastback, tug, station, blocks, interiors, finishes, promenade, merchantQuarter, neighborhood, hotel, waterfront, night, cutters, elevator, crown, tideClock, fountain, breakersSky, evening, fish, seawall, reef, lagoon, tower, hour, coast, surf } = resources?.artwork ?? {};
  if (tyreHeights?.length!==4*Math.ceil(samples/3) || !/^[A-Za-z0-9+/]+={0,2}$/.test(tyreHeights) ||
      ![beacon, chalet, fastback, tug].every(value => typeof value === 'string' && value.length) ||
      !Array.isArray(alps?.summits) || !alps.summits.length ||
      !alps.summits.every(row => Array.isArray(row) && row.length === 5 && row.every(Number.isFinite)) ||
      !blocks?.finish || Object.keys(blocks.finish).length !== Object.keys(finish).length ||
      !Object.entries(finish).every(([key,value]) => blocks.finish[key] === value) || night?.cityStride!==131 || ![redTail, flock, mountainRescue, spottedRay, volcanicRelief, autumn,
        tower?.fragment, barn, farmhouse, tractor, rainforest, alps.planting, alps.forest, alps.spruce, arch, rim, foothills, cascades, understory, alps.pinSummit, alps.valleyFinish, alps.tramway, elevator?.signRack, elevator?.postPicking, station?.westHall, station?.headhouse, blocks.plan, blocks.shopfront, blocks.streetDetail, blocks.crown, blocks.cistern,
        blocks.parapet, blocks.conservatory, blocks.hotelSign, promenade, merchantQuarter, neighborhood, hotel?.marina, waterfront?.portCity, waterfront?.terraces, waterfront?.channel, night?.borough, night?.cityFaces, night?.cityBlock, night?.drawCity, night?.nameplate, night?.skylineSigns, coast?.backwash, lagoon?.surface, cutters, crown, tideClock, fountain, fish?.populateSchools, resources.aacWorldMap]
        .every(value => typeof value === 'function') ||
      ![raptorShadow, heroRippleCalls, tower?.vertex, hour?.vertex, hour?.fragment, alps.snowRoof, alps.sunriseDirection, alps.grain, alps.ridgeRise, coast.seaDistance, elevator?.vertexShader, elevator?.fragmentShader, station.fittings, interiors, finishes, hotel.marinaVertex, hotel.marinaFragment, waterfront.cityVertex, waterfront.cityFragment,
        waterfront.dawn, waterfront.channelMotion, waterfront.channelFinish, waterfront.rollingLight, waterfront.gardens, waterfront.gardenFinish, night.recession, night.network, night.stormSky, breakersSky, evening, fish.swim, fish.scales,
        seawall?.stoneVertex, seawall?.stoneFragment, seawall?.surfVertex, seawall?.surfFragment, seawall?.sprayVertex, seawall?.sprayFragment,
        ...[lagoon.shallows,alps.ice,coast.ocean,coast?.beacon,coast?.headland,surf?.wave,surf?.sheet,surf?.mist,surf?.drop,reef?.cliff,reef?.canopy,reef?.surge].flatMap(shader=>[shader?.vertexShader,shader?.fragmentShader])]
        .every(value => typeof value === 'string' && value.length)) throw new Error('Incomplete landscape artwork.');
  Object.assign(artwork, resources.artwork, { map: resources.aacWorldMap });
  return createStage;
}
