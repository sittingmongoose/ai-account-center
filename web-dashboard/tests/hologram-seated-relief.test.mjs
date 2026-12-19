import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { defaults } from '../hologram/projection.js';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const stations=[
  [110,108.356,170,290], [117.5,115.243,210,280], [125,121.78,255,260],
  [134,130.78,246,190], [140,136.78,330,230], [110,108.356,330,230],
  [140,136.78,170,290], [134,130.78,314,223],
];

function seats(fn) {
  for(const [reported,opening,y,z] of stations) {
    const seat={x:0,y,z};
    const a=(opening-90)*Math.PI/180;
    const normal=new Vector3(0,Math.sin(a),Math.cos(a));
    fn({seat,opening,normal,where:[reported,y,z].join('/')});
  }
}

test('the nearer balloon stays forward and both baskets clear the envelopes through tight and wide folds',t=>{
  const {stage,scene,size,display}=foldedWorld(t,exhibit('stack'));
  const fleet=['Sunrise balloon','Far balloon'].map(name=>scene.getObjectByName(name));
  const {position,panel}=fleet[0].geometry.attributes;
  const p=new Vector3();
  seats(({seat,opening,normal,where})=>{
    const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:opening,bendRadius:3.1*360/(Math.PI*(180-opening))};
    for(const turn of [-50,0,50]) for(const time of [0,19,38,56,77]) {
      const positions=[];
      for(const x of [-90,90]) {
        stage.frame(config,{...seat,x},1,time,true,16,{angle:turn*Math.PI/180});
        scene.updateMatrixWorld(true);
        positions.push(fleet.map((craft,i)=>{
          const label=craft.name+' at '+[where,turn,time,x].join('/');
          assert.ok(craft.visible,label);
          const middle=craft.getWorldPosition(p);
          const distance=normal.dot(middle);
          assert.ok(i ? distance < -15 && distance > -27 : distance > 6 && distance < 19,label);
          const u=display(middle)[0];
          let left=1,right=0,top=1,bottom=0,basket=1,mouth=0;
          for(let j=0;j<position.count;j++) {
            const [h,v]=display(p.fromBufferAttribute(position,j).applyMatrix4(craft.matrixWorld));
            left=Math.min(left,h);
            right=Math.max(right,h);
            top=Math.min(top,v);
            bottom=Math.max(bottom,v);
            if(panel.getX(j)===0) mouth=Math.max(mouth,v);
            if(panel.getX(j)===1) basket=Math.min(basket,v);
          }
          assert.ok(left>.068 && right<.932 && top*size.height>size.top && bottom<.5-3/config.heightMm,label);
          assert.ok(basket>mouth,label);
          if(!turn && !i) {
            const width=(right-left)*defaults.widthMm;
            assert.ok(width>16 && width<20,label);
          }
          return u;
        }));
      }
      assert.ok(positions[0][0]>positions[1][0] && positions[0][1]<positions[1][1],where);
    }
  });
});

test('the plume stays attached to a solid summit and clears the vent on either side of the seat',t=>{
  const {frame,scene,display}=foldedWorld(t,exhibit('ring'));
  const mountain=scene.getObjectByName('Erupting summit');
  const column=scene.getObjectByName('Eruption column');
  const mount=scene.getObjectByName('Volcanic island');
  const v=new Vector3();
  seats(({seat,opening,normal,where})=>{
    let vent;
    for(const x of [-75,0,75]) {
      const eye={...seat,x};
      frame(eye,0,opening,0,seat);
      const peak=mountain.localToWorld(new Vector3(-20,42,-88));
      vent??=peak;
      assert.ok(peak.distanceTo(vent)<1e-6,where);
      assert.ok(Math.abs(normal.dot(peak)-6.5)<.01,where);
      assert.ok(column.getWorldPosition(v).distanceTo(peak)<1e-6,where);
      const lift=mount.localToWorld(new Vector3(0,43,0));
      const base=mount.localToWorld(new Vector3(0,42,0));
      assert.ok(display(base)[1]-display(lift)[1]>.001,where);
      const origin=column.material.uniforms.origin.value;
      const local=column.material.uniforms.eye.value;
      const restored=column.localToWorld(v.subVectors(local,origin).divide(column.scale));
      assert.ok(restored.distanceTo(new Vector3(x,eye.y,eye.z))<1e-5,where);
    }
  });
});

