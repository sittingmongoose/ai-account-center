import * as THREE from 'three';
import { defaultEye, measuredSide } from '../../web-dashboard/hologram/eye.js';

const ease = t => t*t*(3-2*t);
const amplitudes = [.5,1,2,3,6,12,20];

function pulse(phase) {
  if (!(phase>0 && phase<1)) return 0;
  const q=phase*4;
  return q<2 ? ease(1-Math.abs(q-1)) : -ease(1-Math.abs(q-3));
}

export function compareParallax() {
  let s, stopped;
  function stop(pulse=s?.start) {
    if (Number.isFinite(pulse)) stopped=pulse;
  }
  function view(config,eye,settings,now,enabled,valid=true) {
    const mode=settings.wave;
    if (!enabled || settings.noMotion || !Number.isFinite(now) || config.mode!=='duo' || !config.tabletop || config.instrument) {
      if (mode===4) stop(settings.pulse);
      s=undefined;
      return eye;
    }
    const test=mode===1 || mode===2 || mode===3 || (mode===4 && Number.isFinite(settings.pulse));
    if (!test && !(s?.offset || s?.focus)) {
      s=undefined;
      return eye;
    }
    const point=eye ?? defaultEye(config);
    if (!s || now<s.last) {
      if (s && mode===4 && settings.pulse===s.start) stop(settings.pulse);
      s={last:now,phase:0,amplitude:0,offset:s?.offset||0,focus:s?.focus||0,px:point.x,py:point.y,pz:point.z,check:now,quiet:0};
    }
    const gap=now-s.last;
    const dt=gap>80 ? (s.skipped ? 1000/60 : 0) : gap;
    if (gap>80) {
      if (s.mode===4 && s.start===settings.pulse) stop(s.start);
      if (s.changed!==undefined) s.changed+=gap-dt;
    }
    s.skipped=gap>80;
    s.last=now;
    const reach=amplitudes.includes(settings.travel) ? settings.travel : .5;
    const rate=settings.rate===1 || settings.rate===.6 || settings.rate===1.5 ? settings.rate : .5;
    const rest=reach<6 ? 820 : 420;
    const elapsed=now-s.check;
    if (elapsed>=80) {
      const distance=Math.hypot(s.px-point.x,s.py-point.y,s.pz-point.z);
      if (distance>.025*Math.min(160,elapsed)) s.quiet=now+rest;
      s.px=point.x;
      s.py=point.y;
      s.pz=point.z;
      s.check=now;
    }
    if (settings.holding || settings.aiming || settings.pointer || settings.spread || settings.lift) s.quiet=now+rest;
    if (!valid) s.resume=now+rest;
    if (mode===4 && (!valid || now<s.quiet)) stop(settings.pulse);
    const space=Math.max(0,(config.auto ? measuredSide : 70)-Math.abs(point.x));
    if (settings.holding && !settings.aiming && valid) {
      s.mode=undefined;
      s.offset=THREE.MathUtils.clamp(s.offset,-space,space);
      s.focus=THREE.MathUtils.clamp(s.focus,-space,space);
      return s.offset || s.focus ? {...point,x:point.x+s.offset,focusOffset:s.focus} : eye;
    }
    const returning=s.mode===0 && (s.offset || s.focus);
    const active=test && valid && (!returning || mode===4) && now>=s.quiet && (mode===4 ? stopped!==settings.pulse : now>=(s.resume??0));
    const wave=active ? mode : 0;
    const one=mode===4;
    const start=wave===4 ? settings.pulse : 0;
    if (wave!==s.mode || start!==s.start) {
      if (wave===1 || s.mode===1 || !wave || !s.mode || one || s.mode===4) s.phase=0;
      s.mode=wave;
      s.start=start;
      s.changed=now;
      s.from=s.offset;
      s.fixed=s.focus;
    }
    s.phase=(s.phase+dt*.001*rate)%1;
    s.amplitude+=(reach-s.amplitude)*(1-Math.exp(-dt/85));
    const arc=one ? pulse((now-start)*rate*.001) :
      wave===1 ? s.phase<.5 ? 1 : -1 : Math.sin(2*Math.PI*s.phase);
    const offset=active ? arc*(one ? reach : s.amplitude) : 0;
    const duration=(wave===2 || wave===3) && reach<6 ? 760 : 155;
    const blend=one && active && !s.from ? 1 : ease(Math.min(1,(now-s.changed)/duration));
    const limit=space<reach ? reach*(space/reach)**2*(2-space/reach) : reach;
    const taper=limit/reach;
    s.offset=THREE.MathUtils.clamp(s.from*(1-blend)+offset*blend*taper,-space,space);
    s.focus=THREE.MathUtils.clamp(s.fixed*(1-blend)+(wave===3 ? offset*blend*taper : 0),-space,space);
    if (!(s.offset || s.focus)) return eye;
    return {...point,x:point.x+s.offset,focusOffset:s.focus};
  }
  view.cancel=stop;
  view.recenter=pulse=>{
    stop(pulse);
    if (s) {
      s.mode=undefined;
      s.resume=s.last+820;
    }
  };
  view.capture=()=>s || stopped!==undefined ? {...s,stopped} : undefined;
  view.restore=snapshot=>{
    if (!snapshot && s?.mode===4) stop();
    if (snapshot?.stopped!==undefined) stopped=snapshot.stopped;
    s=Number.isFinite(snapshot?.last) ? {...snapshot} : undefined;
  };
  return view;
}

