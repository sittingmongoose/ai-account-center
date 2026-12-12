import * as THREE from 'three';
import { carvedGeometry, finishMaterial, sculpture } from './sculpture.js';
import { artwork } from './artwork.js';
import { finish, sunlight, surface } from './port-light.js';
import { shipyard, derrick } from './port-yard.js';
import { pilot, tow } from './port-tide.js';
import { seaSurface, surfaceVertex, wakeField } from './wash-surface.js';
import { anchorage, feeder, outbound } from './port-feeder.js';

function swell(kit, lane, tug, motion, ship, { noise, setback, shadow }) {
  const material = new THREE.ShaderMaterial({
    uniforms: {
      sunrise: {value:kit.textures?.acquire?.('sunrise') ?? null},
      northsea:{value:kit.textures?.acquire?.('northsea') ?? noise},
      setback:{value:setback}, yard:{value:shadow.texture}, sea:{value:noise},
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
      uniform float clock, edge, pitch, style;
      uniform vec3 boat, eye, feeder;
      uniform sampler2D sunrise, northsea;
      uniform vec2 axis;
      ${sunlight}
      ${tow}
      float hull(vec2 p){
        float end = max(-p.x-15.,p.x-15.5);
        float bow = max(0.,p.x-9.)*.154;
        float stern = max(0.,-p.x-13.4)*.625;
        return max(end,abs(p.y)-3.1+bow*bow*2.72+stern*stern*.94);
      }
      float reflection(vec2 q, vec4 vessel) {
        vec2 d = (q-vessel.xy)/vessel.w;
        d = mat2(cos(vessel.z),sin(vessel.z),-sin(vessel.z),cos(vessel.z))*d;
        return smoothstep(0.,1.4,-hull(vec2(d.x,d.y*.63-1.4)));
      }
      vec3 strait(vec2 q){
        vec2 light = vec2(q.x+12.,0.)-(eye.xy-vec2(q.x,0.))*(q.y+129.)/max(30.,eye.z-shore.y);
        vec2 uv = vec2(.61+light.x*.0027,abs(light.y)*.015);
        vec3 sky = (exp2(texture2D(sunrise,uv).rgb*8.)-1.)*.0625;
        sky = sky*vec3(.79,.67,.64)+amber*.43*exp(-abs(light.y)*.11);
        float r = length(light-vec2(0.,6.));
        sky += amber*(1.3*exp(-r*.057)+5.*(1.-smoothstep(3.9,4.3,r)));
        float facing = smoothstep(.12,.65,eye.z/max(1.,length(eye)));
        if(q.y<-129.) {
          float ridge = 1.9*sin(light.x*.086)+.62*cos(light.x*.34)+.24*sin(light.x*.95);
          float land = (2.4+ridge)*smoothstep(12.,54.,abs(light.x));
          vec3 coast = mix(vec3(.083,.117,.16),sky,.27);
          sky = mix(coast,sky,smoothstep(land-.24,land+.24,light.y));
          return mix(haze(vec3(0.),q),sky,facing);
        }
        vec2 wave = texture2D(northsea,q*vec2(.026,.19)+clock*vec2(.013,.019)).rg-.5;
        wave += .52*(texture2D(northsea,q*vec2(.083,.42)-clock*.027).rg-.5);
        float streak = exp(-abs(light.x+wave.x*21.)*.14);
        vec3 water = mix(vec3(.036,.098,.146),sky,.21+.24*wave.y);
        water += amber*streak*(.38+2.4*smoothstep(.02,.37,wave.y))*facing;
        water = mix(water,haze(water,q),.34*smoothstep(115.,129.,-q.y));
        q += wave*vec2(.6,2.);
        return water*(1.-.77*(${anchorage.map(s=>'reflection(q,vec4('+s.slice(0,4)+'))').join('+')}));
      }
      vec3 basin(vec2 p){
        vec2 wind = clock*vec2(.011,-.0068);
        mat2 crosswind = mat2(.82,.5724,-.5724,.82);
        vec3 tide = texture2D(northsea,p*.019+wind).rgb-.502;
        vec3 wave = texture2D(northsea,crosswind*p*.058+wind*1.51+tide.xy*.021).rgb-.502;
        vec3 chop = texture2D(northsea,p.yx*.164+wind.yx*2.33+wave.xy*.024).rgb-.502;
        vec3 ripple = texture2D(northsea,crosswind*p*.43-wind*2.64+chop.rg*.018).rgb-.502;
        vec3 bubbles = texture2D(sea,p*.121+wave.xy*.015-wind*.41).rgb;
        vec2 slope = tide.rg*.29+wave.rg*crosswind*.25+chop.gr*.19+ripple.rg*crosswind*.124;
        vec2 offset = p-boat.xz;
        mat2 heading = mat2(course.x,-course.y,course.y,course.x);
        vec2 d = heading*offset;
        float keel = tugHull(d);
        float row = clamp(floor((p.y+edge)/pitch+.5)*pitch-edge,-edge,edge);
        float pier = max(abs(p.x)-36.,abs(p.y-row)-1.53);
        float wall = min(37.3+setback.x-abs(p.x),p.y+27.+setback.y);
        mat2 frame = mat2(axis.x,-axis.y,axis.y,axis.x);
        vec2 berth = frame*(p-feeder.xz);
        float ship = hull(berth);
        float dist = max(0.,min(ship,min(pier,wall)));
        ${wakeField}
        float froth = (1.-smoothstep(.0,.36,dist+surge))*(.13+.17*max(0.,wave.b));
        vec3 n = normalize(vec3(slope.x,1.,slope.y));
        vec3 ray = normalize(eye-surfacePoint);
        vec3 reflectRay = reflect(-ray,n);
        vec2 sky = vec2(.494+atan(reflectRay.x,-reflectRay.z)*.15915,clamp(.16+.74*reflectRay.y,.01,.98));
        vec3 dawn = (exp2(texture2D(sunrise,sky).rgb*8.)-1.)*.0625;
        dawn /= 1.+.73*max(dawn.r,max(dawn.g,dawn.b));
        float gleam = max(0.,dot(reflectRay,normalize(vec3(-shadowDirection.x,1.,-shadowDirection.y))));
        float fresnel = .023+.977*pow(1.-clamp(dot(n,ray),0.,1.),5.);
        float crest = clamp(.43+.64*tide.z+.53*wave.b+.69*slope.y,0.,1.);
        vec3 deep = mix(vec3(.002,.018,.032),vec3(.007,.096,.111),crest);
        vec3 air = vec3(.032,.082,.137)+dawn*vec3(.226,.194,.165);
        vec3 water = mix(deep,air,.068+.68*fresnel);
        water += vec3(1.,.53,.182)*(.046*pow(gleam,9.)+.43*pow(gleam,125.)+3.27*pow(gleam,782.));
        float shadow = max(abs(p.x-.51)-36.,abs(p.y-row-.47)-1.58);
        water *= .39+.61*smoothstep(.0,.47,shadow+.19*slope.x);
        if(wall<16.) {
          vec2 site = terminal(p)+.24*slope-shadowDirection*.56;
          water *= 1.-.61*shadeAt(site)*(1.-smoothstep(13.,16.,wall));
        }
        water *= .23+.77*smoothstep(.0,1.63,dist+.25*slope.y);
        water *= .21+.79*smoothstep(-.08,.95,keel+surge);
        float tugShade = min(tugHull(d-heading*shadowDirection*.77),
          length(d-vec2(.4,0.)-heading*shadowDirection*2.44)-1.22);
        water *= .45+.55*smoothstep(-.18,.67,tugShade+surge);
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
        vec2 reflectedLamp = p+direction*.928;
        float lampRow = clamp(floor((reflectedLamp.y+edge)/pitch+.5)*pitch-edge,-edge,edge);
        vec2 light = vec2(mod(reflectedLamp.x+2.5,5.)-2.5,abs(reflectedLamp.y-lampRow)-1.31);
        lantern += .93*(1.-smoothstep(.025,.31,length(light)))*(1.-smoothstep(35.,36.,abs(reflectedLamp.x)));
        vec2 quay = vec2(mod(p.x+3.,6.)-3.,p.y+26.9+setback.y)+slope*1.83;
        lantern += 1.-smoothstep(.0,1.92,length(quay*vec2(2.9,1.)));
        water += amber*lantern*scatter*1.32;
        float foam = smoothstep(.09,.72,.41+textureFoam+.29*wake)*min(1.,froth+wake);
        water = mix(water,vec3(.59,.81,.82)*(.69+.43*bubbles.b),foam);
        water = mix(water,haze(water,p),.68);
        if(p.y>66.) water *= 1.-.74*reflection(berth+slope*2.,vec4(${outbound}));
        return water;
      }
      void main(){
        vec2 p = shore;
        vec2 q = p+vec2(0.,setback.y);
        vec3 water = q.y<-81. ? strait(q) : basin(p);
        water = mix(water,haze(water,p),smoothstep(94.,129.,abs(p.x)));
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
  const haze = new THREE.Mesh(new THREE.PlaneGeometry(170,70),new THREE.ShaderMaterial({
    uniforms: material.uniforms,
    transparent: true, depthWrite: false,
    vertexShader: `
      varying vec2 field;
      void main(){
        field = position.xy;
        gl_Position = projectionMatrix*modelViewMatrix*vec4(position,1.);
      }`,
    fragmentShader: `
      varying vec2 field;
      uniform sampler2D sea;
      uniform float clock;
      void main(){
        vec2 wind = field-vec2(.73,.13)*clock;
        vec2 low = texture2D(sea,wind*vec2(.00031,.00081)).rg;
        float curl = texture2D(sea,(wind+low*6.)*vec2(.0012,.0021)).r;
        float vapor = smoothstep(.24,.81,.69*low.g+.31*curl);
        float alpha = (1.-smoothstep(12.,35.,abs(field.y)))*(1.-smoothstep(55.,85.,abs(field.x)));
        gl_FragColor = vec4(mix(vec3(.24,.32,.39),vec3(1.12,.57,.22),low.r),.17*alpha*vapor);
        ${finish}
      }`,
  }));
  haze.name = 'Drifting sea mist';
  haze.position.set(0,8,-58);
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
