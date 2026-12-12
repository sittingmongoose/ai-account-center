import * as THREE from 'three';

const views = {
  skyline: [28,11,5.6,.69,.138,8.2],
  columns: [33,-8,3.65,.26,.228,12],
  ribbon: [16,19.62,6.4,-.36,.197,11.2],
  ring: [-2,-86,1.38,.178,.127,47],
  stack: [-8,6,1.519,-.27,.177,17],
  beams: [-24,27,5.72,.48,.25,10.5],
  deck: [0,0,2.42,.095,.22,28],
  heat: [-5,-9,1.75,.23,.125,33],
};

export function locationView(rig) {
  const [x,z,zoom,turn,pitch,level]=views[rig.kind];
  const boat=rig.kind==='beams' && rig.root.getObjectByName('Harbor tug');
  const overlays=[];
  const lanterns=[];
  rig.root.traverse(n=>{
    if (n.userData.overlay || n.isLine || n.userData.text !== undefined && rig.kind!=='deck') overlays.push(n);
    if (n.userData.motionId && rig.kind==='deck') lanterns.push(n);
  });
  let showing=true;
  return {
    pitch,level,
    place(amount,folded) {
      if (showing !== (amount<.08)) {
        showing=amount<.08;
        for (const node of overlays) {
          if (showing) node.layers.enable(0);
          else node.layers.disable(0);
        }
      }
      const root=rig.root;
      rig.phase.closeup=amount;
      const main=lanterns.length && lanterns.reduce((a,b)=>a.scale.x>b.scale.x?a:b);
      const focusX=boat ? boat.position.x : main ? main.position.x : x;
      const volcano=rig.kind==='ring';
      const focusZ=volcano && folded ? -30.6 : boat ? boat.position.z : main ? main.position.z : z;
      const height=folded && rig.kind==='deck' ? 1.55 : folded && volcano ? 1.29 : zoom;
      const scale=root.scale.x*Math.exp(amount*Math.log(height));
      root.scale.setScalar(scale);
      const yaw=root.rotation.y+=amount*turn;
      const c=volcano ? 1 : Math.cos(yaw),s=volcano ? 0 : Math.sin(yaw);
      root.position.x=-scale*amount*(c*focusX+s*focusZ);
      root.position.z=26-scale*amount*(c*focusZ-s*focusX);
    },
  };
}

export function inspection() {
  let amount=0, progress=0, target=0;
  let location, current;
  function reset() {
    if (current && amount) {
      location.place(0,false);
      current.root.position.set(0,0,26);
      current.root.scale.setScalar(current.stance?.width ?? 1);
      current.root.rotation.y=current.stance?.turn ?? 0;
    }
    current=location=undefined;
    target=amount=progress=0;
  }
  return {
    get changing() { return progress !== target; },
    get progress() { return amount; },
    get view() { return location; },
    advance(rig,on,delta) {
      if (current!==rig) {
        if (!rig) return reset();
        current=rig;
        location=locationView(rig);
      }
      target=Number(Boolean(on));
      const distance=target-progress;
      const step=delta>=500 ? 1 : Math.min(70,delta)/(on?1360:940);
      progress+=Math.sign(distance)*Math.min(Math.abs(distance),step);
      amount=THREE.MathUtils.smootherstep(progress,0,1);
      return amount;
    },
    reset,
  };
}
