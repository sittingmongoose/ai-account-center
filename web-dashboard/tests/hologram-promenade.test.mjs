import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { pedestrians } from '../hologram/worlds/pedestrians.js';

function street(city) {
  const clock={value:0}, root=new THREE.Group();
  let update;
  const mesh=pedestrians({root,phase:{time:clock},tick:fn=>update=fn},city);
  const {trail,gait}=mesh.material.uniforms;
  return {
    mesh,
    advance(time) {
      update(clock.value=time);
      return trail.value.slice(0,mesh.count).map(({x,y,z:dx,w:dz},i)=>{
        const {x:phase,y:size,z:breeze}=gait.value[i];
        const forward=.235+.677*(.055+.055*Math.sin(.84*time+.063*y)+.046*Math.sin(phase*2*Math.PI));
        const side=.206+.037*Math.sin(phase*2*Math.PI+.68)+.677*(-.173+.067*breeze);
        const sole=1.32*(.25-phase)*size;
        return {x,y,dx,dz,phase,size,footX:x+dx*sole,footZ:y+dz*sole,
          coverX:x+size*(dx*forward+dz*side),coverZ:y+size*(dz*forward-dx*side)};
      });
    },
  };
}

for(const city of [false,true]){
  const name=city?'Skyline':'Kyoto';
  test(name+' pedestrians share one reflected batch, stay out of picking and repeat the same motion',()=>{
    const {mesh,advance}=street(city);
    const {geometry,instanceColor,material}=mesh;
    assert.equal(mesh.count,city?7:4);
    assert.ok(geometry.index.count/3*mesh.count<2700);
    assert.ok(mesh.layers.isEnabled(2));
    assert.ok(instanceColor.count===mesh.count);
    assert.deepEqual(new THREE.Raycaster().intersectObject(mesh),[]);
    const rest=advance(0);
    const first=advance(12.54);
    assert.notDeepEqual(first,rest);
    assert.deepEqual(first,advance(12.54));
    advance(251.01);
    assert.deepEqual(rest,advance(0));
    assert.deepEqual(first,advance(12.54));
    assert.equal(geometry,mesh.geometry);
    assert.equal(instanceColor,mesh.instanceColor);
    assert.equal(material,mesh.material);
    assert.ok([...geometry.getAttribute('normal').array].every(Number.isFinite));
    geometry.dispose();
    material.dispose();
    mesh.dispose();
  });

  test(name+' umbrellas clear each other through five minutes of turns while planted feet stay still on straights',()=>{
    const {mesh,advance}=street(city);
    let narrowest=Infinity,slip=0,contacts=0,previous=advance(0);
    for(let i=1;i<=36000;i++){
      const pose=advance(i/120);
      for(let j=0;j<pose.length;j++){
        const p=pose[j], q=previous[j];
        assert.ok(Math.hypot(p.x-q.x,p.y-q.y)<.038);
        assert.ok(p.dx*q.dx+p.dz*q.dz>.9996);
        if(city) assert.ok(p.coverZ<5.22 || p.coverZ>18.65);
        if(p.phase<.5 && p.phase>q.phase && p.dx===q.dx && p.dz===q.dz){
          contacts++;
          slip=Math.max(slip,Math.hypot(p.footX-q.footX,p.footZ-q.footZ));
        }
        for(let k=0;k<j;k++){
          const other=pose[k];
          const gap=Math.hypot(p.coverX-other.coverX,p.coverZ-other.coverZ)-.669*(p.size+other.size);
          narrowest=Math.min(narrowest,gap);
        }
      }
      previous=pose;
    }
    assert.ok(contacts>35000);
    assert.ok(slip<1e-9);
    assert.ok(narrowest>.11);
    mesh.geometry.dispose();
    mesh.material.dispose();
    mesh.dispose();
  });
}