export function subjectLock() {
  const point=new THREE.Vector3();
  const target=new THREE.Vector3();
  const inverse=new THREE.Matrix4();
  const constraints={
    heat:[0,0,0,'Fresnel beam'],
    beams:[0,1.26,0,'Harbor tug'],
    ribbon:[16,2.54,19.62,'Chalet'],
    stack:[0,0,0,'Sunrise balloon'],
    ring:[0,0,0,'Eruption column'],
    deck:[0,18.9,0],
    columns:[0,0,0,'Supercell'],
    skyline:[28,.355,11],
  };
  let owner, node, pending, selected, slots=[], release, lastGain=0, lastOffset=0;
  function aim(picked,hit) {
    pending=undefined;
    if (!hit?.item || !picked || picked.expanded.visible) return;
    pending={id:hit.item.id,node:hit.subject,
      target:hit.point.clone().applyMatrix4(inverse.copy(hit.subject.matrixWorld).invert()),
      home:hit.point.clone().applyMatrix4(inverse.copy(picked.root.matrixWorld).invert())};
  }
  function change(id,selection) {
    selected=selection && pending?.id===id ? pending : undefined;
    if (!selection) release=undefined;
    else if (lastOffset) release={gain:lastGain,offset:lastOffset,elapsed:0};
    lastOffset=0;
    pending=owner=node=undefined;
    slots.length=0;
  }
  function detach() {
    if (selected) selected.node=undefined;
  }
  function locate(visible) {
    const {root,kind}=visible;
    const spec=constraints[kind];
    if (!spec) return;
    if (owner!==root) {
      owner=root;
      node=spec[3] ? root.getObjectByName(spec[3]) : root;
      slots=[];
      if (kind==='skyline') root.traverse(n=>{
        if (n.userData.roofY && (node===root || Math.abs(n.position.x)<Math.abs(node.position.x))) node=n;
      });
      if (kind==='deck') root.traverse(n=>{
        if (n.userData.motionId?.startsWith('lantern:')) slots.push(n);
      });
    }
    if (kind==='skyline' && node!==root) {
      node.localToWorld(point.set(0,node.userData.roofY,0));
      if (visible.phase.closeup) point.lerp(root.localToWorld(target.fromArray(spec)),visible.phase.closeup);
      return point;
    }
    if (kind==='columns' && node) {
      const {bank,profile}=node.material.uniforms;
      const {data,width}=profile.value.image;
      const i=Math.round((width-1)*.29),y=82*i/(width-1);
      return node.localToWorld(point.set(4+28*data[i*4]/255,y,-36+8*data[i*4+1]/255).addScaledVector(bank.value,y));
    }
    if (slots.length) {
      let main=slots[0];
      for (const slot of slots) if (slot.scale.x>main.scale.x) main=slot;
      return main.children[0].localToWorld(point.set(0,0,-1.32));
    }
    return node?.localToWorld(point.fromArray(spec));
  }
  function correction(pane) {
    const {camera,halfWidthMm,unitsPerMm}=pane;
    target.copy(point).applyMatrix4(camera.matrixWorldInverse);
    const distance=-target.z/unitsPerMm;
    const depth=camera.projectionMatrix.elements[0]*halfWidthMm;
    let curve=0;
    if (pane.arc) {
      const [radius,bend,length,start,,lateral,range,sign]=pane.arc;
      const y=target.copy(point).project(camera).y;
      const line=start+(1+sign*y)*(length-start)*.5;
      if (line<bend) {
        let lo=0,hi=bend;
        for (let i=0;i<14;i++) {
          const x=(lo+hi)*.5,angle=(bend-x)/radius;
          const flat=x+radius*(angle-Math.sin(angle));
          const rise=radius*(1-Math.cos(angle));
          curve=rise/(range-rise);
          if(flat+curve*(flat-lateral)<line) lo=x;
          else hi=x;
        }
      }
    }
    return THREE.MathUtils.clamp(depth/Math.max(distance,1)-1-curve,-.15,.2);
  }
  function stabilize(visible,passes,offset,delta=0) {
    if (!offset || passes.length!==2 || !locate(visible)) {
      release=undefined;
      lastOffset=0;
      return;
    }
    if (selected && !visible.expanded.visible) {
      let parent=selected.node;
      while(parent && parent!==visible.root) parent=parent.parent;
      if (parent) selected.node.localToWorld(target.copy(selected.target));
      else visible.root.localToWorld(target.copy(selected.home));
      point.lerp(target,1-(visible.phase.closeup||0));
    }
    const y=target.copy(point).project(passes[0].camera).y;
    let gain=correction(passes[y>=-1 ? 0 : 1]);
    if (!Number.isFinite(gain)) return;
    if (release) {
      release.elapsed+=Math.max(0,delta);
      if (release.offset*offset<=0 || release.elapsed>=180) release=undefined;
      else gain=THREE.MathUtils.lerp(release.gain,gain,ease(release.elapsed/180));
    }
    lastGain=gain;
    lastOffset=offset;
    for (const {camera,halfWidthMm} of passes) {
      camera.projectionMatrix.elements[8]-=gain*offset/halfWidthMm;
      camera.projectionMatrixInverse.copy(camera.projectionMatrix).invert();
    }
  }
  stabilize.detach=detach;
  stabilize.aim=aim;
  stabilize.change=change;
  return stabilize;
}
