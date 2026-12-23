import * as THREE from 'three';

export const paneShadow = {
  light: new THREE.Vector3(-.42, .78, .47).normalize(),
  reach: 110,
  strength: .55,
  band: 3,
  hold: 3,
  fall: 22,
  edge: 1.25,
  spread: .035,
  layer: 30,
};

export const paneContactTaps = [[.5, 1], [-1, .5], [-.5, -1], [1, -.5]];

export function paneContact(shadow) {
  const { camera, mapSize } = shadow;
  const depth = 1 / (camera.far - camera.near);
  const width = (camera.right - camera.left) / camera.zoom;
  const sharp = paneShadow.edge / mapSize.x;
  return {
    glass: paneShadow.band * depth,
    hold: paneShadow.hold * depth,
    fall: paneShadow.fall * depth,
    sharp,
    soft: sharp + paneShadow.spread * (paneShadow.hold + paneShadow.fall) / 2 / width,
  };
}

export function paneShadowsOn(config) {
  return !!config?.paneShadows && config.mode === 'duo';
}

export function panePlane(camera, plane) {
  const e = camera.matrixWorld.elements;
  return plane.set(e[8], e[9], e[10], 0);
}
