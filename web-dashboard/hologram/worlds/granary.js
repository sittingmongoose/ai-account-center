import * as THREE from 'three';
import { fieldNoise } from './farm-light.js';

const alloys = [
  [.88,1.01,1.13,.21],
  [1.07,.96,.79,.59],
  [.99,1.02,1.06,.36],
  [.79,.92,.98,.53],
  [1.06,1.01,.91,.28],
];

function enamel() {
  const face = new THREE.BufferGeometry();
  face.setAttribute('position', new THREE.Float32BufferAttribute([
    -4.22,-1.94,0, 4.22,-1.94,0, 4.83,-1.38,0, 4.83,1.63,0,
    4.56,1.91,0, -4.56,1.91,0, -4.83,1.63,0, -4.83,-1.38,0,
  ],3));
  face.setIndex([0,1,2,0,2,3,0,3,4,0,4,5,0,5,6,0,6,7]);
  return face;
}

function nameplate(face,focused) {
  const material = new THREE.ShaderMaterial({
    uniforms: { focused },
    transparent: true, blending: THREE.NoBlending, depthWrite: true,
    vertexShader: `
      varying vec2 panel;
      void main(){
        panel=position.xy;
        gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);
      }
    `,
    fragmentShader: `
      uniform float focused;
      varying vec2 panel;
      void main(){
        float x=abs(panel.x), y=panel.y;
        float edge=min(min(4.83-x,min(1.91-y,1.94+y)),min(6.47-x-y,6.17-x+y)*.71);
        float aa=max(.012,fwidth(y));
        vec3 lacquer=mix(vec3(.026,.079,.103),vec3(.203,.044,.018),focused);
        vec3 title=mix(vec3(.93,.77,.53),vec3(1.48,.637,.088),focused);
        vec3 paint=mix(lacquer*(1.+.27*y),title,smoothstep(.16-aa,.16+aa,y));
        vec3 trim=mix(vec3(.31,.203,.099),vec3(1.58,1.09,.51),smoothstep(.01,.092,edge));
        vec3 color=mix(trim,paint,smoothstep(.126-aa,.126+aa,edge));
        float rivet=length(vec2(x-4.32,y+.78));
        color=mix(color,trim*(1.2+3.*(y+.78)),1.-smoothstep(.08,.13+aa,rivet));
        gl_FragColor=vec4(color,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const plate = new THREE.Mesh(face,material);
  plate.renderOrder = -9;
  plate.position.z = -.055;
  plate.name = 'Enamel nameplate';
  plate.userData.unlit = true;
  return plate;
}

function steelwork(style) {
  const positions = [], normals = [], surfaces = [], indices = [];
  const box = new THREE.BoxGeometry();
  const matrix = new THREE.Matrix4(), vector = new THREE.Vector3();
  function add(shape, surface, x, y, z, w = 1, h = 1, d = 1, tilt = 0, yaw = 0) {
    const first = surfaces.length;
    const { position, normal } = shape.attributes;
    matrix.makeRotationFromEuler(new THREE.Euler(0, yaw, tilt, 'YXZ'));
    for (let i = 0; i < position.count; i++) {
      vector.set(position.getX(i)*w, position.getY(i)*h, position.getZ(i)*d).applyMatrix4(matrix);
      positions.push(vector.x+x, Math.max(0,vector.y+y), vector.z+z);
      vector.fromBufferAttribute(normal, i).transformDirection(matrix);
      normals.push(vector.x, vector.y, vector.z);
      surfaces.push(surface);
    }
    for (const i of shape.index.array) indices.push(first+i);
  }
  const sides = style === 'sculpted' ? 24 : 48;
  function course(surface, bottom, top, r, upper = r, open = false) {
    const gap = surface === 4 ? .54 : 0;
    const shape = new THREE.CylinderGeometry(upper, r, top-bottom, sides, 1, open, gap, 2*Math.PI-2*gap);
    add(shape, surface, 0, (bottom+top)/2, 0);
    shape.dispose();
  }
  course(1, 0, .74, 4.62, 4.54);
  course(2, .74, 1, 4.47);
  course(0, 1, 24.3, 4.3, 4.3, true);
  course(2, 24.27, 24.56, 4.56);
  course(3, 24.56, 26.68, 4.52, .86, true);
  course(2, 26.68, 27.13, .91);
  course(3, 27.13, 27.32, 1.03, .66);
  for (let i = 0; i < 16; i++) {
    const a = (i+.5)*Math.PI/8;
    add(box, 2, 2.69*Math.sin(a), 25.64, 2.69*Math.cos(a), 4.22, .07, .067, -.524, a-Math.PI/2);
    if (Math.abs(Math.sin(a)) < .3 && Math.cos(a) > 0) continue;
    add(box, 2, 4.32*Math.sin(a), 12.64, 4.32*Math.cos(a), .11, 23.3, .14, 0, a);
  }
  for (const side of [-1,1]) {
    add(box, 2, side*1.19, 11.4, 4.14, .13, 20.9, .22);
    add(box, 2, side*2.1, 24.18, 4.63, .12, .15, 1.96);
    add(box, 6, side*2.1, 24.965, 5.48, .09, 1.57, .09);
    add(box, 4, 3.25+side*.4, 13.04, 3.39, .082, 24.72, .1);
    add(box, 2, 0, 27.57, side*.74, 10.4, .29, .16);
    add(box, 4, 0, 28.66, side*.74, 10.4, .081, .08);
    for (let i = -4; i <= 4; i+=2) add(box, 4, i, 28.1, side*.74, .066, 1.1, .066);
  }
  add(box, 2, 0, 27.47, 0, 10.4, .2, 1.48);
  for (let i = 0; i < 43; i++) add(box, 2, 3.25, .99+i*.57, 3.39, .84, .072, .09);
  for (let i = 0; i < 8; i++) {
    add(box, 2, 3.25, 1.3+i*3.32, 2.93, .82, .11, 1);
    add(box, 2, i-3.5, 26.99, -.65, 1.43, .095, .11, i%2 ? .7 : -.7);
  }
  if (style === 'mechanical') {
    for (let i = 0; i < 8; i++) course(4, 2+i*3, 2.16+i*3, 4.43, 4.43, true);
  }
  add(box, 2, -3.62, 28.96, 0, .13, 1.21, .13);
  add(box, 5, -3.62, 29.68, 0, .24, .28, .24);
  box.dispose();
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
  geometry.setAttribute('normal', new THREE.Float32BufferAttribute(normals, 3));
  geometry.setAttribute('surface', new THREE.Float32BufferAttribute(surfaces, 1));
  geometry.setIndex(indices);
  return geometry;
}

const vertexShader = `
  attribute float surface;
  uniform float signRise;
  varying vec3 p, n;
  varying float part;
  void main(){
    p = position;
    n = normal;
    part = surface;
    if (part==6.) {
      p.y += step(25.,p.y)*signRise;
      part = 2.;
    }
    gl_Position = projectionMatrix * modelViewMatrix * vec4(p,1.);
  }
`;

const fragmentShader = fieldNoise+`
  varying vec3 p, n;
  varying float part;
  uniform vec3 eye, tint;
  uniform vec4 alloy;
  uniform float level, limit, known, cached, focused, time, seed, finish;
  float line(float x,float width,float aa){
    return 1.-smoothstep(width,width+aa,abs(x));
  }
  void main(){
    float y=p.y-1., x=abs(p.x);
    float angle=atan(p.x,p.z+.00001);
    vec2 sheet=vec2(angle*4.3+seed,p.y);
    float patina=noise(sheet*vec2(5.,.6));
    float speck=noise(sheet*27.);
    float seam=abs(fract(y/2.6+.5)-.5);
    float aa=max(.001,fwidth(p.y));
    float ax=max(.001,fwidth(p.x));
    float flute=sin(y*22.)*(1.-smoothstep(.062,.168,aa));
    vec3 N=normalize(n);
    if(part<.5) N=normalize(N+vec3(0.,.32*flute,0.));
    vec3 V=normalize(eye-p);
    vec3 R=reflect(-V,N);
    vec3 sun=normalize(vec3(-.84,.44,-.56));
    float edge=pow(1.-clamp(dot(N,V),0.,1.),3.);
    float lit=max(0.,dot(N,sun));
    vec3 gold=vec3(1.,.54,.19);
    vec3 sky=mix(vec3(.29,.157,.067),vec3(.125,.21,.32),smoothstep(-.35,.42,R.y));
    sky+=gold*pow(max(0.,dot(R,sun)),12.)*4.;
    sky+=vec3(.55,.67,.76)*pow(max(0.,dot(R,normalize(vec3(-.8,.2,.62)))),8.);
    vec3 steel=(sky+gold*(lit*1.35+edge*.56))*(.76+.27*patina+.15*speck);
    steel*=alloy.rgb;
    float rust=smoothstep(.65,.93,patina*.85+.2*speck+(.12+.24*alloy.w)*exp(-18.*seam));
    vec3 rgb=mix(steel,vec3(.18,.054,.018)*(1.+lit),rust*(.46+.68*alloy.w));
    if(part<.5){
      rgb*=.85+.12*flute-.32*line(seam,.009,aa*.32);
      rgb*=.61+.39*smoothstep(0.,1.5,min(y,23.3-y));
      float rivet=length(vec2(fract(sheet.x*2.)-.5,seam*5.));
      rgb+=vec3(.41)*line(rivet,.059,aa)*(1.-smoothstep(.06,.18,aa));
      if(finish==1.) rgb=mix(rgb,rgb.bgr*.52+gold*.17,.62);
      if(finish==2.) rgb*=vec3(.54,.64,.74);
      if(finish==3.) rgb=rgb*.32+vec3(.03,.49,.72)*(.21+line(seam,.015,aa*.27)+edge);
      if(p.z>0. && y>=0. && y<=20.8){
        float pane=line(x,1.1,ax);
        float tick=abs(fract(y/1.04+.5)-.5);
        float major=line(abs(fract(y/5.2+.5)-.5),.012,aa*.17);
        float graduations=line(tick,.028,aa*.46)*step(1.23,x)*(1.-step(1.49+.36*major,x));
        rgb=mix(rgb,vec3(.98,.85,.61),graduations*.86);
        vec3 glass=vec3(.013,.026,.037)+sky*.061;
        vec3 grain=mix(vec3(1.,.45,.07),tint,.32);
        if(finish==3.) grain=vec3(.05,.73,1.);
        if(limit>=0. && y>limit) grain=vec3(1.24,.047,.014);
        float bands=smoothstep(.42,.56,fract((p.y+p.x)*1.9));
        if(known<.5) glass+=vec3(.067,.079,.09)*bands;
        else if(level>0. && y<=level){
          glass+=grain*(1.48+.58*speck+.37*focused)*(1.-.43*cached*bands);
          glass+=vec3(3.,2.3,1.2)*line(level-y,.055,aa);
        }
        glass+=vec3(.23,.29,.32)*line(p.x+.88,.04,ax);
        rgb=mix(rgb,glass,pane);
        if(limit>=0. && x<2.13 && (limit<20.8 || x>1.1)){
          float datum=line(y-limit,.048,aa*.6);
          rgb=mix(rgb,vec3(2.6,2.1,1.6),datum*(x>1.1?1.:.55));
        }
      }
    }else if(part<1.5) rgb=vec3(.33,.253,.16)*(.29+speck*.48+lit+patina*.3);
    else if(part<2.5) rgb*=.46;
    else if(part<3.5) rgb=mix(rgb,vec3(.38,.085,.028)*(lit+.47),.16+.48*alloy.w+.38*patina);
    else if(part<4.5) rgb=gold*(.29+.94*lit+.25*speck);
    else rgb=vec3(4.,.12,.018)*(.46+.42*sin(time*4.+seed)+focused);
    gl_FragColor=vec4(rgb,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function granary(kit, centers, grainMap) {
  const { exhibit, style, selected, root, phase } = kit;
  const structure = steelwork(style);
  const face = enamel();
  const projection = new THREE.Matrix4(), crease = new THREE.Plane();
  const quota = exhibit.unit === '%';
  const valid = item => item.state !== 'unavailable' && Number.isFinite(item.value) && item.value >= 0;
  const max = Math.max(quota ? 100 : 0, exhibit.max || 0, ...exhibit.items.filter(valid).map(i => i.value)) || 1;
  exhibit.items.forEach((item, i) => {
    const silo = new THREE.Group();
    silo.name = 'Grain elevator';
    silo.position.set(centers[i], 0, -2);
    silo.userData.motionId = 'column:' + item.id;
    root.add(silo);
    kit.pick(silo, item);
    const focused = item.id === selected;
    const known = valid(item);
    const cached = item.state === 'cached' || item.cached === true;
    const over = quota && known && item.value > 100;
    const height = known ? item.value/max*20.8 : 0;
    const uniforms = {
      signRise: { value: 0 }, grainMap, alloy: { value: new THREE.Vector4(...alloys[i%alloys.length]) },
      level: { value: height }, limit: { value: quota ? 100/max*20.8 : -1 },
      known: { value: +known }, cached: { value: +cached }, focused: { value: +focused },
      finish: { value: ({ sculpted: 1, mechanical: 2, holographic: 3 })[style] ?? 0 },
      eye: { value: new THREE.Vector3(0, 55, 140) }, time: phase.time,
      tint: { value: new THREE.Color(kit.color(item,i)) }, seed: { value: 13.71*i },
    };
    kit.onSelection?.(id=>{ uniforms.focused.value=+(item.id===id); });
    const body = new THREE.Mesh(structure, new THREE.ShaderMaterial({ uniforms, vertexShader, fragmentShader }));
    body.name = 'Galvanized bin';
    if (!structure.boundingSphere) structure.computeBoundingSphere();
    body.boundingSphere = structure.boundingSphere.clone();
    const post = new THREE.Vector3();
    body.userData.unlit = true;
    silo.add(body);
    const board = new THREE.Group();
    board.position.set(0, 25.75, 5.61);
    const title = kit.label(item.label, 9.04, 1.55, { weight: 710, size: .78, color: '#1d2428', fit: true });
    const value = item.text || (known ? quota ? item.value+'%' : '$'+item.value : 'Unavailable');
    const prefix = cached ? 'Cached ' : item.state === 'partial' ? 'Partial ' : '';
    const reading = kit.label(prefix+value, 8.04, 2, {
      weight: 770, size: .83, fit: true,
      color: over ? '#ffae93' : cached ? '#ffda82' : known ? '#ffffff' : '#dae3ea',
    });
    title.position.y = 1;
    reading.position.y = -.82;
    board.add(nameplate(face,uniforms.focused), title, reading);
    silo.add(board);
    kit.prepareView(eye => {
      const local = uniforms.eye.value.copy(eye).sub(silo.position);
      const slope = (local.y-21.8)/Math.max(1,local.z-4.3);
      board.position.y = 25.75+THREE.MathUtils.clamp(2.4*(slope-.76),0,2.4);
      board.rotation.x = -THREE.MathUtils.clamp(Math.atan(slope),-.3,.66);
      if (phase.config?.stripMm>0 && phase.passes?.length===2) {
        const {camera} = phase.passes[0];
        silo.updateWorldMatrix(true,false);
        const m = projection.multiplyMatrices(camera.projectionMatrix,camera.matrixWorldInverse)
          .multiply(silo.matrixWorld).elements;
        crease.setComponents(m[3]+m[1],m[7]+m[5],m[11]+m[9],m[15]+m[13]).normalize();
        const n = crease.normal, tilt = board.rotation.x;
        const radius = 4.83*Math.abs(n.x)+1.94*Math.abs(n.y*Math.cos(tilt)+n.z*Math.sin(tilt))+.26;
        if (n.y>.1) board.position.y += Math.max(0,(radius-crease.distanceToPoint(board.position))/n.y);
      }
      uniforms.signRise.value = board.position.y-25.75;
      body.boundingSphere.copy(structure.boundingSphere)
        .expandByPoint(post.set(-2.15,board.position.y,5.53))
        .expandByPoint(post.set(2.15,board.position.y,5.53));
    });
    kit.animate(t => {
      uniforms.level.value = height*(phase.enabled ? THREE.MathUtils.smootherstep(t,0,1) : 1);
    });
  });
}