test('the lamp stays above its footing and the upper funnel travels less than a millimeter during a broad lean',t=>{
  const coast=foldedWorld(t,exhibit('heat'));
  const farm=foldedWorld(t,exhibit('columns'));
  const lantern=coast.scene.getObjectByName('Fresnel beam');
  const tower=coast.scene.getObjectByName('Lighthouse');
  const storm=farm.scene.getObjectByName('Supercell');
  const {bank,profile}=storm.material.uniforms;
  const {data,width}=profile.value.image;
  seats(({seat,opening,normal,where})=>{
    const positions=[];
    let light;
    for(const x of [-75,0,75]) {
      const eye={...seat,x};
      coast.frame(eye,0,opening,0,seat);
      farm.frame(eye,0,opening,0,seat);
      const tip=lantern.getWorldPosition(new Vector3());
      const foot=tower.getWorldPosition(new Vector3());
      light??=tip;
      assert.ok(light.distanceTo(tip)<1e-6,where);
      assert.ok(normal.dot(tip)>15 && normal.dot(tip)<24 && foot.z>tip.z,where);
      assert.ok(coast.display(foot)[1]-coast.display(tip)[1]>.2,where);
      positions.push([24,53,64].map(h=>{
        const i=Math.round(h/82*(width-1))*4;
        const axis=new Vector3(4+28*data[i]/255,h,-36+8*data[i+1]/255);
        return farm.display(storm.localToWorld(axis.addScaledVector(bank.value,h)))[0];
      }));
    }
    positions[0].forEach((start,i)=>{
      assert.ok(Math.abs(start-positions[2][i])*defaults.widthMm<1,where);
    });
  });
});

test('the fitted Kyoto street and all five roof tiers stay in one place as the observer leans',t=>{
  const {frame,display,scene}=foldedWorld(t,exhibit('deck'));
  const tower=scene.getObjectByName('Five storeys of Yasaka');
  const vista=tower.material.uniforms.vista.value;
  tower.geometry.computeBoundingBox();
  const finial=tower.geometry.boundingBox.getCenter(new Vector3());
  finial.y=tower.geometry.boundingBox.max.y;
  seats(({seat,opening,where})=>{
    for (const yaw of [0,20,-20]) {
      let shape;
      for (const side of [0,-1,1]) {
        frame({x:side*80,y:seat.y+40*side,z:seat.z-32*side},yaw,opening,0,seat);
        shape??=vista.clone();
        assert.deepEqual(vista,shape,where);
        if (yaw) continue;
        const {x,y,z,w}=vista;
        const q=z*Math.max(0,x*finial.x+y*finial.z-w);
        const tip=finial.clone().addScaledVector(new Vector3(x,0,y),w*q).divideScalar(1+q);
        const [u,v]=display(tower.localToWorld(tip));
        assert.ok(u>.05 && u<.95 && v>.05 && v<.25,where);
      }
    }
  });
});

test('the Harbor readings keep their orientation and hit targets during a lean past the end of a berth',t=>{
  const chart=exhibit('beams');
  const {frame,display,scene,stage}=foldedWorld(t,chart);
  const rows=scene.getObjectsByProperty('name','Mooring berth').map(n=>n.parent);
  assert.equal(rows.length,9);
  seats(({seat,opening,where})=>{
    for (const angle of [0,90,195,270]) {
      frame(seat,angle,opening,0,seat);
      const initial=rows.map(row=>row.children.slice(1).map(n=>n.matrixWorld.clone()));
      for (const side of [-1,1]) {
        frame({x:90*side,y:seat.y-30*side,z:seat.z+20*side},angle,opening,0,seat);
        rows.forEach((row,i)=>{
          assert.equal(initial[i].length,2);
          row.children.slice(1).forEach((label,j)=>{
            assert.ok(initial[i][j].equals(label.matrixWorld),where);
            const center=label.getWorldPosition(new Vector3());
            assert.equal(stage.point(...display(center))?.item.id,chart.items[i].id,where);
          });
        });
      }
    }
  });
});

test('the crystal ridges show a sloping side without moving the tops more than four millimeters sideways',t=>{
  const {frame,scene}=foldedWorld(t,exhibit('ribbon'));
  const ice=scene.getObjectByName('Alpine ridge');
  seats(({seat,opening,where})=>{
    frame(seat,0,opening,0,seat);
    const toe=ice.localToWorld(new Vector3());
    const top=ice.localToWorld(new Vector3(0,32,0));
    const slope=toe.x-top.x;
    assert.ok(slope>1.7 && slope<4 && top.z>toe.z,where);
    assert.ok(Math.abs(toe.y)<1e-6 && top.y>20,where);
    assert.ok(Math.abs((top.z-toe.z)-.424*slope)<1e-6,where);
  });
});

