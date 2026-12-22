import { prepareLayout } from './scene-view.js';
import { scenicProfile, scenicHorizon, stageReach } from './scenic-depth.js';
import { hoists } from './hoist-clock.js';
import * as THREE from 'three';
import { carvedGeometry, finishMaterial, sculpture } from './sculpture.js';
import { artwork } from './artwork.js';
import { finish, hoistShadow, sunlight, surface, sightline, portDepth } from './port-light.js';
import { banks, shipyard, derrick, quayLights } from './port-yard.js';
import { flare, pilot, tow } from './port-tide.js';
import { seaSurface, surfaceVertex, wakeField } from './wash-surface.js';
import { fleet, passage, waterline, displacement, beacon, wakePlacement } from './port-current.js';
import { skyPlate, skyStep } from './firmament.js';
import { feeder } from './port-feeder.js';
import { quayWater } from './port-quay.js';
import { berthDeck } from './port-channel.js';
import { layers } from './crossing.js';
import { inTheWay } from './frame-flight.js';
import { tugLane, tugTops } from './tug-clock.js';

const swellSpeed = 1.9, swellTile = .019;
const crossed = [[.82,.5724],[-.5724,.82]];

export function waveDrift(tile,bearing,frame) {
  const speed = swellSpeed*Math.sqrt(swellTile*tile), angle = bearing*Math.PI/180;
  const run = [-speed*Math.sin(angle),-speed*Math.cos(angle)];
  return `vec2(${[0,1].map(i=>(frame[0][i]*run[0]+frame[1][i]*run[1]).toFixed(5))})`;
}
const straight = [[1,0],[0,1]], turned = [[0,1],[1,0]];

export const keel = {stern:'15.', bow:'15.5', beam:'3.1'};
export const castShade = [1.88,3.18];
const nearShip = 44**2;
export const tugFootprint = {center:1.5, radius:5.05};

