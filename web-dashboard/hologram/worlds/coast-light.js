import { defaultEye } from '../eye.js';
import { artwork } from './artwork.js';
import * as THREE from 'three';
import { cloudDrift } from './coast-clock.js';
import { lastScenery, skyEye, skyPlane } from './firmament.js';

const tau=Math.PI*2;
const wrap=h=>THREE.MathUtils.euclideanModulo(h,24);

const defaultsSeat=defaultEye();
const tallest=1.4;

const backcloth=skyPlane(), viewer=new THREE.Vector3();

function anchorHorizon(light,{phase,root}) {
  const rays=light.horizonRays.value;
  light.farHeight.value=1;
  const pass=phase.passes?.[0];
  if (!phase.folded || !pass) {
    backcloth.place(phase,null,()=>lastScenery(root,'Atlantic swell'));
    const {skyOffset:{value:{x,y,z}},skyAxis:{value:axis}}=backcloth.uniforms;
    rays.set(1,0,-x*axis.y, 0,1,-y*axis.y, 0,0,1-z*axis.y);
    return;
  }
  const eye=skyEye(pass,viewer);
  const {seat,angle}=phase.config;
  const reference=seat??defaultsSeat;
  const level=light.waterLevel.value;
  const tilt=(angle-90)*Math.PI/180;
  const top=Math.sin(tilt),back=Math.cos(tilt);
  const depth=11.25;
  const y=reference.y-level,z=reference.z+47;
  const distance=eye.y*top+eye.z*back+depth;
  const offset=(reference.x??0)*(47*back-level*top-depth)/(y*top+z*back);
  const range=Math.hypot(y,z),s=y/range,c=z/range;
  light.farHeight.value=Math.min(tallest,1/c);
  const dx=(eye.x-offset)/distance;
  const dy=(c*(eye.y-reference.y)-s*(eye.z-reference.z))/distance;
  const dz=(s*(eye.y-reference.y)+c*(eye.z-reference.z))/distance;
  rays.set(
    1,-dx*top,-dx*back,
    0,c-dy*top,-s-dy*back,
    0,s-dz*top,c-dz*back
  );
}

function projectSun(light) {
  const {x,y,z}=light.sun.value;
  const shift=light.castShift.value;
  const dx=shift.x-x/Math.max(.12,y),dz=shift.y-z/Math.max(.12,y);
  const reach=Math.hypot(dx,dz);
  light.castAxis.value.set(dx/reach,dz/reach,reach,THREE.MathUtils.smoothstep(y,.055,.36));
}