test('a wider fold brings the Skyline roofs back while the doorsteps stay fixed to the lower glass',t=>{
  const {frame,scene,display}=foldedWorld(t,exhibit('skyline'),1);
  const towers=[];
  scene.traverse(n=>{if (n.userData.roofY) towers.push(n);});
  assert.equal(towers.length,3);
  seats(({seat,opening,normal,where})=>{
    frame(seat,0,opening,0,seat);
    for(const tower of towers) {
      const base=tower.getWorldPosition(new Vector3());
      const top=tower.localToWorld(new Vector3(0,tower.userData.roofY,0));
      const height=top.dot(normal);
      assert.ok(height>15 && height<31 && top.y-base.y>41,where);
      if(opening>130) assert.ok(base.z-top.z>5 && base.z-top.z<9,where);
      if(opening<110) assert.ok(Math.abs(base.z-top.z)<1e-6,where);
      const home=display(base);
      for(const x of [-60,60]) {
        frame({...seat,x},0,opening,0,seat);
        const projected=display(tower.getWorldPosition(new Vector3()));
        assert.ok(Math.abs(home[0]-projected[0])<1e-7,where);
        assert.ok(top.distanceTo(tower.localToWorld(new Vector3(0,tower.userData.roofY,0)))<1e-7,where);
      }
      frame(seat,0,opening,0,seat);
    }
  });
});

test('the beacon clears the hidden hinge rows even across a forward lean',t=>{
  const {scene,frame,display,size}=foldedWorld(t,exhibit('heat'));
  const lantern=scene.getObjectByName('Fresnel beam');
  const foot=scene.getObjectByName('Lighthouse');
  seats(({seat,opening,normal,where})=>{
    for(let turn=0;turn<360;turn+=10) {
      frame(seat,turn,opening,6,seat);
      const fixed=foot.matrixWorld.clone();
      for(const [x,y,z] of [[90,28,-23],[-90,40,-32],[0,-40,32]]) {
        const eye=new Vector3(x,seat.y+y,seat.z+z);
        frame(eye,turn,opening,6,seat);
        const p=lantern.getWorldPosition(new Vector3());
        const height=(p.y*eye.z-p.z*eye.y)/(normal.dot(eye)-normal.dot(p));
        const [u,v]=display(p);
        assert.ok(fixed.equals(foot.matrixWorld),where);
        assert.ok(height>4 && v*size.height>size.top && v<.5 && u>0 && u<1,[where,turn,x,height,u,v].join('/'));
      }
    }
  });
});

test('the top of Yasaka stays below the full navigation bar during a forward lean and inspection',t=>{
  const {stage,display,scene,size}=foldedWorld(t,exhibit('deck'));
  const tower=scene.getObjectByName('Five storeys of Yasaka');
  tower.geometry.computeBoundingBox();
  const finial=tower.geometry.boundingBox.getCenter(new Vector3());
  finial.y=tower.geometry.boundingBox.max.y;
  seats(({seat,opening,where})=>{
    const eye={x:80,y:seat.y+40,z:seat.z-32};
    const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:opening,bendRadius:3.1*360/(Math.PI*(180-opening))};
    for(const inspect of [false,true]) {
      for(let i=0;i<24;i++) {
        stage.frame(config,eye,1,10,true,65,{angle:inspect ? -Math.PI/9 : 0,inspect});
        scene.updateMatrixWorld(true);
        const {x,y,z,w}=tower.material.uniforms.vista.value;
        const q=z*Math.max(0,x*finial.x+y*finial.z-w);
        const tip=finial.clone().addScaledVector(new Vector3(x,0,y),w*q).divideScalar(1+q);
        const [u,v]=display(tower.localToWorld(tip));
        assert.ok(v*size.height>size.top && v<.4,[where,inspect,i,u,v].join('/'));
      }
    }
  });
});

test('the two faces of an end-on berth exchange places continuously and pick one reading',t=>{
  const chart=exhibit('beams');
  const {frame,display,scene,stage}=foldedWorld(t,chart);
  const rows=scene.getObjectsByProperty('name','Mooring berth').map(n=>n.parent);
  const points=new Map();
  const p=new Vector3();
  for(const angle of [90,270]) {
    points.clear();
    for(const delta of [-12,-8,-4,-1,0,.0073,1,4,8,12]) {
      frame({x:0,y:255,z:260},angle+delta,121.78);
      rows.forEach((row,i)=>{
        for(const label of row.children.slice(1)) {
          const {position}=label.geometry.attributes;
          const last=points.get(label);
          if(last) assert.ok(last.angleTo(label.quaternion)<.2);
          points.set(label,label.quaternion.clone());
          const seam=position.getY(2);
          assert.equal(seam,position.getY(4));
          let full=0;
          for(const edge of [position.getY(0),position.getY(6)]) {
            const h=Math.abs(edge-seam)*label.scale.y;
            if(h<.1) continue;
            full=Math.max(h,full);
            const center=label.localToWorld(p.set(0,(edge+seam)*.5,0));
            assert.equal(stage.point(...display(center))?.item.id,chart.items[i].id);
          }
          assert.ok(full>2);
        }
      });
    }
  }
});