function swell(kit, lane, tug, motion, ship, { noise, setback, hoist, hoists, reaches, shadow, material: quay }) {
  const {scenicLift,scenicPlane,portFrame}=quay.uniforms, origin=new THREE.Vector3(), shoreline=new THREE.Vector3(), skySlope=new THREE.Vector3();
  const portAxis=quay.uniforms.portAxis.value, swing=new THREE.Vector2(0,1);
  prepareLayout(kit,(eye,live)=>{
    const yaw=kit.root.rotation.y;
    swing.set(Math.sin(yaw),Math.cos(yaw));
    const depth=portDepth(kit);
    portAxis.set(swing.x,-swing.y,depth,kit.phase.folded ? .448 : 0);
    if(kit.phase.config?.mode==='flat'){
      const horizontal=Math.hypot(eye.x,eye.z);
      if(horizontal>1) portAxis.set(-eye.x/horizontal,-eye.z/horizontal,depth,0);
    }
    const end=portAxis.z*(1-(1-sightline.compression)*portAxis.w);
    scenicHorizon(kit,end,live,origin,skySlope);
    origin.lerp(shoreline.set(portAxis.x*end,0,portAxis.y*end),1-skyStep(kit.phase.passes?.[0]));
  });
  const dawn = {
    portAxis:quay.uniforms.portAxis, swing:{value:swing}, eye:{value:origin}, skySlope:{value:skySlope},
    sunrise:{value:kit.textures?.acquire?.('sunrise') ?? null}, sea:{value:noise}, clock:kit.phase.time,
  };
  const material = new THREE.ShaderMaterial({
    uniforms: {
      ...motion, ...dawn, viewer:motion.eye, scenicLift, scenicPlane, portFrame, quayPose:quay.uniforms.quayPose,
      northsea:{value:kit.textures?.acquire?.('northsea') ?? noise},
      hoist, hoists:{value:hoists}, setback:{value:setback}, ...shadow.uniforms,
      boat: { value: tug.position },
      feeder: {value:ship.position}, axis:{value:new THREE.Vector2(Math.cos(ship.rotation.y),-Math.sin(ship.rotation.y))},
      reaches: { value: reaches }, pitch: { value: lane }, edge: { value: lane*(kit.exhibit.items.length-1)/2 },
      style: { value: ['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style) },
      fleet: quay.uniforms.fleet, trails: quay.uniforms.trails,
    },
    vertexShader: surfaceVertex,
    fragmentShader: `
      varying vec2 shore;
      varying vec3 breaker;
      uniform sampler2D sea;
      uniform float clock, edge, pitch, style, hoist, reaches[9];
      vec2 deckSpan(float row) {
        float reach = reaches[int((row+edge)/pitch+.5)];
        return vec2(reach-${berthDeck.length/2}.,reach+${berthDeck.length/2}.)*.5;
      }
      ${scenicProfile}
      uniform vec3 boat, eye, viewer, feeder;
      uniform sampler2D sunrise, northsea;
      uniform vec2 axis;
      uniform vec4 fleet[${fleet.length}], trails[${fleet.length}];
      ${sunlight}
      ${hoistShadow}
      ${skyPlate}
      ${artwork.waterfront.dawn}
      ${artwork.waterfront.rollingLight}
      ${tow}
      ${quayWater}
      float hullClearance(vec2 p){
        return max(max(-p.x-${keel.stern},p.x-${keel.bow}),abs(p.y)-${keel.beam});
      }
      float hull(vec2 p){
        float end = max(-p.x-${keel.stern},p.x-${keel.bow});
        float bow = max(0.,p.x-9.)*.154;
        float stern = max(0.,-p.x-13.4)*.625;
        return max(end,abs(p.y)-${keel.beam}+bow*bow*2.72+stern*stern*.94);
      }
      vec3 berthShadow(vec3 water,vec2 berth,mat2 frame,float lift){
        if(hullClearance(berth)-${castShade[1]}*length(shadowDirection)+lift>=.8) return water;
        float shade = min(hull(berth-frame*shadowDirection*${castShade[0]}),hull(berth-frame*shadowDirection*${castShade[1]})+.43);
        return water*(.28+.72*smoothstep(-.17,.72,shade+lift));
      }
      float boxShade(vec2 p,vec2 downSun,vec2 box,vec2 level){
        float drop=clamp(dot(p,downSun)/dot(downSun,downSun),level.x,level.y);
        vec2 local=p-downSun*drop;
        float soft=.22+.11*drop;
        vec2 cover=smoothstep(-soft,soft,local+box)-smoothstep(-soft,soft,local-box);
        return cover.x*cover.y;
      }
      vec3 tugShadow(vec3 water,vec2 d,vec2 downSun,float surge){
        vec2 aft=d+surge-downSun*boat.y;
        vec2 footprint=aft-downSun*${tugFootprint.center};
        if(dot(footprint,footprint)>=${(tugFootprint.radius**2).toFixed(2)}) return water;
        float cabin=boxShade(aft-vec2(.4,0.),downSun,vec2(1.19,1.04),vec2(.76,3.05));
        float mast=boxShade(aft+vec2(.42,0.),downSun,vec2(.3),vec2(2.88,4.57));
        float shade=1.-smoothstep(-.32,.32,tugHull(aft-downSun*.92)-${flare});
        return water*(1.-.65*max(max(shade,cabin),.76*mast));
      }
      ${passage}
      ${wakePlacement}
      const vec2 moored = vec2(-.012,.04);
      ${waterline}
      ${displacement}
      ${beacon}
      vec3 afloat(vec3 water,vec2 q,vec3 wave,WakePose vessel,float pixel){
        vec2 offset = q-vessel.center;
        if(dot(offset,offset)>${nearShip}.*vessel.scale*vessel.scale) return water;
        vec3 shift = vessel.motion/vessel.scale;
        mat2 turn = vessel.turn;
        vec2 d = turn*(offset/vessel.scale-shift.xz);
        vec2 course = wakeCourse(d,vessel.bend);
        float limit = max(course.x>0. ? course.x-6.66 : d.x-2.,abs(course.y));
        if(limit>18.) return water;
        vec3 ambient = water;
        float keel = skin(d);
        vec2 drift = turn*((shore-viewer.xz)/max(25.,viewer.y)+wave.xy*.84);
        vec2 image = d+turn*wave.xy*.53+drift*shift.y;
        vec2 bridge = crossing(image+vec2(10.45,0.),drift,vec2(1.9,2.61),vec2(2.,6.));
        vec2 hold = crossing(image-vec2(1.,0.),drift,vec2(9.2,2.59),vec2(1.85,vessel.scale<.6?3.:5.));
        float glitter = smoothstep(-.13,.29,wave.x+wave.y);
        float stem = skin(image+drift*1.16);
        float pane = smoothstep(.12,.81,sin((image.x+drift.x*hold.x)*.85));
        water = mix(water,mix(vec3(.017,.057,.083),vec3(.28,.073,.019),pane),hold.y*.61);
        water = mix(water,vec3(.43,.29,.15)+amber*glitter,bridge.y*.51);
        water = mix(water,vec3(.007,.021,.032)+vec3(.31,.04,.01)*glitter,.83*(1.-smoothstep(-.17,.67,stem)));
        water *= .24+.76*smoothstep(.0,1.48,keel+.43*wave.x);
        vec2 lamp = image+drift*5.09-vec2(13.91,0.);
        water += amber*glitter*1.83/(1.+dot(lamp,lamp)*2.9);
        water = wash(water,d,course,keel,wave,pixel/vessel.scale,1.-shift.y*1.56,23.);
        return mix(water,ambient,max(vessel.faded,smoothstep(14.,18.,limit)));
      }
      vec3 strait(vec3 water,vec2 q,float pixel,vec3 seaState,float crest){
        vec2 wave=seaState.xy;
        float bank = length(max(vec2(abs(q.x)-94.,-60.-q.y),vec2(0.)));
        vec3 dock = vec3(0.);
        float gap;
        ${banks.map(([x,z,end])=>`
          gap = max(max(${Math.abs(x)}.-q.x*${Math.sign(x)}.,abs(q.x)-64.),max(q.y+${-z}.,${end}.-q.y));
          if(gap<bank){ bank=gap; dock=vec3(${x},${z},${end}); }`).join('')}
        vec2 drift = (shore-viewer.xz)/max(25.,viewer.y)+wave*.51;
        vec2 hotel = crossing(q-vec2(38.,-92.),drift,vec2(11.8,4.8),vec2(.3,24.6));
        vec2 west = crossing(q-vec2(-48.,-91.),drift,vec2(11.6,13.4),vec2(.1,19.));
        float glass = q.x+drift.x*hotel.x-38.;
        float pier = 1.-smoothstep(2.53,3.18,abs(mod(glass+4.,8.)-4.));
        float gilt = smoothstep(-.62,.62,sin(glass*3.9))*smoothstep(.03,.33,wave.y);
        water = mix(water,vec3(.031,.058,.064)+amber*(.095+.64*gilt),.78*hotel.y*max(pier,smoothstep(22.7,23.6,hotel.x)));
        water = mix(water,vec3(.048,.063,.082)+amber*(.079+.52*gilt),.81*west.y);
        float fringe = smoothstep(.0,7.,bank+wave.y*4.);
        water *= .28+.72*fringe;
        if(dock.x!=0. && bank<8.) {
          float beaconLight = beacons(q,dock,drift,wave);
          water += amber*beaconLight*(.13+1.86*crest)*(1.-smoothstep(4.,8.,bank));
        }
        water += vec3(.11,.18,.19)*exp(-abs(bank-.81+wave.y)*2.4)*crest;
        for(int i=0;i<${fleet.length};i++) {
          vec4 ship = fleet[i], trail = trails[i];
          vec2 offset = q-ship.xy;
          float faded = clamp(1.+trail.w*.25,0.,1.);
          if(faded<1. && dot(offset,offset)<${nearShip}.*ship.w*ship.w)
            water = afloat(water,q,seaState,wakePose(ship,mat2(1.),vec2(0.),vec3(0.,trail.z*ship.w,0.),trail.xy,faded),pixel);
        }
        return water;
      }
      vec3 basin(vec2 p,float pixel,float depth){
        float reach = max(0.,depth-.36);
        vec2 offshore = p+portAxis.xy*(portAxis.z*.29*reach*reach/(1.19-depth));
        mat2 crosswind = mat2(${crossed.flat()});
        vec3 tide = texture2D(northsea,offshore*${swellTile}+clock*${waveDrift(swellTile,24,straight)}).rgb-.502;
        vec3 wave = texture2D(northsea,crosswind*offshore*.058+clock*${waveDrift(.058,-21,crossed)}+tide.xy*.021).rgb-.502;
        vec3 chop = texture2D(northsea,p.yx*.164+clock*${waveDrift(.164,63,turned)}+wave.xy*.024).rgb-.502;
        vec3 ripple = texture2D(northsea,crosswind*p*.43+clock*${waveDrift(.43,-74,crossed)}+chop.rg*.018).rgb-.502;
        vec3 bubbles = texture2D(sea,p*.121+wave.xy*.015+clock*${waveDrift(.121,24,straight)}*.2).rgb;
        vec2 slope = tide.rg*.39+wave.rg*crosswind*.32+chop.gr*.23+ripple.rg*crosswind*.134;
        vec2 offset = p-boat.xz;
        mat2 heading = mat2(course.x,-course.y,course.y,course.x);
        vec2 d = heading*offset;
        float keel = tugHull(d);
        vec2 site=terminal(p);
        bool inStrait=site.y<-59. && abs(p.x)<113.;
        bool inBasin=!inStrait && p.y<=69. && abs(p.x)<=96.;
        bool nearWake=dot(offset,offset)<441.;
        mat2 frame = mat2(axis.x,-axis.y,axis.y,axis.x);
        vec2 berth = frame*(p-feeder.xz);
        float raised=smoothstep(.04,.77,hoist);
        float row=0.,pier=0.,wall=0.,ship=0.,dist=0.,landing=0.;
        if(inBasin || nearWake) {
          row = clamp(floor((p.y+edge)/pitch+.5)*pitch-edge,-edge,edge);
          float feet=min(abs(abs(p.x)-34.35),abs(abs(p.x)-12.5));
          vec2 deck=deckSpan(row);
          pier=mix(max(abs(p.x-deck.x)-deck.y,abs(p.y-row)-1.53),
            max(feet-.57,abs(p.y-row)-1.2),raised);
          wall = max(max(abs(site.x)-94.,max(-60.-site.y,site.y-65.)),min(37.3-abs(site.x),site.y+27.));
          ship = hull(berth);
          dist = max(0.,min(ship,min(pier,wall)));
          landing=terminalReach(p);
          if(landing<2.5) dist=min(dist,max(0.,landingGap(p)));
        }
        ${wakeField}
        vec3 n = normalize(vec3(slope.x,1.,slope.y));
        vec4 point=scenicPoint(vec4(surfacePoint,1.));
        vec3 ray = normalize(viewer*point.w-point.xyz);
        vec3 reflectRay = reflect(-ray,n);
        float crest=clamp(.43+.64*tide.z+.53*wave.b+.84*slope.y,0.,1.);
        vec3 water=openWater(depth,n,ray,reflectRay,crest,textureFoam,pixel);
        vec3 swell=vec3(slope*2.08,textureFoam);
        if(abs(site.x)>82. && abs(site.x)<136. && abs(site.y)<90.) water=straitLights(water,site,(shore-viewer.xz)/max(60.,viewer.y)+slope*1.27,swell.xy,crest);
        if(inStrait) {
          vec3 distant=strait(water,site,pixel,swell,crest);
          return mix(distant,water,smoothstep(95.,112.,abs(p.x)));
        }
        if(p.y>61.) {
          water=afloat(water,p,swell,wakePose(outboundShip,frame,feeder.xz,current(outboundShip),moored,0.),pixel);
        }
        if(site.y>52. && site.y<78. && abs(p.x)>21. && abs(p.x)<88.) water=landingLight(water,site,(shore-viewer.xz)/max(25.,viewer.y),swell.xy,crest);
        if(!inBasin) return water;
        vec2 beneath=p-hoist*shadowDirection;
        float rz=clamp(floor((beneath.y+edge)/pitch+.5)*pitch-edge,-edge,edge);
        vec2 shaded=deckSpan(rz);
        float shadow=max(abs(beneath.x-.51-shaded.x)-shaded.y,abs(beneath.y-rz-.47)-1.58);
        float penumbra=.47+hoist*.146;
        water*=mix(.39,.668,raised)+mix(.61,.332,raised)*smoothstep(-penumbra*.47,penumbra,shadow+.59*slope.x);
        water*=mix(1.,.51+.49*smoothstep(.0,1.17,pier+.36*slope.y),raised);
        float castShadow = 0.;
        if(wall<16.) {
          vec2 footprint = site+.24*slope-shadowDirection*.56;
          castShadow = yardShade(footprint)*(1.-smoothstep(13.,16.,wall));
        }
        castShadow = max(castShadow,craneShade(p+vec2(0.,setback.y)+.24*slope-shadowDirection*.56));
        water *= 1.-.61*castShadow;
        water*=hoistShade(p,0.);
        water *= .23+.77*smoothstep(.0,1.63,dist+.25*slope.y);
        water *= .21+.79*smoothstep(-.08,.95,keel+surge);
        if(dot(d,d)<64.) water=tugShadow(water,d,heading*shadowDirection,surge);
        water=berthShadow(water,berth,frame,slope.y);
        float scatter = smoothstep(-.34,.28,.72*ripple.b+.84*wave.g+.49*chop.b+.38*(bubbles.g-.5));
        vec2 direction = mix(-ray.xz,reflectRay.xz,.65)/max(.117,ray.y+.67*(reflectRay.y-ray.y));
        if(landing<14.) water=mix(landingLightOnWater(water,p,direction,slope,scatter),water,smoothstep(9.,14.,landing));
        vec2 drift = frame*direction;
        if(inReflection(berth,drift,vec2(16.1,3.7),6.)) {
          vec2 reflected = berth+drift*1.02;
          float image = 1.-smoothstep(-.13,.54,hull(reflected));
          vec2 bridge = crossing(berth+vec2(10.45,0.),drift,vec2(1.75,2.55),vec2(1.81,6.));
          vec2 hold = crossing(berth-vec2(1.05,0.),drift,vec2(9.23,2.59),vec2(1.86,3.93));
          vec3 cargo = mix(vec3(.009,.044,.062),vec3(.23,.069,.012),step(.53,fract((berth.x+hold.x*drift.x)*.271)));
          water = mix(water,cargo,hold.y*(.19+.37*scatter));
          water = mix(water,vec3(.38,.31,.24),bridge.y*(.23+.39*scatter));
          water = mix(water,mix(vec3(.007,.017,.027),vec3(.29,.038,.01),scatter),image*.76);
        }
        if(dot(offset,offset)<1024.) water=launch(water,d,heading*direction,boat.y,scatter,offset);
        vec2 spot = vec2(mod(p.x+2.5,5.)-2.5,abs(p.y-row)-1.5)+slope*.73;
        vec2 lit = deckSpan(row);
        float lantern = (1.-smoothstep(.0,.83,length(spot*vec2(2.4,1.))))*(1.-smoothstep(lit.y-1.,lit.y,abs(p.x-lit.x)));
        lantern*=1.-.98*raised;
        vec2 reflectedLamp = p+direction*(.928+hoist);
        float lampRow = clamp(floor((reflectedLamp.y+edge)/pitch+.5)*pitch-edge,-edge,edge);
        vec2 light = vec2(mod(reflectedLamp.x+2.5,5.)-2.5,abs(reflectedLamp.y-lampRow)-1.31);
        vec2 lampDeck = deckSpan(lampRow);
        lantern += (.93-.41*raised)*(1.-smoothstep(.025,.31,length(light)))*(1.-smoothstep(lampDeck.y-1.,lampDeck.y,abs(reflectedLamp.x-lampDeck.x)));
        vec2 quaySample = vec2(p.x,p.y+${-quayLights.z}+setback.y)+slope*1.83;
        float quayX = clamp(floor(quaySample.x/${quayLights.pitch}.+.5),-${quayLights.pairs}.,${quayLights.pairs}.)*${quayLights.pitch}.;
        vec2 quay = quaySample-vec2(quayX,0.);
        lantern += 1.-smoothstep(.0,1.92,length(quay*vec2(2.9,1.)));
        water += amber*lantern*scatter*1.32;
        float froth = (1.-smoothstep(.0,.36,dist+surge))*(.13+.17*max(0.,wave.b));
        float foam = smoothstep(.09,.72,.41+textureFoam+.29*wake)*min(1.,froth+wake);
        water = mix(water,vec3(.59,.81,.82)*(.69+.43*bubbles.b),foam);
        if(abs(berth.x+10.)<30. && abs(berth.y)<12.)
          water = wash(water,berth,wakeCourse(berth,moored),ship,vec3(slope*2.,textureFoam),pixel,.58,8.);
        return water;
      }
      void main(){
        float along=dot(shore,portAxis.xy);
        float restore=max(0.,along-${sightline.compression}*portAxis.z)*portAxis.w/(1.-portAxis.w);
        vec2 p=shore+restore*portAxis.xy;
        float pixel = length(fwidth(p));
        float depth=min(1.,(along+restore)/portAxis.z);
        vec3 water=basin(p,pixel,depth);
        if(style==1.) water = mix(water,vec3(.25,.46,.49),.56);
        if(style==2.) water *= vec3(.82,.62,.64);
        if(style==3.) {
          vec2 line = abs(fract(p*.25)-.5);
          water = water*.32+vec3(.02,.27,.39)*(1.-smoothstep(.0,.028,min(line.x,line.y)));
        }
        gl_FragColor = vec4(water,1.);
        ${finish}
      }`,
    side: THREE.DoubleSide,
  });
  kit.sky=new THREE.ShaderMaterial({
    side:THREE.BackSide,depthWrite:false,
    uniforms:{...dawn,horizon:{value:0}},
    vertexShader:`
      varying vec3 bearing;
      void main(){
        bearing=position;
        vec4 p=projectionMatrix*vec4(mat3(viewMatrix)*position,1.);
        gl_Position=p.xyww;
      }
    `,
    fragmentShader:`
      varying vec3 bearing;
      uniform vec3 eye;
      uniform float clock;
      uniform sampler2D sunrise,sea;
      ${skyPlate}
      ${artwork.waterfront.dawn}
      void main(){
        vec2 local=mat2(swing.y,swing.x,-swing.x,swing.y)*bearing.xz;
        gl_FragColor=vec4(estuary(vec3(local.x,bearing.y,local.y)),1.);
        ${finish}
      }
    `,
  });
  kit.release(()=>kit.sky.dispose());
  const haze = new THREE.Mesh(new THREE.PlaneGeometry(194,92,1,2),new THREE.ShaderMaterial({
    uniforms: material.uniforms,
    transparent: true, depthWrite: false,
    vertexShader: `
      ${scenicProfile}
      varying vec2 plane;
      uniform mat4 portFrame;
      void main(){
        vec2 axis=scenicLift.w>0. ? scenicPlane.xz : vec2(0.,-1.);
        vec2 right=vec2(-axis.y,axis.x);
        vec2 center=vec2(0.,-86.);
        vec2 extent=vec2(97.,46.);
        float far=dot(abs(axis),extent);
        float reach=position.y==0. ? clamp((scenicLift.w>0. ? -scenicPlane.w : ${stageReach}.)-dot(axis,center)-1.56*scenicPlane.y,-far,far) : sign(position.y)*far;
        plane=center+right*(sign(position.x)*dot(abs(right),extent))+axis*reach;
        vec4 site=scenicPoint(vec4(plane.x,1.56,plane.y,1.));
        gl_Position=projectionMatrix*viewMatrix*portFrame*site;
      }`,
    fragmentShader: `
      varying vec2 plane;
      uniform sampler2D sea;
      uniform float clock;
      uniform vec2 setback;
      uniform vec4 portAxis;
      void main(){
        float restore=max(0.,dot(plane,portAxis.xy)-.365*portAxis.z)*portAxis.w/(1.-portAxis.w);
        vec2 p=plane+restore*portAxis.xy;
        vec2 field=vec2(p.x,-86.-p.y);
        vec2 wind = field-vec2(.73,.13)*clock;
        vec2 low = texture2D(sea,wind*vec2(.00031,.00081)).rg;
        float curl = texture2D(sea,(wind+low*6.)*vec2(.0012,.0021)).r;
        float vapor = smoothstep(.24,.81,.69*low.g+.31*curl);
        float banks = smoothstep(60.,73.,86.+field.y-setback.y);
        float alpha = (1.-smoothstep(12.,35.,abs(field.y)))*(1.-smoothstep(55.,85.,abs(field.x)));
        alpha *= 1.-smoothstep(portAxis.z-9.,portAxis.z,dot(p,portAxis.xy));
        vec3 sun = mix(vec3(.14,.235,.315),vec3(.57,.328,.163),low.r);
        gl_FragColor = vec4(sun,.097*banks*alpha*(.28+.72*vapor));
        ${finish}
      }`,
  }));
  haze.name = 'Drifting sea mist';
  haze.renderOrder = layers.held;
  haze.position.set(0,1.56,-86);
  haze.rotation.x = -Math.PI/2;
  haze.userData.light = true;
  haze.raycast = () => {};
  kit.root.add(haze);
  const ocean = new THREE.Mesh(seaSurface(),material);
  ocean.renderOrder = 1;
  ocean.name = 'Singapore Strait';
  ocean.userData.light = true;
  ocean.raycast = () => {};
  kit.root.add(ocean);
}


export function breakwater(kit,batch,lane) {
  batch.lane = lane;
  const tug = sculpture(kit,carvedGeometry(kit,'Harbor tug',artwork.tug),finishMaterial(kit,'PORT'),'Harbor tug');
  Object.assign(tug.userData,{crosses:true,roams:'sea'});
  tug.scale.setScalar(1.6);
  Object.assign(inTheWay(kit,tug,[[-1.6,.4,0,1],[-.5,1.2,0,1.75],[1.2,1,0,1.3],[1.9,.4,0,.9]]),{lane:tugLane(new THREE.Vector2(),new THREE.Vector2()),tops:tugTops});
  const radar=new THREE.Vector2(1,0);
  tug.material.uniforms.hullPose={value:tug.matrix};
  tug.material.uniforms.radar={value:radar};
  kit.tick(t=>radar.set(Math.cos(2.51*t),Math.sin(2.51*t)));
  const bridgeRoof = 6.09;
  const lowMast = new THREE.Matrix4().makeScale(1,.5,1).setPosition(0,bridgeRoof/2,0);
  const ship = feeder(()=>batch((part,y,kind)=>{
    if(kind!==surface.horizon && y>bridgeRoof) part.premultiply(lowMast);
  }));
  ship.position.z = 36.7;
  const frames=[[-13.5,2.5],[-12,3],[-8.5,3.3],[-5,3.3],[-1.5,3.3],[2,3.3],[5.5,3.3],[9,3.2],[11.5,2.7],[14,1.6]],{x,z}=ship.position,{y:yaw}=ship.rotation,sway=.25;
  Object.assign(inTheWay(kit,ship,[[-12,2.6,0,4.6],[-6,2,0,3.6],[12,2,0,3.6]]),{berth:frames.map(([along,beam])=>[x+along*Math.cos(yaw),z-along*Math.sin(yaw),beam+sway]),tops:frames.map(([along,beam])=>[along,beam,bridgeRoof])});
  const motion=pilot(kit,tug);
  shipyard(kit,batch,tug,motion.trail.value);
  for (const [slot,hoist] of hoists.entries()) derrick(kit,batch,hoist,slot);
  batch.shadow.seal();
  swell(kit,lane,tug,motion,ship,batch);
}
