import { calibrationModel } from '../../../ios-app/Renderer/instrument.js';
import { tabletop } from '../../../ios-app/Renderer/tabletop.js';
import { paneCasts } from '../../../ios-app/Renderer/pane-casts.js';
import { recess } from '../../../web-dashboard/hologram/recess.js';
import { depthGrid } from '../../../web-dashboard/hologram/depth-grid.js';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import * as THREE from 'three';
import { assembly } from '../../../web-dashboard/hologram/stage.js';
import { firmament } from '../../../web-dashboard/hologram/worlds/firmament.js';
import { surfaceMap } from '../../../web-dashboard/hologram/worlds/textures.js';
import { beacon } from '../../../web-dashboard/hologram/beacon.js';
import { exhibit } from '../../../web-dashboard/tests/browser/optics/samples.js';
import { subjectScenery } from '../../../web-dashboard/hologram/subject.js';
import { programFor, drawStyle, writesDepth } from '../../../ios-app/Renderer/programs.js';
import { smallStorm, stormResolver } from '../../../ios-app/Renderer/volume.js';

const finishes = ['cinematic', 'sculpted', 'mechanical', 'holographic'];
const worlds = ['skyline','columns','ribbon','ring','deck','stack','beams','heat'];

export function programDigest(programs) {
  const hash = createHash('sha256').update(JSON.stringify(programs));
  for (const file of ['compile.mjs', 'shaders-glsl.mjs', 'shaders-metal.mjs']) {
    hash.update('\0').update(readFileSync(new URL(file, import.meta.url), 'utf8').replaceAll('\r\n', '\n'));
  }
  return hash.digest('hex');
}

function label(text, width, height, options) {
  const mat = new THREE.MeshBasicMaterial({map:new THREE.Texture(), transparent:true, depthWrite:false});
  const mesh = new THREE.Mesh(new THREE.PlaneGeometry(width, height), mat);
  mesh.userData.text = text;
  mesh.userData.secondary = options?.secondary;
  return mesh;
}

export function* examples(location) {
  const source = exhibit(location);
  for (const heatView of location==='heat' ? ['day','dial','map','city'] : [undefined]) {
    const chart = { ...source, heatView };
    yield chart;
    const sparse = source.items.map((item,i)=>{
      if (i === 0) return {...item, value:0, text:'0'};
      if (i === 2) return {...item, state:'unavailable', value:null, text:'Unavailable'};
      if (i === 3) return {...item, state:'over', value:120, text:'120%'};
      if (i === 4) return {...item, state:'projected'};
      return item;
    });
    yield {...chart, items:sparse};
  }
  if(location!=='heat') yield {...source,items:source.items.slice(0,1)};
}

export function survey(collect) {
  const instrument=calibrationModel();
  instrument.scene.children.forEach(node=>collect(node));
  instrument.dispose();
  const frame=tabletop();
  collect(frame.mesh);
  for (const material of frame.finishes) {
    frame.reference.material = material;
    collect(frame.reference);
  }
  for (const overlay of [...frame.overlays,...frame.foreground]) overlay.traverse(node=>collect(node));
  collect(recess().mesh);
  collect(depthGrid().mesh);
  const casts = paneCasts(), shape = new THREE.BoxGeometry(), plain = new THREE.MeshBasicMaterial();
  collect(casts.proxy(new THREE.Mesh(shape, plain)));
  collect(casts.proxy(new THREE.InstancedMesh(shape, plain, 1)));
  casts.dispose();
  const reticles = new THREE.Group();
  beacon(reticles);
  const maps = new Map();
  const textures = {
    acquire(name) {
      if (!maps.has(name)) maps.set(name, surfaceMap(name));
      return maps.get(name);
    },
  };
  const sky = firmament(textures);
  const eye = new THREE.Vector3(0,260,350);
  const visit = mesh => {
    if (!mesh.material?.visible) return;
    collect(mesh);
    if (mesh.name==='Supercell') collect(stormResolver(mesh));
    if (!mesh.userData.own) return;
    smallStorm.drawn=true;
    collect(mesh);
    smallStorm.drawn=false;
  };
  reticles.traverse(visit);
  for (const finish of finishes) {
    for (const location of worlds) {
      for (const chart of examples(location)) {
        const rig = assembly(chart, (chart.items[1] ?? chart.items[0]).id, finish, true, label, textures);
        try {
          subjectScenery(rig);
          rig.phase.guests?.forEach(join => join());
          sky.set(rig, 12, true, true);
          frame.raise(rig.root,false);
          rig.frame(1);
          rig.tick();
          rig.placed();
          rig.prepareView(eye, 1, 1920);
          rig.unfold(1, .2, eye, null, 1);
          sky.group.traverse(visit);
          rig.expanded.traverse(visit);
          rig.root.traverse(visit);
          rig.phase.closeup = 1;
          rig.prepareView(eye, .72, 600);
          rig.root.traverse(visit);
          frame.raise(rig.root,true);
          rig.root.traverse(node => node.parent?.userData.pierces && visit(node));
        } finally {
          frame.raise(null,false);
          rig.dispose();
        }
      }
    }
  }
}

export function catalog() {
  const found = new Map(), writers = new Set();
  survey(node => {
    const program = programFor(node);
    const previous = found.get(program.key);
    if (previous && JSON.stringify(previous) !== JSON.stringify(program)) throw Error('Metal program collision ' + program.key);
    found.set(program.key, program);
    if (writesDepth(node.material)) writers.add(program.key);
  });
  return [...found.values()].sort((a,b) => a.key < b.key ? -1 : 1).map(program => ({...program, writesDepth: writers.has(program.key)}));
}

export function configurations(layouts) {
  const styles = new Set();
  survey(node => {
    const { key } = programFor(node);
    if (!layouts[key]) throw Error('Missing Metal program for ' + node.name + ' ' + key);
    styles.add(JSON.stringify(drawStyle(node, layouts[key])));
  });
  return [...styles].sort().map(value=>JSON.parse(value));
}