export function coastLight(kit,hour) {
  const {time}=kit.phase;
  const light={
    daylight:{value:0}, twilight:{value:0}, sun:{value:new THREE.Vector3()},
    clockFrame:{value:new THREE.Matrix4()},lift:{value:0},waterLevel:{value:0},capeTurn:{value:0},sweepAngle:{value:0}, seconds:time, horizon:{value:.31},
    polar:{value:kit.textures?.acquire?.('polar') ?? null},
    moonRock:{value:kit.textures?.acquire?.('lunar') ?? null},
    trade:{value:kit.textures?.acquire?.('sealine') ?? null},
    grain:{value:kit.textures?.acquire?.('grain') ?? null},
    horizonRays:{value:new THREE.Matrix3()},
    farHeight:{value:1},
    perspective:{value:new THREE.Vector3(0,55,154)},
    rotor:{value:0},lensAxis:{value:new THREE.Vector2(1,0)},towerSun:{value:new THREE.Vector3()},
    lantern:{value:new THREE.Vector3()},extensionHeight:{value:0},
    castShift:{value:new THREE.Vector2()},castAxis:{value:new THREE.Vector4()},castShape:{value:new THREE.Vector4()},
    hour:{value:0},litStone:{value:new THREE.Vector2()},
  };
  const levels=kit.phase.soundLevels=[0,0];
  let actual=hour+.5, initial=actual, target=actual, elapsed=1, duration=1, requested=hour;
  function illuminate() {
    const fraction=wrap(actual)/24;
    const angle=tau*(fraction-.25);
    const altitude=Math.sin(angle);
    light.sun.value.set(-Math.cos(angle)*.79,.91*altitude+.085,-.63).normalize();
    light.daylight.value=THREE.MathUtils.smoothstep(altitude,-.29,.27);
    light.twilight.value=1-THREE.MathUtils.smoothstep(Math.abs(altitude),.035,.51);
    projectSun(light);
    light.hour.value=fraction;
    levels[0]=light.daylight.value;
    levels[1]=elapsed<1 ? Math.sign((target-initial)*Math.cos(angle))*light.twilight.value : 0;
  }
  kit.prepareView(eye=>{
    light.perspective.value.copy(eye);
    light.waterLevel.value=kit.root.matrixWorld.elements[13];
    anchorHorizon(light,kit);
    light.capeTurn.value=(kit.axis??kit.root).rotation.y;
  });
  kit.tick(t=>{
    light.sweepAngle.value=kit.phase.enabled ? -.19+t*tau/26 : .135;
  });
  illuminate();
  return {
    light,
    set(column) {
      if (requested===column) return;
      requested=column;
      initial=actual;
      target=column+.5+24*Math.floor((actual-column+11.5)/24);
      const span=Math.abs(target-initial);
      duration=330+span*52+470*THREE.MathUtils.smoothstep(span,5,9);
      elapsed=0;
    },
    advance(delta) {
      if (elapsed===1) return false;
      elapsed=delta>=500 ? 1 : Math.min(1,elapsed+Math.max(0,delta)/duration);
      actual=THREE.MathUtils.lerp(initial,target,THREE.MathUtils.smootherstep(elapsed,0,1));
      if (elapsed===1) initial=actual=target=wrap(target);
      illuminate();
      return elapsed<1;
    },
    get changing() {return elapsed<1;},
  };
}

