export const vertex = `
  attribute vec4 reading;
  uniform vec3 sun, lantern;
  uniform float daylight, sweepAngle;
  uniform vec2 litStone;
  uniform mat4 clockFrame;
  flat varying vec4 data, body, keyLight;
  varying vec4 beacon;
  varying vec3 point, facet, eye;
  mat3 ortho(mat4 m) {
    return mat3(normalize(m[0].xyz),normalize(m[1].xyz),normalize(m[2].xyz));
  }
  void main() {
    data = reading;
    mat4 world = modelMatrix*instanceMatrix;
    vec4 p = world*vec4(position,1.);
    vec3 s = vec3(length(instanceMatrix[0].xyz),length(instanceMatrix[1].xyz),length(instanceMatrix[2].xyz));
    body = vec4(s,dot(instanceMatrix[3].xz,vec2(.371,.849)));
    point = (position-vec3(0.,.5,0.))*s;
    facet = normal;
    eye = (cameraPosition-p.xyz)*ortho(world);
    mat3 local = mat3(clockFrame)*ortho(instanceMatrix);
    vec2 toLit = litStone-instanceMatrix[3].xz;
    keyLight = vec4(mix(normalize(vec3(-.19,.34,-1.)),sun,daylight)*local,exp(-.045*dot(toLit,toLit))*(1.-reading.g));
    vec3 fromLens = (clockFrame*instanceMatrix*vec4(position,1.)).xyz-lantern;
    float bearing = dot(fromLens.xz*inversesqrt(max(1e-6,dot(fromLens.xz,fromLens.xz))),vec2(cos(sweepAngle),sin(sweepAngle)));
    beacon = vec4(-fromLens*local,smoothstep(.928,.999,bearing)*(1.-daylight));
    gl_Position = projectionMatrix*viewMatrix*p;
  }
`;

