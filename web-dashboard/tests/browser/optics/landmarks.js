import { Matrix4, Vector3 } from 'three';
import { streetside } from '../../../hologram/worlds/skyline-arcade.js';
import { ventPosition } from '../../../hologram/worlds/volcano-plume.js';

const subjects = {
  skyline:'West Hall platforms', columns:'Galvanized bin', deck:'Silk lantern', heat:'Lighthouse',
  ribbon:'Chalet', ring:'Stratovolcano and lava deltas', stack:'Navajo sandstone', beams:'Harbor tug',
};

export function landmark(scene, kind, tabletop = false) {
  const name = tabletop && kind === 'ring' ? 'Caldera' : subjects[kind];
  const candidates = scene.getObjectsByProperty('name', name);
  if (!candidates.length) throw Error('Missing inspection subject '+name);
  if (kind === 'columns') return [candidates.at(-1)];
  if (kind === 'stack') return [candidates[Math.floor(candidates.length/2)-1]];
  if (kind === 'deck') {
    const lanterns = [];
    scene.traverse(node => {
      if (node.userData.motionId?.startsWith('lantern:')) lanterns.push(node);
    });
    return [lanterns.reduce((a,b) => a.scale.x>b.scale.x ? a : b)];
  }
  if (kind === 'skyline') {
    const roof = scene.getObjectByName('West Hall glazing');
    if (!roof) throw Error('Missing West Hall roof');
    return [candidates[0], roof];
  }
  return [candidates[0]];
}

export function landmarkVertex(node, index) {
  const {position, finish} = node.geometry.attributes;
  if (node.name === subjects.skyline) return !streetside(finish.getW(index));
  if (node.name === subjects.ring) return position.getY(index) >= ventPosition.y / 2;
  return true;
}

export const lastScenery = {skyline:'Outer boroughs',heat:'Atlantic swell',columns:'Prairie and wagon road',stack:'Painted dunes',
  beams:'Pasir Panjang terminal',ribbon:'Snowfields',deck:'Mist over Higashiyama',ring:'Distant volcanic ridges'};

export function farthest(node, camera) {
  const {position} = node.geometry.attributes, place = new Matrix4(), point = new Vector3();
  let back = null;
  for (let copy=0;copy<(node.isInstancedMesh ? node.count : 1);copy++) {
    if (node.isInstancedMesh) node.getMatrixAt(copy,place);
    else place.identity();
    place.premultiply(node.matrixWorld);
    for (let i=0;i<position.count;i++) {
      point.fromBufferAttribute(position,i).applyMatrix4(place);
      if (back && point.z>=back.z) continue;
      const {x,z} = point.clone().project(camera);
      if (Math.abs(x)<1 && z<1) back = point.clone();
    }
  }
  return back;
}
