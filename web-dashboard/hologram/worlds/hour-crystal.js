import * as THREE from 'three';

export function prism() {
  const vertices = [];
  function section(y, side, corner) {
    return [
      [-corner,y,side], [corner,y,side], [side,y,corner], [side,y,-corner],
      [corner,y,-side], [-corner,y,-side], [-side,y,-corner], [-side,y,corner],
    ];
  }
  const bottom = section(0,.478,.452);
  const top = section(1,.478,.452);
  const rings = [bottom,section(.013,.5,.465),section(.987,.5,.465),top];
  for (let level=1; level<rings.length; level++) {
    const lower = rings[level-1], upper = rings[level];
    for (let i=0; i<lower.length; i++) {
      const j = (i+1)%lower.length;
      vertices.push(...lower[i],...lower[j],...upper[j], ...lower[i],...upper[j],...upper[i]);
    }
  }
  for (let i=2; i<top.length; i++) {
    vertices.push(...top[0],...top[i-1],...top[i], ...bottom[0],...bottom[i],...bottom[i-1]);
  }
  const shape = new THREE.BufferGeometry();
  shape.setAttribute('position', new THREE.Float32BufferAttribute(vertices,3));
  shape.computeVertexNormals();
  return shape;
}

const vertex = `
  attribute vec4 reading;
  uniform vec3 sun, lantern;
  uniform float daylight, sweepAngle;
  flat varying vec4 data;
  varying vec4 beacon;
  varying vec3 point, size, facet, eye, key;
  varying float seed;
  void main() {
    data = reading;
    mat4 world = modelMatrix*instanceMatrix;
    vec4 p = world*vec4(position,1.);
    mat3 axes = mat3(normalize(world[0].xyz),normalize(world[1].xyz),normalize(world[2].xyz));
    size = vec3(length(instanceMatrix[0].xyz),length(instanceMatrix[1].xyz),length(instanceMatrix[2].xyz));
    point = (position-vec3(0.,.5,0.))*size;
    facet = normal;
    eye = (cameraPosition-p.xyz)*axes;
    mat3 local = mat3(normalize(instanceMatrix[0].xyz),normalize(instanceMatrix[1].xyz),normalize(instanceMatrix[2].xyz));
    key = mix(normalize(vec3(-.19,.34,-1.)),sun,daylight)*local;
    vec3 fromLens = (instanceMatrix*vec4(position,1.)).xyz-lantern;
    float bearing = dot(normalize(fromLens.xz),vec2(cos(sweepAngle),sin(sweepAngle)));
    beacon = vec4(-fromLens*local,smoothstep(.928,.999,bearing)*(1.-daylight));
    seed = dot(instanceMatrix[3].xz,vec2(.371,.849));
    gl_Position = projectionMatrix*viewMatrix*p;
  }
`;