test('shear changes the glass lighting normal while the front panes still carry the elevator',t=>{
  const {frame,scene}=foldedWorld(t,exhibit('skyline'),1);
  let building;
  scene.traverse(n=>{if(n.material?.uniforms?.design?.value===1) building=n;});
  const {normal,part}=building.geometry.attributes;
  const {fragmentShader}=building.material;
  const glass=Number(fragmentShader.match(/const float GLASS = ([\d.]+);/)[1]);
  assert.match(fragmentShader,/stops>0\. && surface\.z>\.99/);
  for (const angle of [130.78,136.78]) {
    frame({x:0,y:314,z:223},0,angle);
    const up=new Vector3().setFromMatrixColumn(building.matrixWorld,1);
    const axis=new Vector3().setFromMatrixColumn(building.matrixWorld,2);
    const rake=up.dot(axis)/axis.lengthSq();
    const factor=axis.length()/up.addScaledVector(axis,-rake).length();
    let tilted=0;
    for(let i=0;i<normal.count;i++) {
      if(part.getX(i)!==glass || normal.getZ(i)<=.99) continue;
      const n=new Vector3().fromBufferAttribute(normal,i);
      n.y=(n.y-rake*n.z)*factor;
      if(n.normalize().z<.99) tilted++;
    }
    assert.ok(tilted>300,angle);
  }
});

test('the full rotating Fresnel glass clears the masked hinge through the turn and close-up',t=>{
  const {scene,stage,display}=foldedWorld(t,exhibit('heat'));
  const tower=scene.getObjectByName('Lighthouse');
  const {position,finish}=tower.geometry.attributes;
  let radius=0,base=Infinity;
  for(let i=0;i<position.count;i++) {
    if(finish.getX(i)!==5 || finish.getY(i)!==1) continue;
    base=Math.min(base,position.getY(i));
    radius=Math.max(radius,Math.hypot(position.getX(i),position.getZ(i)));
  }
  assert.ok(base>=5.5 && base<5.51 && radius>.36 && radius<=.37);
  const p=new Vector3();
  for(const [opening,y,z] of [[130.78,246,190],[136.78,360,200],[108.356,330,230]]) {
    const seat={x:0,y,z};
    const eye={x:-90,y:y+40,z:z-32};
    const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:opening,stripMm:6,
      bendRadius:3.1*360/(Math.PI*(180-opening))};
    for(const turn of [130,165,170,240]) for(const inspect of [false,true,false]) {
      for(let step=0;step<22;step++) {
        stage.frame(config,eye,1,1,true,65,{angle:turn*Math.PI/180,inspect});
        scene.updateMatrixWorld(true);
        const h=base+tower.material.uniforms.extensionHeight.value;
        for(let i=0;i<32;i++) {
          const a=i*Math.PI/16;
          p.set(radius*Math.cos(a),h,radius*Math.sin(a)).applyMatrix4(tower.matrixWorld);
          const [u,v]=display(p);
          assert.ok(u>0 && u<1 && v<.5-3/defaults.heightMm,[opening,turn,inspect,step,i,u,v].join('/'));
        }
      }
    }
  }
});

test('the lighthouse roof and glass stay below the controls when leaning back in close-up',t=>{
  const {scene,stage,display,size}=foldedWorld(t,exhibit('heat'));
  const tower=scene.getObjectByName('Lighthouse');
  const {position}=tower.geometry.attributes;
  const points=[],point=new Vector3();
  for(let i=0;i<position.count;i++) {
    if(position.getY(i)<5.5) continue;
    const v=new Vector3().fromBufferAttribute(position,i);
    const r=Math.hypot(v.x,v.z);
    assert.ok(v.y<=6.95 && r<=(v.y>6.71 ? .24 : .823));
    if(v.y>6.85 || i%9===0) points.push(v);
  }
  assert.ok(points.length>80);
  for(const [reported,angle,y,z] of [...stations,[110,108.356,120,250],[140,136.78,120,250]]) {
    const seat={x:0,y,z};
    const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle,stripMm:6,
      bendRadius:3.1*360/(Math.PI*(180-angle))};
    for(const [turn,dy,dz] of [[80,-40,32],[10,40,-32],[210,40,32],[130,-40,-32]]) {
      const eye={x:90,y:y+dy,z:z+dz};
      for(const inspect of [false,true,false]) {
        for(let step=0;step<22;step++) {
          stage.frame(config,eye,1,1,true,65,{angle:turn*Math.PI/180,inspect});
          scene.updateMatrixWorld(true);
          const height=tower.material.uniforms.extensionHeight.value;
          for(const pos of points) {
            point.copy(pos);
            point.y+=height;
            const [,v]=display(point.applyMatrix4(tower.matrixWorld));
            assert.ok(v*size.height>=size.top,[reported,turn,step,v].join('/'));
          }
        }
      }
    }
  }
});