export const fragment = `
  uniform float seconds, daylight, twilight, hour, lift;
  uniform sampler2D grain, polar, trade;
  flat varying vec4 data, body, keyLight;
  varying vec4 beacon;
  varying vec3 point, facet, eye;

  float seam(vec3 d) {
    return min(max(d.x,d.z),max(d.y,min(d.x,d.z)));
  }

  vec3 unit(vec3 v) {
    return v*inversesqrt(max(1e-6,dot(v,v)));
  }

  mediump vec3 reflectedCoast(vec3 ray) {
    float az = abs(ray.x)+abs(ray.z)>1e-4 ? atan(ray.x,-ray.z) : 0.;
    vec2 uv = vec2(.47+.72*az,.564+1.64*asin(clamp(ray.y,-1.,1.)));
    uv.x = 1.-abs(mod(uv.x,2.)-1.);
    mediump vec3 sky = vec3(0.);
    if (daylight<1.) sky = 1.4*texture2D(polar,uv).rgb;
    if (daylight>0.) sky = mix(sky,texture2D(trade,uv).rgb,daylight);
    sky += twilight*vec3(1.35,.38,.08)*exp(-abs(ray.y-.08)*4.5);
    return mix(mix(vec3(.002,.016,.038),vec3(.008,.08,.13),daylight)+twilight*vec3(.28,.07,.02),sky,smoothstep(-.22,-.03,ray.y));
  }

  void main() {
    float ratio = data.r, focus = data.g, seed = body.w;
    vec3 size = body.xyz, extent = .5*size, d = extent-abs(point);
    vec3 V = unit(eye), N0 = unit(facet/size);
    float top = step(.999,facet.y);
    float bevel = 1.-step(.999,max(abs(facet.x),max(abs(facet.z),abs(facet.y))));
    float edge = seam(d), pixel = clamp(fwidth(edge),.003,.42);
    float rim = max(bevel,1.-smoothstep(.01,.038+.66*pixel,edge));
    float y = clamp(point.y+extent.y,0.,size.y);
    vec2 uv = point.xz/size.xz;
    float lip = .5-max(abs(uv.x),abs(uv.y));
    float stroke = 1.-smoothstep(.054,.098+min(.145,.65*fwidth(lip)),lip);
    float cut = max(.03,min(.24,.125*min(size.x,size.z)));
    float crownD = min(min(d.x,d.z),(.85-abs(uv.x)-abs(uv.y))*.7071*min(size.x,size.z));
    float crown = top*(1.-smoothstep(.016,cut+.5*pixel,crownD));
    float crease = top*(1.-smoothstep(.008,.028+.68*pixel,abs(crownD-cut*.86)));
    vec2 outXZ = sign(point.xz)*(1.-smoothstep(.016,cut,d.xz));
    vec2 plane = max(vec2(0.),abs(uv)-.285);
    vec2 slope = sign(uv)*mix(plane,vec2(1.),smoothstep(.53,.68,dot(abs(uv),vec2(1.))));
    vec2 crownNormal = .58*outXZ+.22*slope;
    vec3 N = unit(N0+vec3(crownNormal.x,0.,crownNormal.y)*(.16+.84*top));
    vec3 R = reflect(-V,N), K = unit(keyLight.xyz);
    float g = 1.-clamp(dot(N,V),0.,1.), g2 = g*g, fresnel = .045+.955*g2*g2*g;
    mediump vec3 horizon = reflectedCoast(R);
    mediump vec3 glint = mix(mix(vec3(.11,1.16,1.54),vec3(.22,1.28,1.66),daylight),vec3(2.5,1.16,.16),focus);
    mediump vec3 warmKey = mix(vec3(.82,.96,1.24),vec3(1.42,1.22,.92),daylight)+twilight*vec3(1.95,.54,.09);
    float opacity = .74+.11*daylight+.11*focus;
    mediump vec3 color;
    if (ratio<=0.) {
      float outline = mix(1.,stroke,top);
      color = mix(vec3(.004,.018,.032),vec3(.013,.046,.066),daylight)+horizon*(.04+.26*fresnel+.1*crown)+vec3(.034,.132,.17)*max(outline,crease*.35);
      if (ratio<0.) color = vec3(.03,.032,.048)+horizon*(.03+.12*fresnel)+vec3(.54,.56,.62)*(1.-smoothstep(.075,.155,abs(uv.x-uv.y)))*top;
      color = mix(color,vec3(2.4,.74,.022),focus*outline);
      opacity = 1.;
    } else {
      vec3 ray = refract(-V,N,.652);
      vec3 travel = (extent-sign(ray)*point)/max(abs(ray),vec3(.00001));
      float sideT = min(travel.x,travel.z), path = max(0.,min(sideT,travel.y));
      vec3 back = point+ray*path;
      float wallHit = 1.-smoothstep(-.04,.04,sideT-travel.y);
      float rear = exp(-11.*max(0.,seam(extent-abs(back))));
      float ch = max(path,.95);
      vec3 p1 = point+ray*(.28*ch), p2 = point+ray*(.64*ch);
      vec2 micro = clamp((texture2D(grain,(vec2(p1.x+.58*p1.z,p1.y+.34*p1.z)+seed)*.22).xy-vec2(.498,.492))*14.,-1.,1.);
      float cs = cos(seed), sn = sin(seed);
      vec3 q1 = vec3(cs*p1.x-sn*p1.z,p1.y*.72,sn*p1.x+cs*p1.z), q2 = vec3(cs*p2.x+sn*p2.z,p2.y*.64,-sn*p2.x+cs*p2.z);
      vec2 u = vec2(dot(q1,vec3(.54,.26,-.36))+.24*sin(q1.z*1.12+seed),dot(q2,vec3(-.38,.31,.56))+.22*cos(q2.x*1.06-seed))+.045*micro;
      vec2 f = fract(u), ew = .042+1.1*min(fwidth(u),.3), cb = smoothstep(vec2(0.),ew,f)*(1.-smoothstep(1.-ew,vec2(1.),f));
      vec2 ph = floor(u)*vec2(2.17,2.71)+seed*vec2(1.4,-1.7)+(hour*6.2831853+seconds*.42)*vec2(.46,-.36);
      vec3 hIn = unit(K-ray), fn1 = unit(vec3(cos(ph.x),.58,sin(ph.x))), fn2 = unit(vec3(sin(ph.y),.52,cos(ph.y)));
      vec2 al = max(vec2(0.),vec2(dot(hIn,fn1),dot(hIn,fn2))), fac = mix(vec2(.1),al*al*al*(.46+.54*f),cb);
      mediump vec3 trans = exp(-mix(vec3(1.7,.38,.16),vec3(.14,.72,2.),focus)*(.46+.64*min(path,5.)));
      float seat = mix(smoothstep(0.,.22,y),1.,top);
      mediump vec3 bed = mix(mix(vec3(.002,.014,.034),vec3(.008,.07,.118),daylight),mix(vec3(.034,.018,.007),vec3(.065,.04,.02),daylight),smoothstep(.1,3.,lift));
      float wave = .55+.45*cos(3.6*dot(back.xz,vec2(.78,.62))+seconds*.48+micro.x*2.);
      float tir = max(wallHit,crown)*(.34+.66*rear), pool = (1.-top)*exp(-3.6*max(0.,y-.16))*seat*wave;
      vec3 Rm = unit(R+vec3(micro.x,0.,micro.y)*.028), L = unit(beacon.xyz);
      float rk = max(0.,dot(Rm,K)), r = rk*rk; r *= r; r *= r; r *= r;
      float specKey = r*r*r, specPin = specKey*specKey*r;
      float rl = max(0.,dot(Rm,L)), l = rl*rl; l *= l; l *= l;
      float lampSpec = l*l*l, warmGlow = (1.-.84*daylight)/(1.+.00038*dot(beacon.xyz,beacon.xyz));
      float lampFac = max(0.,dot(unit(L-ray),fn1)), edgeCut = max(bevel,crown);
      mediump vec3 dye = mix(mix(vec3(.002,.145,.258),vec3(.002,.112,.224),daylight),vec3(.72,.135,.003),focus);
      mediump vec3 disp = mix(vec3(.72,1.06,1.24),vec3(1.24,.94,.64),clamp(g*1.3+.25*rk,0.,1.));
      float trough = top*smoothstep(.02,.15,crownD)*(1.-smoothstep(.15,.38,crownD));
      float bodyLight = (.24+.2*abs(N.x)+.42*max(0.,dot(N,K))+.16*g)*(1.-.4*trough);
      color = bed*trans*(1.-wallHit)*(1.-.35*focus)+dye*(bodyLight*(.16+.84*trans)+.22*pool+.14*exp(-4.6*(size.y-y))+.32*wallHit);
      color += glint*(.58*fac.x+.42*fac.y+.36*((1.-cb.x)*al.x*al.x+(1.-cb.y)*al.y*al.y*.65))*(.3+.7*trans);
      color += glint*disp*(.26*tir+.18*rear+.14*(1.-wallHit)*smoothstep(.04,.34,min(extent.x-abs(back.x),extent.z-abs(back.z)))*wave+.2*pool);
      vec2 pavilion = abs(uv-ray.xz*min(path,.76)/size.xz);
      float cutLine = abs(pavilion.x-pavilion.y);
      float fire = (1.-smoothstep(.009,.021+min(.061,fwidth(cutLine)),cutLine))*smoothstep(.09,.36,max(pavilion.x,pavilion.y));
      float key = dot(vec2(-.34,.84),crownNormal);
      float shoulders = top*smoothstep(.12,.32,max(pavilion.x,pavilion.y));
      color *= 1.-.54*trough-.24*shoulders;
      color += glint*top*(fire*(.029+.116*shoulders)*(.46+.54*al.x)*(.31+.69*trans)+crown*max(0.,key+.1)*.53);
      float shine = max(rim,max(crease*.69,crown*.29))*seat*(.09+.22*g+.48*rk+.36*lampSpec*warmGlow+.2*rear), surf = 1.;
      #if WEEK_MAP == 1
        mediump vec3 heat = mix(vec3(.008,.042,.088),vec3(.012,.3,.6),smoothstep(.001,.23,ratio));
        heat = mix(heat,vec3(.012,.92,.76),smoothstep(.15,.57,ratio));
        heat = mix(heat,vec3(1.28,.62,.045),smoothstep(.49,.97,ratio));
        color = mix(heat*(.22+.32*trans.g+.64*fac.x+.46*fac.y+.28*tir-.26*trough),color,focus);
        shine *= .14+.68*focus; surf = .7+.3*focus; opacity = .96;
      #else
        float power = smoothstep(0.,.94,sqrt(ratio));
        mediump vec3 grade = mix(vec3(.12,.32,.6),vec3(.46,1.08,1.28),smoothstep(.0,.68,power));
        grade = mix(grade,vec3(.96,1.38,.82),smoothstep(.64,.98,power));
        color *= mix(grade,vec3(1.),focus);
        shine *= mix(.2+.8*power,1.,focus); surf = mix(.5+.5*power,1.,focus);
      #endif
      float dark = 1.-.6*max(fac.x,fac.y);
      mediump vec3 warm = vec3(1.65,.46,.04)*warmGlow*(.26*lampFac*lampFac*lampFac*cb.x*dark+(.14+.75*edgeCut)*lampSpec)
        +vec3(1.7,.44,.03)*keyLight.w*(1.-.55*daylight)*(.28*edgeCut+.24*rear*dark+.14*pool);
      color += surf*(warm*(1.-.65*focus)+warmKey*(.38*specKey+1.45*specPin*(.16+.84*edgeCut))
        +horizon*(.04+.58*fresnel+.22*edgeCut)*mix(vec3(.92,1.,1.06),mix(vec3(1.,.7,.32),vec3(.6,.92,1.16),fresnel),focus)
        +vec3(1.15,.82,.34)*beacon.w*(.04+.16*rear+.32*edgeCut+.28*fac.x+.95*lampSpec));
      color *= mix(.28,1.,seat)*(.65+.35*top);
      opacity += .14*(1.-trans.g)+.16*fresnel+.06*wallHit;
      #if FINISH == 1
        color = mix(color,color*vec3(1.55,.86,1.27),1.-focus); opacity = .96;
      #elif FINISH == 2
        color *= 1.-.37*(1.-smoothstep(.03,.068+.4*fwidth(y),abs(fract(y)-.5)))*(1.-top);
        shine += .22*max(bevel,crease*.45)*seat;
      #elif FINISH == 3
        color *= .88+.16*cos(32.*y+seconds*3.1)*(1.-top)*(1.-smoothstep(.05,.23,fwidth(y)));
        opacity = max(.18,opacity-.17);
      #endif
      color += glint*disp*shine;
      opacity = min(1.,opacity+.16*rim*seat+.08*top+.05*pool);
    }
    if (ratio>=0.) {
      if (data.b==2.) color = mix(color,mix(vec3(.76,.63,.41),vec3(2.4,1.65,.58),focus),.84*step(.5,fract((uv.x+uv.y)*4.))*mix(rim,stroke,top));
      else if (data.b==1.) color *= .62+.38*smoothstep(.08,.37,fract((point.x+point.z+y)*1.48));
      else if (data.b>2.5) {
        float ov = max(rim,crease*.65)*(.84+.16*sin(seconds*3.));
        color = mix(color,vec3(1.65,.11,.03),min(1.,.86*ov))+vec3(.45,.04,.01)*exp(-5.*(size.y-y))*ov;
      }
    }
    if (data.a>.5) color = mix(color,vec3(dot(color,vec3(.299,.587,.114))),.4-.22*focus);
    gl_FragColor = vec4(max(vec3(0.),color),opacity);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;