const fragment = `
  uniform float seconds, daylight;
  uniform sampler2D grain, polar, trade;
  flat varying vec4 data;
  varying vec4 beacon;
  varying vec3 point, size, facet, eye, key;
  varying float seed;

  float seam(vec3 d) {
    return min(max(d.x,d.z),max(d.y,min(d.x,d.z)));
  }

  vec3 reflectedCoast(vec3 ray) {
    vec2 uv = vec2(.47+.72*atan(ray.x,-ray.z),.564+1.64*asin(clamp(ray.y,-1.,1.)));
    uv.x = 1.-abs(mod(uv.x,2.)-1.);
    vec3 sky = mix(1.7*texture2D(polar,uv).rgb,texture2D(trade,uv).rgb,daylight);
    return mix(vec3(.018,.093,.14),sky,smoothstep(-.31,-.18,ray.y));
  }

  float flecks(vec2 uv) {
    vec2 cell = floor(uv);
    vec3 random = fract(vec3(cell.xyx)*vec3(.1031,.1030,.0973));
    random += dot(random,random.yzx+33.33);
    random = fract((random.xxy+random.yzz)*random.zyx);
    vec2 delta = fract(uv)-(.23+.54*random.xy);
    float footprint = max(.095,.48*length(fwidth(uv)));
    float spark = 1.-smoothstep(.01,footprint,length(delta));
    return spark*smoothstep(.68,.97,random.z)*min(1.,.18/footprint);
  }

  void main() {
    float ratio = data.r, focus = data.g;
    vec3 extent = .5*size;
    vec3 d = extent-abs(point);
    vec3 V = normalize(eye);
    vec3 N = normalize(facet/size);
    vec3 R = reflect(-V,N);
    float grazing = 1.-clamp(dot(N,V),0.,1.);
    float sky = pow(max(0.,dot(R,normalize(key))),48.);
    float top = step(.999,facet.y);
    float bevel = 1.-step(.999,max(abs(facet.x),max(abs(facet.z),abs(facet.y))));
    float edge = seam(d);
    float pixel = clamp(fwidth(edge),.003,.42);
    float rim = max(bevel,1.-smoothstep(.014,.046+.76*pixel,edge));
    float y = point.y+extent.y;
    vec2 uv = point.xz/size.xz;
    float lip = .5-max(abs(uv.x),abs(uv.y));
    float stroke = 1.-smoothstep(.054,.098+min(.145,.65*fwidth(lip)),lip);
    vec3 amber = vec3(2.9,.89,.027);
    vec3 ice = mix(vec3(1.07,2.21,2.36),vec3(1.43,2.39,2.86),daylight);
    vec3 glint = mix(ice,vec3(3.31,2.05,.64),focus);
    float opacity = .63+.13*daylight+.13*focus;
    vec3 color;
    if (ratio<=0.) {
      float outline = mix(1.,stroke,top);
      color = mix(vec3(.008,.034,.052),vec3(.021,.065,.086),daylight);
      color += vec3(.042,.145,.176)*outline;
      if (ratio<0.) {
        float slash = 1.-smoothstep(.075,.155,abs(uv.x-uv.y));
        color = vec3(.042,.043,.062)+vec3(.54,.55,.61)*slash*top;
      }
      color = mix(color,amber,focus*outline);
      opacity = 1.;
    } else {
      vec3 ray = refract(-V,N,.675);
      vec3 travel = (extent-sign(ray)*point)/max(abs(ray),vec3(.00001));
      float path = max(0.,min(travel.x,min(travel.y,travel.z)));
      vec3 back = point+ray*path;
      float rear = exp(-16.*max(0.,seam(extent-abs(back))));
      vec3 interior = point+ray*(.44*path);
      vec2 pane = vec2(interior.x+.61*interior.z,interior.y+.28*interior.z)+seed;
      vec3 dust = texture2D(grain,pane*.14).rgb-.5;
      float sparks = flecks(pane*3.1);
      float crossLight = dot(interior,vec3(.91,.12,-.58))+.12*sin(seed);
      float streak = exp(-15.*abs(crossLight+.39+.045*dust.g));
      float scatter = .09*dust.r+.054*dust.g+.115*streak+.19*rear;
      float face = .69+.26*abs(N.x)+.29*max(0.,dot(N,key))+.24*grazing;
      vec3 tint = mix(vec3(.011,.37,.406),vec3(.004,.175,.288),daylight);
      vec3 dye = mix(tint,vec3(1.64,.42,.014),focus);
      float pool = exp(-3.6*y);
      float caustic = exp(-14.*y)*(.58+.42*cos(4.3*crossLight+dust.b));
      float crown = exp(-5.*(size.y-y));
      float window = clamp(.53+.29*uv.y-.19*uv.x+.16*dot(R,key),.18,.96);
      vec3 absorption = mix(vec3(.91,.19,.093),vec3(.125,.43,1.38),focus);
      vec3 transmission = exp(-absorption*path);
      float fresnel = .043+.957*pow(grazing,5.);
      float foot = 1.-smoothstep(.026,.31,back.y+extent.y);
      float ridge = exp(-17.*abs(crossLight-.39-.24*back.z));
      color = dye*(face*(.48+.63*transmission)+.43*pool+.23*crown);
      color += glint*(scatter*.43+.064*grazing*grazing+.39*sky);
      color += glint*(.13*pool+.61*caustic+.05*crown+.094*foot+.067*ridge);
      color += glint*(.22+.3*focus)*sparks;
      color = mix(color,dye*(.86+.94*window)+glint*(.042+.083*window+.18*sky+scatter*.28),top);
      vec3 horizon = reflectedCoast(R);
      color += horizon*(.11+.62*fresnel+.31*bevel)*mix(vec3(1.),vec3(1.,.65,.21),focus);
      float lens = max(0.,dot(R,normalize(beacon.xyz)));
      float flash = beacon.w*(.021+.069*rear+.084*bevel+.52*pow(lens,26.));
      color += vec3(1.,.89,.64)*flash;
      opacity += .12*(1.-transmission.g)+.12*fresnel;
      float polish = .315+.21*grazing+.28*max(0.,dot(R,key))+.18*window+.17*rear;
      float shine = rim*polish;
      #if WEEK_MAP == 1
        vec3 heat = mix(vec3(.009,.045,.084),vec3(.016,.32,.58),smoothstep(.001,.23,ratio));
        heat = mix(heat,vec3(.014,.93,.74),smoothstep(.15,.57,ratio));
        heat = mix(heat,vec3(1.3,.66,.055),smoothstep(.49,.97,ratio));
        color = mix(heat*(.81+.18*window+scatter),color,focus);
        shine *= .041+.79*focus;
        opacity = .96;
      #else
        float power=smoothstep(0.,.94,sqrt(ratio));
        vec3 grade=mix(vec3(.095,.26,.46),vec3(.63,1.18,1.3),smoothstep(.0,.68,power));
        grade=mix(grade,vec3(1.18,1.48,.72),smoothstep(.64,.98,power));
        color*=mix(grade,vec3(1.),focus);
        shine*=mix(.12+.94*power,1.,focus);
      #endif
      #if FINISH == 1
        color = mix(color,color*vec3(1.55,.86,1.27),1.-focus);
        opacity = .96;
      #elif FINISH == 2
        float notch = abs(fract(y)-.5);
        color *= 1.-.37*(1.-smoothstep(.03,.068+.4*fwidth(y),notch))*(1.-top);
        shine += .16*bevel;
      #elif FINISH == 3
        color *= .88+.16*cos(32.*y+seconds*3.1)*(1.-top)*(1.-smoothstep(.05,.23,fwidth(y)));
        opacity -= .17;
      #endif
      color += glint*shine;
      opacity = min(1.,opacity+.19*rim+.1*top+.09*pool);
    }
    if (ratio>=0.) {
      if (data.b==2.) {
        float dash = step(.5,fract((uv.x+uv.y)*4.));
        vec3 mark = mix(vec3(.76,.63,.41),vec3(2.9,1.95,.69),focus);
        color = mix(color,mark,.84*dash*mix(rim,stroke,top));
      } else if (data.b==1.) {
        float lines = fract((point.x+point.z+y)*1.48);
        color *= .62+.38*smoothstep(.08,.37,lines);
      }
    }
    if (data.a>.5) color = mix(color,vec3(dot(color,vec3(.299,.587,.114))),.4-.22*focus);
    gl_FragColor = vec4(max(vec3(0.),color),opacity);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function glass(kit,mode,light) {
  const finish = ['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style);
  return new THREE.ShaderMaterial({
    transparent:true, depthWrite:false,
    uniforms:light,
    defines:{FINISH:Math.max(0,finish),WEEK_MAP:Number(mode==='map')},
    vertexShader:vertex, fragmentShader:fragment,
  });
}
