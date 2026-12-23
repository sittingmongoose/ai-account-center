import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { fitScale } from '../hologram/projection.js';
import { volcanicRelief } from '../hologram/worlds/volcano-rock.js';

const geometry = volcanicRelief(THREE,'summit');
const { position, channel } = geometry.attributes;
const mesh = new THREE.Mesh(geometry,new THREE.MeshBasicMaterial());
const tributaries = [.62,.52,.49,.46,.43,.35,.31];

function rowsOf(strength,from,to) {
  const rows = [];
  for (let i=0;i<channel.count;) {
    const s = channel.getZ(i);
    let end = i, peak = 0;
    while (end<channel.count && channel.getZ(end)===s) peak = Math.max(peak,channel.getY(end++));
    if (peak===Math.fround(strength) && s>=from && s<=to) {
      const row = [];
      for (let j=i;j<end;j++) row.push([channel.getX(j),position.getY(j)]);
      rows.push(row);
    }
    i = end;
  }
  return rows;
}

test('tributary lava rides perched ridges whose dark levee walls stand over flanking moats',()=>{
  for (const strength of tributaries) {
    const rows = rowsOf(strength,12,30);
    assert.ok(rows.length>=20,'rows for '+strength);
    let standing = 0;
    for (const row of rows) {
      const center = row.find(([d])=>d===0)[1];
      const moat = Math.min(...row.filter(([d])=>Math.abs(d)>=2 && Math.abs(d)<=4).map(([,y])=>y));
      if (center-moat>=2) standing++;
    }
    assert.ok(standing>=rows.length*.85,'perched rows for '+strength+': '+standing+'/'+rows.length);
  }
});

test('every lava channel stays at least as visible from the flat and folded seats',()=>{
  const flat = new THREE.Vector3(2/2.13,(11+72*Math.sin(.378))/1.24,(86+72*Math.cos(.378))/.413);
  const folded = new THREE.Vector3(2.2/.735,260/fitScale()/.874,(350/fitScale()+4.6)/.167);
  const before = { flat:{.62:4,.52:13,.49:1,.46:11,.35:6,.31:6}, folded:{.62:6,.52:13,.49:3,.46:11,.35:7,.31:7} };
  for (const [seat,origin] of Object.entries({flat,folded})) {
    origin.applyAxisAngle(new THREE.Vector3(0,1,0),.43035).sub(new THREE.Vector3(20,0,88));
    for (const [strength,floor] of Object.entries(before[seat])) {
      const points = [];
      for (let i=0;i<channel.count;i++) {
        const s = channel.getZ(i);
        if (channel.getX(i)===0 && channel.getY(i)===Math.fround(+strength) && s>=0 && s<=38) points.push(new THREE.Vector3().fromBufferAttribute(position,i));
      }
      let visible = 0;
      for (let i=2;i<points.length;i+=3) {
        const dir = points[i].clone().sub(origin);
        const hits = [];
        THREE.Mesh.prototype.raycast.call(mesh,new THREE.Raycaster(origin,dir.clone().normalize(),0,dir.length()-.02),hits);
        if (!hits.length) visible++;
      }
      assert.ok(visible>=floor,seat+' '+strength+': '+visible+' < '+floor);
    }
  }
});

test('the perched channels reuse the summit mesh budget and stay watertight across sector joins',()=>{
  assert.equal(position.count,23896);
  assert.equal(geometry.index.count/3,44952);
  const heights = new Map();
  for (let i=0;i<position.count;i++) {
    if (channel.getZ(i)<=0) continue;
    const key = position.getX(i).toFixed(4)+','+position.getZ(i).toFixed(4);
    const y = position.getY(i);
    if (heights.has(key)) assert.ok(Math.abs(heights.get(key)-y)<1e-4,'seam at '+key);
    else heights.set(key,y);
  }
});
