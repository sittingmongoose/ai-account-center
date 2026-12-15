import * as THREE from 'three';
import { carvedGeometry, finishMaterial, sculpture } from './sculpture.js';
import { artwork } from './artwork.js';
import { finish, hoistShadow, sunlight, surface } from './port-light.js';
import { banks, shipyard, derrick } from './port-yard.js';
import { pilot, tow } from './port-tide.js';
import { seaSurface, surfaceVertex, wakeField } from './wash-surface.js';
import { passage, waterline, displacement, beacon, departing } from './port-current.js';
import { skyPlate } from './firmament.js';
import { feeder } from './port-feeder.js';

function swell(kit, lane, tug, motion, ship, { noise, setback, hoist, hoists, shadow, material: quay }) {
  const portAxis=quay.uniforms.portAxis.value, swing=new THREE.Vector2(0,1);
  kit.prepareView(eye=>{
    const yaw=kit.root.rotation.y;
    swing.set(Math.sin(yaw),Math.cos(yaw));
    const depth=Math.max(129/Math.max(.2,kit.root.scale.x),129+27*(kit.phase.closeup||0));
    portAxis.set(swing.x,-swing.y,depth,kit.phase.folded ? .448 : 0);
    if(kit.phase.config?.mode==='flat'){
      const horizontal=Math.hypot(eye.x,eye.z);
      if(horizontal>1) portAxis.set(-eye.x/horizontal,-eye.z/horizontal,depth,0);
    }
  });
  const material = new THREE.ShaderMaterial({
    uniforms: {
      portAxis:quay.uniforms.portAxis, swing:{value:swing},
      sunrise: {value:kit.textures?.acquire?.('sunrise') ?? null},
      northsea:{value:kit.textures?.acquire?.('northsea') ?? noise},
      hoist, hoists:{value:hoists}, setback:{value:setback}, yard:{value:shadow.texture}, sea:{value:noise},
      clock: kit.phase.time, boat: { value: tug.position },
      feeder: {value:ship.position}, axis:{value:new THREE.Vector2(Math.cos(ship.rotation.y),-Math.sin(ship.rotation.y))},
      ...motion, pitch: { value: lane }, edge: { value: lane*(kit.exhibit.items.length-1)/2 },
      style: { value: ['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style) },
    },
    vertexShader: surfaceVertex,
    fragmentShader: `
      varying vec2 shore;
      varying vec3 breaker;
      uniform sampler2D sea;
      uniform float clock, edge, pitch, style, hoist;
      uniform vec3 boat, eye, feeder;
      uniform sampler2D sunrise, northsea;
      uniform vec2 axis;
      ${sunlight}
      ${hoistShadow}
      ${skyPlate}
      ${artwork.waterfront.dawn}
      ${artwork.waterfront.rollingLight}
      ${tow}
      float hull(vec2 p){
        float end = max(-p.x-15.,p.x-15.5);
        float bow = max(0.,p.x-9.)*.154;
        float stern = max(0.,-p.x-13.4)*.625;
        return max(end,abs(p.y)-3.1+bow*bow*2.72+stern*stern*.94);
      }
      ${passage}
      ${departing}
      ${waterline}
      ${displacement}
      ${beacon}
      vec3 anchored(vec3 water,vec2 q,vec3 wave,vec4 vessel,float pixel,vec3 motion){
        vec2 offset = q-vessel.xy;
        if(abs(offset.y)>25.*vessel.w || abs(offset.x)>43.*vessel.w) return water;
        vec3 shift = motion/vessel.w;
        vec2 d = offset/vessel.w-shift.xz;
        mat2 turn = mat2(cos(vessel.z),sin(vessel.z),-sin(vessel.z),cos(vessel.z));
        d = turn*d;
        float limit = max(abs(d.x+10.)-12.,abs(d.y));
        if(limit>18.) return water;
        vec3 ambient = water;
        float keel = skin(d);
        vec2 drift = turn*((shore-eye.xz)/max(25.,eye.y)+wave.xy*.84);
        vec2 image = d+turn*wave.xy*.53+drift*shift.y;
        vec2 bridge = crossing(image+vec2(10.45,0.),drift,vec2(1.9,2.61),vec2(2.,6.));
        vec2 hold = crossing(image-vec2(1.,0.),drift,vec2(9.2,2.59),vec2(1.85,vessel.w<.6?3.:5.));
        float glitter = smoothstep(-.13,.29,wave.x+wave.y);
        float stem = skin(image+drift*1.16);
        float pane = smoothstep(.12,.81,sin((image.x+drift.x*hold.x)*.85));
        water = mix(water,mix(vec3(.017,.057,.083),vec3(.28,.073,.019),pane),hold.y*.61);
        water = mix(water,vec3(.43,.29,.15)+amber*glitter,bridge.y*.51);
        water = mix(water,vec3(.007,.021,.032)+vec3(.31,.04,.01)*glitter,.83*(1.-smoothstep(-.17,.67,stem)));
        water *= .24+.76*smoothstep(.0,1.48,keel+.43*wave.x);
        vec2 lamp = image+drift*5.09-vec2(13.91,0.);
        water += amber*glitter*1.83/(1.+dot(lamp,lamp)*2.9);
        water = wash(water,d,keel,wave,pixel/vessel.w,1.-shift.y*1.56,23.);
        return mix(water,ambient,smoothstep(14.,18.,limit));
      }
      vec3 strait(vec3 water,vec2 q,float pixel,vec3 seaState,float crest){
        vec2 wave=seaState.xy;
        float bank = length(max(vec2(abs(q.x)-94.,-60.-q.y),vec2(0.)));
        vec3 dock = vec3(0.);
        float gap;
        ${banks.map(([x,z,end])=>`
          gap = max(max(${Math.abs(x)}.-q.x*${Math.sign(x)}.,abs(q.x)-64.),max(q.y+${-z}.,${end}.-q.y));
          if(gap<bank){ bank=gap; dock=vec3(${x},${z},${end}); }`).join('')}
        vec2 drift = (shore-eye.xz)/max(25.,eye.y)+wave*.51;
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
        water = anchored(water,q,seaState,carrier,pixel,current(carrier));
        return anchored(water,q,seaState,tanker,pixel,current(tanker));
      }
      vec3 basin(vec2 p,float pixel,float depth){
        float reach = max(0.,depth-.36);
        vec2 offshore = p+portAxis.xy*(portAxis.z*.29*reach*reach/(1.19-depth));
        vec2 wind = clock*vec2(.011,-.0068);
        mat2 crosswind = mat2(.82,.5724,-.5724,.82);
        vec3 tide = texture2D(northsea,offshore*.019+wind).rgb-.502;
        vec3 wave = texture2D(northsea,crosswind*offshore*.058+wind*1.51+tide.xy*.021).rgb-.502;
        vec3 chop = texture2D(northsea,p.yx*.164+wind.yx*2.33+wave.xy*.024).rgb-.502;
        vec3 ripple = texture2D(northsea,crosswind*p*.43-wind*2.64+chop.rg*.018).rgb-.502;
        vec3 bubbles = texture2D(sea,p*.121+wave.xy*.015-wind*.41).rgb;
        vec2 slope = tide.rg*.39+wave.rg*crosswind*.32+chop.gr*.23+ripple.rg*crosswind*.134;
        vec2 offset = p-boat.xz;
        mat2 heading = mat2(course.x,-course.y,course.y,course.x);
        vec2 d = heading*offset;
        float keel = tugHull(d);
        float row = clamp(floor((p.y+edge)/pitch+.5)*pitch-edge,-edge,edge);
        float feet=min(abs(abs(p.x)-34.35),abs(abs(p.x)-12.5));
        float raised=smoothstep(.04,.77,hoist);
        float pier=mix(max(abs(p.x)-36.,abs(p.y-row)-1.53),
          max(feet-.57,abs(p.y-row)-1.2),raised);
        vec2 site=terminal(p);
        float wall = max(max(abs(site.x)-94.,max(-60.-site.y,site.y-65.)),min(37.3-abs(site.x),site.y+27.));
        mat2 frame = mat2(axis.x,-axis.y,axis.y,axis.x);
        vec2 berth = frame*(p-feeder.xz);
        float ship = hull(berth);
        float dist = max(0.,min(ship,min(pier,wall)));
        ${wakeField}
        float froth = (1.-smoothstep(.0,.36,dist+surge))*(.13+.17*max(0.,wave.b));
        vec3 n = normalize(vec3(slope.x,1.,slope.y));
        vec3 ray = normalize(eye-surfacePoint);
        vec3 reflectRay = reflect(-ray,n);
        float crest=clamp(.43+.64*tide.z+.53*wave.b+.84*slope.y,0.,1.);
        vec3 water=openWater(depth,n,ray,reflectRay,crest,textureFoam,pixel);
        vec3 swell=vec3(slope*2.08,textureFoam);
        if(abs(site.x)>82. && abs(site.x)<136. && abs(site.y)<90.) water=straitLights(water,site,(shore-eye.xz)/max(60.,eye.y)+slope*1.27,swell.xy,crest);
        if(site.y<-59. && abs(p.x)<113.) {
          vec3 distant=strait(water,site,pixel,swell,crest);
          return mix(distant,water,smoothstep(95.,112.,abs(p.x)));
        }
        if(p.y>61.) {
          vec4 cargoShip;
          vec3 movement=departure(cargoShip,frame,feeder.xz,axis);
          water=anchored(water,p,swell,cargoShip,pixel,movement);
        }
        if(site.y>52. && site.y<78. && abs(p.x)>21. && abs(p.x)<88.) water=landingLight(water,site,(shore-eye.xz)/max(25.,eye.y),swell.xy,crest);
        if(p.y>69. || abs(p.x)>96.) return water;
        vec2 beneath=p-hoist*shadowDirection;
        float rz=clamp(floor((beneath.y+edge)/pitch+.5)*pitch-edge,-edge,edge);
        float shadow=max(abs(beneath.x-.51)-36.,abs(beneath.y-rz-.47)-1.58);
        float penumbra=.47+hoist*.146;
        water*=mix(.39,.668,raised)+mix(.61,.332,raised)*smoothstep(-penumbra*.47,penumbra,shadow+.59*slope.x);
        water*=mix(1.,.51+.49*smoothstep(.0,1.17,pier+.36*slope.y),raised);
        if(wall<16.) {
          vec2 footprint = site+.24*slope-shadowDirection*.56;
          water *= 1.-.61*shadeAt(footprint)*(1.-smoothstep(13.,16.,wall));
        }
        water*=hoistShade(p,0.);
        water *= .23+.77*smoothstep(.0,1.63,dist+.25*slope.y);
        water *= .21+.79*smoothstep(-.08,.95,keel+surge);
        if(dot(d,d)<64.) {
          vec2 downSun=heading*shadowDirection;
          vec2 aft=d+surge-downSun*boat.y;
          float cabin=crossing(aft-vec2(.4,0.),-downSun,vec2(1.19,1.04),vec2(.76,3.05)).y;
          float mast=crossing(aft+vec2(.42,0.),-downSun,vec2(.096,.094),vec2(2.88,4.57)).y;
          float shade=1.-smoothstep(-.09,.36,tugHull(aft-downSun*.92)-.08);
          water *= 1.-.65*max(max(shade,cabin),.76*mast);
        }
        float shade = min(hull(berth-frame*shadowDirection*1.88),hull(berth-frame*shadowDirection*3.18)+.43);
        water *= .28+.72*smoothstep(-.17,.72,shade+slope.y);
        float scatter = smoothstep(-.34,.28,.72*ripple.b+.84*wave.g+.49*chop.b+.38*(bubbles.g-.5));
        vec2 direction = mix(-ray.xz,reflectRay.xz,.65)/max(.117,ray.y+.67*(reflectRay.y-ray.y));
        vec2 drift = frame*direction;
        vec2 reflected = berth+drift*1.02;
        float image = 1.-smoothstep(-.13,.54,hull(reflected));
        vec2 bridge = crossing(berth+vec2(10.45,0.),drift,vec2(1.75,2.55),vec2(1.81,6.));
        vec2 hold = crossing(berth-vec2(1.05,0.),drift,vec2(9.23,2.59),vec2(1.86,3.93));
        vec3 cargo = mix(vec3(.009,.044,.062),vec3(.23,.069,.012),step(.53,fract((berth.x+hold.x*drift.x)*.271)));
        water = mix(water,cargo,hold.y*(.19+.37*scatter));
        water = mix(water,vec3(.38,.31,.24),bridge.y*(.23+.39*scatter));
        water = mix(water,mix(vec3(.007,.017,.027),vec3(.29,.038,.01),scatter),image*.76);
        if(dot(offset,offset)<1024.) {
          vec3 tugImage = launch(water,d,heading*direction,boat.y,scatter);
          water = mix(tugImage,water,smoothstep(23.,32.,length(offset)));
        }
        vec2 spot = vec2(mod(p.x+2.5,5.)-2.5,abs(p.y-row)-1.5)+slope*.73;
        float lantern = (1.-smoothstep(.0,.83,length(spot*vec2(2.4,1.))))*(1.-smoothstep(35.,36.,abs(p.x)));
        lantern*=1.-.98*raised;
        vec2 reflectedLamp = p+direction*(.928+hoist);
        float lampRow = clamp(floor((reflectedLamp.y+edge)/pitch+.5)*pitch-edge,-edge,edge);
        vec2 light = vec2(mod(reflectedLamp.x+2.5,5.)-2.5,abs(reflectedLamp.y-lampRow)-1.31);
        lantern += (.93-.41*raised)*(1.-smoothstep(.025,.31,length(light)))*(1.-smoothstep(35.,36.,abs(reflectedLamp.x)));
        vec2 quay = vec2(mod(p.x+3.,6.)-3.,p.y+26.9+setback.y)+slope*1.83;
        lantern += 1.-smoothstep(.0,1.92,length(quay*vec2(2.9,1.)));
        water += amber*lantern*scatter*1.32;
        float foam = smoothstep(.09,.72,.41+textureFoam+.29*wake)*min(1.,froth+wake);
        water = mix(water,vec3(.59,.81,.82)*(.69+.43*bubbles.b),foam);
        if(abs(berth.x+10.)<30. && abs(berth.y)<12.)
          water = wash(water,berth,ship,vec3(slope*2.,textureFoam),pixel,.58,8.);
        return water;
      }
      void main(){
        float along=dot(shore,portAxis.xy);
        float restore=max(0.,along-.365*portAxis.z)*portAxis.w/(1.-portAxis.w);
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
    side: THREE.BackSide,
  });
  kit.sky=new THREE.ShaderMaterial({
    side:THREE.BackSide,depthWrite:false,
    uniforms:{...material.uniforms,horizon:{value:0}},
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
  const haze = new THREE.Mesh(new THREE.PlaneGeometry(194,92),new THREE.ShaderMaterial({
    uniforms: material.uniforms,
    transparent: true, depthWrite: false,
    vertexShader: `
      varying vec2 plane;
      void main(){
        plane = vec2(position.x,-86.-position.y);
        gl_Position=projectionMatrix*(modelViewMatrix*vec4(position,1.));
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
  tug.scale.setScalar(1.6);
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
  shipyard(kit,batch);
  derrick(kit,batch,-24.7,-29.87,1);
  derrick(kit,batch,24.7,-29.87,-1);
  swell(kit,lane,tug,pilot(kit,tug),ship,batch);
}