const skyCode=()=>`
  precision mediump sampler2D;
  uniform sampler2D polar,trade;
  precision highp sampler2D;
  uniform sampler2D grain;
  precision mediump sampler2D;
  uniform sampler2D moonRock;
  uniform float daylight,twilight,horizon,seconds;
  ${artwork.breakersSky}
  varying vec3 direction;
  flat varying vec4 skyAim;
  ${cloudDrift}
  #define H highp
  precision mediump float;
  vec3 coastalSky(H vec3 dir) {
    bool fold=horizon>.2;
    H vec2 dxy=fold ? dir.yx : dir.xy;
    H float a1=atan(dxy.x,-dir.z);
    H float a2=asin(clamp(dxy.y*inversesqrt(dot(dir,dir)),-1.,1.));
    H vec2 ae=fold ? 5.26*vec2(a2,a1) : vec2(a1,a2+horizon);
    H float azimuth=ae.x,elevation=ae.y;
    H vec2 fw=fwidth(ae);
    H float uy=1.64*elevation+.056,crown=max(0.,uy-.69),lat=azimuth*.72-.03,edge=abs(lat)-.414;
    H vec2 uv=vec2(.5+lat,min(.69,uy)+.305*(1.-exp(-crown/.305)));
    float canopy=smoothstep(.11,.59,float(crown)),fringe=0.,vapor=0.,bank=0.;
    if (edge>0.) {
      uv.x=.5+sign(lat)*(.414+.079*(1.-exp(-edge/.079)));
      fringe=smoothstep(0.,.143,float(edge));
      vapor=clamp(float(elevation),0.,.75);
      bank=exp(-4.7*vapor);
    }
    float day=daylight,dusk=twilight;
    vec3 night=vec3(0.);
    H vec2 dx=dFdx(uv),dy=dFdy(uv);
    if (daylight<1.) {
      H float curtain=smoothstep(.3,.62,uv.y);
      H vec2 sway=vec2(.0065*sin(uv.y*17.+seconds*.61)+.0042*sin(uv.x*23.-seconds*.83),0.)*curtain;
      night=overhead(polar,uv+sway,dx,dy);
      float rays=.5+.5*float(sin(uv.x*61.+5.*sin(uv.x*13.-seconds*.31)-seconds*1.1)*sin(uv.x*27.+seconds*.47));
      night*=1.+curtain*smoothstep(.02,.16,night.g-.7*night.r)*(1.1*rays-.45);
      if (edge>0.) {
        H float t=seconds*.008,ev=clamp(elevation,0.,.75),drift=azimuth*8.1+ev*6.1+t;
        vec2 sheet=vec2(sin(vec2(drift,drift*2.7-.8*t)));
        float band=exp(-abs(vapor-(.38+.081*sheet.x+.022*sheet.y))*20.)*smoothstep(.19,.35,vapor);
        vec3 glowAir=vec3(.0017,.0041,.014)+bank*vec3(.021,.063,.127)+vec3(.001,.045,.055)*(band*(.6+.17*sheet.y+.12*float(sin(azimuth*94.+ev*8.+t))));
        night=mix(night,glowAir,fringe);
      }
      night=mix(night,vec3(.001,.003,.011),canopy);
      night*=(1.3+.92*night)*vec3(1.2,1.03,1.07);
      night+=night.g*vec3(.02,.36,.27)*(.5+.5*float(sin(uv.x*14.+seconds*.024+uv.y)));
      if (elevation>.04) {
        H vec2 px=ae*188.;
        H vec3 sc=fract(floor(px).xyx*vec3(.1031,.103,.0973));
        sc+=dot(sc,sc.yzx+33.33);
        H float rnd=fract((sc.x+sc.y)*sc.z);
        if (rnd>.879) {
          H float area=max(.085,.58*length(fw*188.));
          H float dist=length(fract(px)-(.15+.7*fract((sc.xy+sc.zz)*sc.yx)));
          float star=float(smoothstep(.879,1.,rnd)*(1.-smoothstep(0.,area+.101,dist))*min(1.,.022/(area*area)));
          star*=.71+.29*float(sin(seconds*.42+rnd*9777.));
          night+=star*vec3(.95,1.43,1.97)*smoothstep(.04,.25,float(elevation))/(1.+36.*night.g);
        }
      }
      H vec2 moon=ae-skyAim.xy;
      H float lunar=length(moon);
      if (lunar<.03125+2.5*(fw.x+fw.y)) {
        H vec2 m=moon/.0305;
        H vec3 n=normalize(vec3(m,sqrt(max(0.,1.-dot(m,m)))));
        H vec2 sp=vec2(atan(n.x,n.z)*.15915494,asin(clamp(n.y,-1.,1.))*.31830989);
        float maria=texture2D(moonRock,.5+sp).g;
        float disk=(.58+.48*max(0.,dot(vec3(n),vec3(.215,.18,.96))))*clamp(pow(max(maria,.02),4.32)*2.74,.145,1.27);
        night=mix(night,vec3(.74,.862,.945)*disk,float(1.-smoothstep(.0291,.0312,lunar)));
      }
      night+=vec3(.49,.77,.95)*dot(vec2(.016,.255),exp(vec2(float(lunar)*-10.,float(max(0.,lunar-.0305))*-99.)));
      if (twilight!=0.) night=mix(night,night.r*vec3(.94,.85,1.22)+vec3(.008,.014,.068),dusk*.89);
    }
    vec3 result=night+vec3(.001,.003,.005);
    if (daylight+twilight>0.) {
      H float glow=length(ae-skyAim.zw);
      float halo=0.,low=0.;
      if (twilight!=0.) {
        halo=exp(-float(glow)*3.7);
        low=exp(-abs(float(elevation))*5.1);
      }
      if (daylight>0.) {
        vec3 noon=overhead(trade,uv,dx,dy);
        noon=mix(mix(noon,vec3(.026,.136,.342)+bank*vec3(.22,.30,.28),fringe),vec3(.005,.049,.195),canopy);
        vec3 cirrus=noon*vec3(1.17,1.31,1.46);
        if (twilight!=0.) {
          vec3 rose=vec3(.082,.128,.314)+noon.b*vec3(.18,.241,.43)
            +vec3(.86,.169,.056)*low+noon.r*mix(vec3(.52,.14,.09),vec3(2.3,.77,.21),halo);
          cirrus=mix(cirrus,rose,dusk);
        }
        float sunL=27.*float(1.-smoothstep(.009,.013,glow))+dot(vec2(.74,.24),exp(float(glow)*vec2(-15.,-6.)));
        cirrus+=mix(vec3(1.,.91,.74),vec3(1.72,.55,.16),dusk)*clamp(noon.r*2.42,.21,1.)*sunL;
        result=mix(result,cirrus,day);
      }
      if (twilight!=0.) result+=dusk*vec3(.49,.104,.039)*low*(.61+halo);
    }
    if (elevation<.10546875+2.25*max(.001953125,fw.y)) result=headlands(result,azimuth,elevation,fw.y,skyAim.xz);
    return result;
  }
`;

export const coastGlow=`
  uniform vec3 sun;
  uniform float daylight,twilight;
  vec3 glow(float key,float upward) {
    vec3 beam=mix(vec3(1.92,1.74,1.45),vec3(2.2,1.06,.5),twilight*.8)*daylight;
    vec3 air=mix(vec3(.21,.29,.43)*(.45+.55*upward),mix(vec3(.2,.27,.32),vec3(.62,.72,.86),upward),daylight);
    return beam*key+air;
  }
`;

export function seascape(kit, {perspective,...sky}) {
  kit.sky=new THREE.ShaderMaterial({
    uniforms:sky, side:THREE.BackSide, depthWrite:false,
    vertexShader:`
      ${artwork.coast.seaDistance}
      uniform float hour,horizon;
      uniform vec3 sun;
      varying vec3 direction;
      flat varying vec4 skyAim;
      void main() {
        direction=horizonRays*position;
        float loc=hour*6.2831853;
        skyAim=vec4(moonAim(loc,horizon),solarAim(loc,sun.y));
        vec4 p=projectionMatrix*vec4(mat3(viewMatrix)*position,1.);
        gl_Position=p.xyww;
      }
    `,
    fragmentShader:`
      ${skyCode()}
      void main() {
        gl_FragColor=vec4(coastalSky(direction),1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  kit.release(()=>kit.sky.dispose());
}

export function rotatingOptic(material) {
  material.vertexShader=`
    #define main architectureVertex
    ${material.vertexShader}
    #undef main
    uniform vec2 lensAxis;
    void main() {
      architectureVertex();
      if (finish.x==5. && finish.y==1.) {
        vec3 lens=position;
        lens.y+=extensionHeight;
        lens.xz=mat2(lensAxis,vec2(-lensAxis.y,lensAxis.x))*position.xz;
        gl_Position=projectionMatrix*modelViewMatrix*vec4(lens,1.);
        vec3 center=(modelMatrix*vec4(0.,5.79+extensionHeight,0.,1.)).xyz;
        v=cameraPosition-center;
        n=normalize(mat3(modelMatrix)*vec3(lensAxis.x,0.,lensAxis.y));
      }
    }
  `;
  material.fragmentShader=`
    #define main architectureSurface
    ${material.fragmentShader}
    #undef main
    void main() {
      if (abs(finishData.x-5.)>.5 || finishData.y<.5) {
        architectureSurface();
        return;
      }
      float facing=clamp(dot(normalize(v),n),0.,1.);
      float flash=pow(facing,58.);
      float aperture=smoothstep(.19,.34,loc.x);
      float height=loc.y-5.79;
      float radius=length(vec2(height,min(abs(loc.x),abs(loc.z))));
      float bullseye=1.-smoothstep(.029,.16,radius);
      float rings=.5+.5*cos(157.*radius)*(1.-smoothstep(.008,.031,fwidth(radius)));
      float belts=.5+.5*cos(121.*(abs(height)-.083))*(1.-smoothstep(.011,.042,fwidth(height)));
      float grooves=mix(belts,rings,smoothstep(.285,.345,max(abs(loc.x),abs(loc.z))));
      float edge=1.-smoothstep(.182,.29,abs(height));
      float wick=exp(-31.*abs(height));
      vec3 brass=vec3(1.,.52,.14)*(.35+.54*grooves);
      vec3 white=vec3(1.,.965,.866);
      vec3 glass=brass+white*edge*(.32+.79*grooves+1.8*wick+1.64*bullseye);
      glass+=white*aperture*(1.7+flash*(3.6+5.9*bullseye));
      gl_FragColor=vec4(mix(glass,base*vec3(.72,.81,.91)+.32*grooves,daylight),1.);
      #include <tonemapping_fragment>
      #include <colorspace_fragment>
    }
  `;
}

export function shaft(kit,light,building) {
  const lens=new THREE.Vector3(0,5.79,0);
  const length=52, radius=1.42, spread=.057, flatten=.73;
  const volume=new THREE.CylinderGeometry(radius,radius+length*spread,length,24,1,false)
    .translate(0,-length/2,0).rotateZ(Math.PI*.5);
  const material=new THREE.ShaderMaterial({
    uniforms:{...light,intensity:{value:1}},
    side:THREE.FrontSide,transparent:true,premultipliedAlpha:true,blending:THREE.AdditiveBlending,depthWrite:false,
    vertexShader:`
      uniform float seconds,daylight,intensity,sweepAngle;
      varying vec3 pos;
      flat varying vec3 viewPoint;
      flat varying vec4 beamA,driftM;
      flat varying vec2 windOff;
      void main(){
        pos=position;
        vec3 d=cameraPosition-modelMatrix[3].xyz;
        vec3 c0=modelMatrix[0].xyz,c1=modelMatrix[1].xyz,c2=modelMatrix[2].xyz;
        viewPoint=vec3(dot(d,c0)/dot(c0,c0),dot(d,c1)/dot(c1,c1),dot(d,c2)/dot(c2,c2));
        vec3 eye=normalize(viewPoint*vec3(1.,${flatten},1.));
        float side=smoothstep(.07,.71,length(vec2(eye.z,eye.y*eye.y)));
        beamA=vec4(1./(${length}.*mix(.22,1.,side)),mix(.19,1.,side)*(.82+.23*eye.x),fract(sweepAngle*1.9098593),intensity*(1.-.982*daylight));
        float ca=cos(sweepAngle),sa=sin(sweepAngle);
        driftM=vec4(.006*ca+.004*sa,-.006*sa+.004*ca,-.0018*ca+.003*sa,.0018*sa+.003*ca);
        windOff=fract(vec2(-seconds*.017,seconds*.00442));
        gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);
      }
    `,
    fragmentShader:`
      uniform sampler2D grain;
      varying vec3 pos;
      flat varying vec3 viewPoint;
      flat varying vec4 beamA,driftM;
      flat varying vec2 windOff;
      const float aperture=${radius};
      const float slope=${spread};
      const float reach=${length}.;
      float exitDistance(vec3 d) {
        float r=aperture+slope*pos.x;
        float a=dot(d.yz,d.yz)-slope*slope*d.x*d.x;
        float b=dot(d.yz,pos.yz)-r*slope*d.x;
        float c=min(0.,dot(pos.yz,pos.yz)-r*r);
        float cap=(d.x>0. ? reach-pos.x : pos.x)/max(.00001,abs(d.x));
        float h=sqrt(max(0.,b*b-a*c));
        float side=b>0. ? -c/max(.00001,b+h) : (h-b)/max(.00001,a);
        return clamp(min(cap,side),0.,reach);
      }
      #define H highp
      precision mediump float;
      void main() {
        H vec3 d=normalize(pos-viewPoint);
        H float chord=exitDistance(d);
        H vec3 dp=d*(chord/7.),p=pos+.5*dp;
        H float r=aperture+slope*p.x,dr=slope*dp.x;
        H vec2 drift=vec2(dot(driftM.xy,p.xz),dot(driftM.zw,p.xz)+.021*p.y)+windOff;
        H vec2 dDrift=vec2(dot(driftM.xy,dp.xz),dot(driftM.zw,dp.xz)+.021*dp.y);
        H vec2 eWalk=exp(vec2(-.225,-.036)*p.x),eStep=exp(vec2(-.225,-.036)*dp.x);
        vec2 fog=vec2(0.);
        for(int i=0;i<7;i++) {
          H vec2 uvh=p.yz/r;
          vec2 uv=vec2(uvh);
          float y2=uv.y*uv.y,radial=uv.x*uv.x+y2,px=float(p.x);
          H float uy2=uvh.y*uvh.y;
          H float wPhase=beamA.z+uvh.y*(.75544938+uy2*(.019561239+uy2*.0016485245));
          float shadow=1.-smoothstep(.033,.118+.002*px,abs(float(fract(wPhase))-.5));
          float slit=1.-.76*shadow*smoothstep(3.39,3.86,px)*float(eWalk.y);
          H vec3 moisture=texture2D(grain,drift).rgb-vec3(.498,.492,.983);
          float veil=clamp(float(1.+dot(moisture,vec3(47.,28.,18.))),.13,2.18);
          float band=uv.x+.024*uv.y;
          H float bH=uvh.x+.024*uvh.y;
          float ribs=.76+.24*float(cos(24.*bH));
          float fade=max(0.,1.-float(p.x*beamA.x));
          float envelope=smoothstep(${radius},2.18,px)*slit*fade*fade*smoothstep(0.,.6,fade)*max(0.,1.-radial);
          vec2 ex=exp(vec2(-2.4*radial,-12.*band*band-3.8*y2));
          fog+=envelope*vec2(veil*ex.x*(.46+.54*ribs*ribs)+.32*ex.y,ex.y*float(eWalk.x));
          p+=dp; r+=dr; drift+=dDrift; eWalk*=eStep;
        }
        H vec2 fh=fog,flux=1.-exp(-fh*(min(chord,5.6)/7.*beamA.y)*vec2(.53,1.13));
        gl_FragColor=vec4((vec3(1.,.975,.917)*float(flux.x)+vec3(1.,.66,.26)*float(flux.y)*.51)*float(beamA.w),0.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const mesh=new THREE.Mesh(volume,material);
  mesh.name='Fresnel beam';
  mesh.renderOrder=9;
  mesh.userData.light=true;
  mesh.raycast=()=>{};
  mesh.scale.y=flatten;
  kit.root.add(mesh);
  const pivot=new THREE.Vector3(), up=new THREE.Vector3(0,1,0);
  const aimVector=new THREE.Vector3(), inverse=new THREE.Quaternion();
  function turn() {
    const a=light.sweepAngle.value, shift=light.castShift.value;
    const x=Math.cos(a),z=Math.sin(a);
    inverse.copy(building.quaternion).invert();
    aimVector.set(x,-x*shift.x-z*shift.y,z).applyQuaternion(inverse);
    light.lensAxis.value.set(aimVector.x,aimVector.z).normalize();
    const rotor=light.rotor.value=Math.atan2(aimVector.z,aimVector.x);
    mesh.quaternion.setFromAxisAngle(up,-rotor).premultiply(building.quaternion);
  }
  kit.tick(turn);
  function aim() {
    lens.y=5.79+light.extensionHeight.value;
    mesh.position.copy(lens).multiply(building.scale).applyQuaternion(building.quaternion).add(building.position);
    light.lantern.value.copy(mesh.position);
    const {x,y}=building.scale;
    const vertical=y/Math.sqrt(1+light.castShift.value.lengthSq());
    light.castShape.value.set(building.position.y,mesh.position.y-.49*vertical,mesh.position.y+.57*vertical,x);
    projectSun(light);
    turn();
    light.towerSun.value.copy(light.sun.value).applyQuaternion(inverse);
  }
  function poseBuilding(prepare) {
    const {phase}=kit;
    const rise=phase.config?.tabletop && phase.folded ? 1-.57*THREE.MathUtils.smoothstep(phase.closeup||0,0,1) : 0;
    const config=phase.config, seat=config?.seat, yaw=(kit.axis??kit.root).rotation.y;
    const y=seat?.y??config?.eyeY??314, z=seat?.z??config?.eyeZ??223;
    const slope=y/Math.max(1,z);
    const room=.26+.74*THREE.MathUtils.smoothstep(z,83,236);
    const incline=THREE.MathUtils.smoothstep(Math.atan(slope),.28,.95)*Math.min(1,1.46/Math.max(.01,slope));
    const stand=THREE.MathUtils.clamp((config?.angle??134.06)-105.5,4,32);
    const sweep=(1-THREE.MathUtils.smoothstep(light.lift.value,26,48))*THREE.MathUtils.smoothstep(z,132,198);
    const bank=THREE.MathUtils.lerp(19*incline,stand*(.6+.4*incline),sweep);
    const pitch=THREE.MathUtils.degToRad(bank)*room*(phase.folded && config?.tabletop ?
      1-THREE.MathUtils.smoothstep(phase.closeup||0,0,1) : 0);
    const c=Math.cos(yaw),sine=Math.sin(yaw);
    building.quaternion.setFromAxisAngle(pivot.set(-c,0,-sine),pitch);
    const s=building.scale.x/1.27;
    const height=(1+.24*rise)/(Math.cos(pitch)+(.68+.25*(1-room))*slope*Math.sin(pitch));
    let span=height*s;
    if (prepare) {
      light.castShift.value.set(sine,-c).multiplyScalar(Math.tan(pitch));
      light.extensionHeight.value=4.12*rise;
      const glass=phase.passes?.[0];
      if(rise && config.stripMm>0 && glass?.farMm>0) {
        const a=(config.angle-90)*Math.PI/180;
        const margin=(glass.arc ? glass.farMm-glass.arc[2] : glass.nearMm)+.38;
        const high=Math.min(680,y+40),near=Math.max(120,z-32);
        const h=Math.sin(a),k=Math.cos(a);
        const top=near+margin*h,back=margin*k-high;
        const base=pivot.copy(building.position).applyMatrix4(kit.root.matrixWorld);
        const axis=aimVector.copy(up).applyQuaternion(building.quaternion)
          .add(building.position).applyMatrix4(kit.root.matrixWorld).sub(base);
        const along=top*axis.y+back*axis.z;
        const across=Math.sqrt(Math.max(0,(top*top+back*back)*axis.lengthSq()-along*along));
        const gain=along*(5.5+light.extensionHeight.value);
        const needed=margin*(h*high+k*near)-top*base.y-back*base.z+across*.37*1.27*s;
        if(gain>0) span+=Math.max(0,Math.min(needed/gain-span,span))
          *THREE.MathUtils.smoothstep(building.position.y,5,9.52)
          *(1-THREE.MathUtils.smoothstep(phase.closeup||0,0,.7));
      }
    }
    building.scale.set(1.27*s,span,1.27*s);
    if (prepare) aim();
  }
  kit.phase.poseSubject=()=>poseBuilding(false);
  kit.prepareView(()=>poseBuilding(true));
  kit.animate(t=>{
    const open=THREE.MathUtils.smootherstep(t,.43,.77);
    aim();
    mesh.visible=open>0;
    material.uniforms.intensity.value=open;
  });
  return mesh;
}
