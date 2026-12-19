import { interiors } from './tower-interiors.js';

export const vertex = `
  attribute float part;
  uniform float time;
  varying vec3 local, surface, eye;
  varying vec2 panel;
  flat varying float piece, flash;
  void main() {
    local = position;
    surface = normal;
    panel = uv;
    piece = part;
    float t = mod(time+2.1,17.9);
    flash = exp(-10.*abs(t-6.))+.37*exp(-13.*abs(t-6.24));
    vec4 world = modelMatrix * vec4(position,1.);
    eye = (cameraPosition-world.xyz) * mat3(modelMatrix);
    vec3 axis=modelMatrix[2].xyz,up=modelMatrix[1].xyz;
    float length2=max(1e-12,dot(axis,axis));
    float rake=dot(up,axis)/length2;
    up-=axis*rake;
    float invStretch=sqrt(length2/max(1e-12,dot(up,up)));
    surface.y=(surface.y-rake*surface.z)*invStretch;
    eye.y=(eye.y-rake*eye.z)*invStretch;
    gl_Position = projectionMatrix * (viewMatrix * world);
  }
`;

export const fragment = (nightSky,part) => `
  uniform float baseY, roofY, levelY, limitY, storey, reveal, time, seed, chosen, finish, over;
  varying vec3 local, surface, eye;
  varying vec2 panel;
  flat varying float piece, flash;

  uniform float design;
  ${nightSky}
  ${Object.entries(part).map(([name,value]) => `const float ${name.toUpperCase()} = ${value}.;`).join('\n')}

  vec3 hash(vec2 p) {
    vec3 h = fract(vec3(p.xyx)*vec3(.1031,.11369,.13787)+seed);
    h += dot(h,h.yzx+19.19);
    return fract((h.xxy+h.yzz)*h.zyx);
  }

  float strip(float x,float halfWidth,float pixel) {
    float width = max(halfWidth,pixel);
    return (halfWidth/width)*(1.-smoothstep(width-pixel,width+pixel,abs(x)));
  }

  float wave(vec2 p){vec2 q=p+.4*sin(p.yx*1.4+seed*4.);return .5+.3*sin(q.x+q.y*.8)+.19*cos(q.x*2.1-q.y*1.9);}
  float boxAO(vec2 p,vec2 b){return exp(-length(max(p-b,0.))*5.);}

  ${interiors}

  void main() {
    vec3 v = normalize(eye);
    vec3 n = normalize(surface);
    float y = local.y;
    float pitch = (y-baseY)/storey;
    float fp = fract(pitch), up = step(baseY+storey*1.5,y)*step(y,roofY);
    float cutoff = mix(baseY,levelY,reveal);
    float known = step(0.,levelY);
    float excess = step(limitY,y)*over;
    float lit = known*step(baseY,y)*(1.-step(cutoff,y));
    float dy = max(.001,fwidth(y)*.53);
    float facing = clamp(dot(n,v),0.,1.);
    float fresnel = pow(1.-facing,3.);
    float sky = max(0.,dot(n,vec3(-.61,.68,.4)));
    vec3 r = reflect(-v,n);
    float turning = sin(12.*r.x+7.*r.z+2.*r.y);
    float glint = pow(abs(turning),14.);
    vec3 steel = vec3(.41,.63,.91);
    vec3 gold = vec3(1.,.55,.229);
    vec3 tint = design==1. ? vec3(.66,.77,.95) : design==2. ? vec3(.26,.65,.79) : steel;
    vec3 metal = steel*(.035+.113*sky+.162*fresnel+.072*glint);
    vec3 color = metal;
    bool lobby = piece==LOBBY;
    vec2 grid = vec2(panel.x/3.,pitch*(lobby ? .5 : 1.));
    vec2 aa = max(.53*fwidth(grid),vec2(.0001));
    vec2 puv = max(.53*fwidth(panel),vec2(.0001)), pe = min(panel,1.-panel);
    vec2 pixel = max(vec2(.001),fwidth(local.xz)*.53/storey);
    float pA = max(puv.x,puv.y), e = min(pe.x,pe.y), px = max(pixel.x,pixel.y)*storey, span = dot(local.xz,n.zx*vec2(1.,-1.));
    bool wet = false;
    float pool = 0., mask = 0., ao = 1.;
    vec2 warp = vec2(0.);

    if (piece==DOOR) {
      float mullion = strip(abs(fract(panel.x*4.+.5)-.5),.044,aa.x*12.);
      float bars = max(mullion,strip(panel.y-.805,.018,aa.y));
      color = tint*(.05+.22*fresnel)+gold*lit*(.13+.48*panel.y);
      color = mix(color,metal*.34+gold*lit*.019,bars*.96);
    } else if (piece==GLASS || lobby) {
      vec3 along = normalize(vec3(n.z,0.,-n.x));
      vec2 ray = -vec2(dot(v,along)*.92,dot(v,cross(n,along))*(lobby ? .67 : 1.17))/max(.09,facing);
      vec3 pane = hash(vec2(floor(panel.x),floor(grid.y)));
      float joint = abs(fract(panel.x+.5)-.5);
      float seam = abs(fract(grid.x+.5)-.5);
      float frame = strip(joint,.031,aa.x*3.);
      float post = strip(seam,design==1. ? .028 : .012,aa.x);
      float sill = strip(abs(fract(grid.y+.5)-.5),lobby ? .022 : design==2. ? .039 : .066,aa.y);
      float bars = max(sill,max(frame,post));
      vec3 view = normalize(r+along*(pane.x-.5)*.026+vec3(0.,(pane.y-.5)*.018,0.));
      vec3 reflected = farCity(view,time);
      color = tint*(.013+.014*pane.z+.059*sky+.029*glint+.13*fresnel);
      color += reflected*(.62+.83*fresnel)*(.74+.53*pane.x);
      color *= .76+.24*hash(vec2(floor(panel.x),6.)).x;
      if (lit>.5) {
        vec3 inside = roomLight(grid,ray,aa,lobby);
        float stops = floor((levelY-baseY)/storey)-3.;
        if (design==1. && !lobby && stops>0. && surface.z>.99) {
          float travel = smoothstep(.12,.88,abs(fract(time/(stops*1.8+6.)+seed)*2.-1.));
          vec2 cab = vec2(local.x/storey,pitch-2.5-stops*travel)+ray*.098;
          float shaft = strip(cab.x,.44,aa.x);
          float car = rect(cab,vec2(.36,.39),aa);
          inside *= 1.-shaft*.91;
          inside += gold*(.053*shaft+1.72*car*strip(cab.y-.264,.062,aa.y));
          inside += vec3(.46,.72,1.)*car*max(.04,.22+.45*cab.y);
        }
        inside *= mix(vec3(1.),vec3(1.36,.22,.21),excess);
        color += inside*(1.-.83*fresnel)*(.72+.29*facing)*1.48;
        color += gold*.033;
      } else {
        float shade = smoothstep(.22,.84,pane.z)*step(.42,pane.y);
        float edge = fract(grid.y)+shade-1.;
        color += tint*(.036+.062*pane.x)*smoothstep(-aa.y,aa.y,edge);
        color += steel*(.12*strip(edge,.021,aa.y)+.016+.034*fresnel);
        color += vec3(.91,.64,.41)*.21*step(.86,pane.x)*strip(fract(grid.y)-.74,.11,aa.y);
      }
      color = mix(color,metal*.34+gold*lit*.019,bars*.96);
      color += steel*.12*strip(joint-.054,.009,aa.x*3.)*(1.-bars);
      if (finish>1.5 && finish<2.5) color += (.1+.11*lit)*steel*post;
      if (finish>2.5) color += vec3(.048,.39,.65)*bars*.64;
    } else if (piece==BASALT || piece==COPING) {
      bool dark = piece==BASALT;
      vec3 slab = metal+steel*(.06+.08*sky);
      if (n.y>.7) {
        vec2 p = local.xz*(dark?vec2(.74,.42):vec2(.92));
        if (!dark) p.x += mod(floor(p.y),2.)*.5;
        vec2 pf = fract(p+.5)-.5;
        float seam = max(strip(pf.x,.02,px*.7),strip(pf.y,.02,px*.7));
        float w = wave(local.xz*.7+floor(pitch)*1.7), shade = up*smoothstep(.24,.55,panel.y)*.48, rim = exp(-panel.y*16.);
        if (dark) {
          seam = max(seam,strip(panel.y-.08,.015,puv.y));
          if (y>roofY) {
            vec2 q = abs(local.xz-vec2(design==0.?2.08:design==2.?1.18:0.,0.)), h = design==2.?vec2(1.84,1.35):vec2(1.36,1.1);
            shade = max(boxAO(q,h),boxAO(vec2(min(q.x,abs(q.x-h.x*.57)),abs(q.y-h.y*1.42)),vec2(h.y*.24)));
            if (design==2.) shade = max(shade,boxAO(vec2(abs(q.x-1.8),q.y),vec2(.05,1.76)));
            shade *= .74;
          }
        }
        wet = true; warp = vec2(w-.5,.5-w)*.07; mask = dark?1.:.82;
        ao = 1.-min(.82,max(rim*(dark?.64:.48),shade));
        pool = smoothstep(.45,.7,w+.22*rim-.22*shade);
        color = (dark?metal*.42*(.8+.3*w):slab*(.9+.18*hash(floor(p)).x))*(1.-.4*seam)+steel*.04*strip(panel.y-.02,.015,puv.y)+gold*lit*(dark?.04:.16+.08*pool);
      } else if (abs(n.y)<.5) {
        bool pot = dark && up>.5 && fp<.35;
        float f = pot?6.:(dark?.95:1.1)/storey, bot = .5+.5*smoothstep(0.,.22,panel.y);
        color = (pot?mix(metal,gold*.2,.5)*(.8+sky):(dark?metal*.34:slab)*(.85+.24*wave(vec2(span,floor(pitch)*2.))))
          *(1.-.42*strip(fract(span*f)-.5,pot?.11:.02,px*f))*(1.-strip(panel.y-(pot?.84:.34),.06,puv.y)*(pot?.45:dark?0.:.26))*bot
          +(pot?gold*.24:steel*(.06+.1*fresnel))*strip(panel.y-.93,.06,puv.y)+gold*lit*(dark?.05:.16*bot);
      } else color *= dark?.29:1.;
    } else if (piece==RAIL) {
      float post = strip(fract(span/storey+.5)-.5,.03,px/storey), frame = max(post,strip(pe.y-.06,.06,puv.y));
      color = mix(tint*(.03+.07*sky+.16*fresnel),metal*.7+steel*(.16*post+.25*panel.y),frame)*(.6+.4*smoothstep(0.,.14,panel.y))+gold*lit*.09*panel.y;
      wet = true; pool = .68; mask = .78*(1.-frame);
    } else if (piece==PIER || piece==BRONZE) {
      bool pier = piece==PIER;
      vec3 alloy = (pier?vec3(.66,.77,.91):vec3(.68,.439,.247))*(.07+.23*sky+.19*fresnel+.17*glint+.09*chosen);
      if (!pier && n.y>.85 && up>.5 && fp>.05 && fp<.25) {
        vec3 soil = gold*.03*(.6+wave(local.xz*7.))*(1.-.7*boxAO(abs(panel-.5),vec2(0.)));
        color = mix(soil,alloy*1.3+lit*gold*.08,1.-smoothstep(.12-pA,.12+pA,e));
      } else {
        float cap = step(.7,n.y), shade = mix(.48+.52*smoothstep(0.,.11,pe.y),1.,cap);
        float groove = (.5*strip(abs(panel.x-.5)-.35,.04,puv.x)+(pier?.26*strip(pe.y-.07,.03,puv.y):0.))*(1.-cap);
        color = (alloy*(.88+.22*wave(vec2(local.x*2.,y)))*(1.-groove)+(pier?steel:gold)*(.06+.1*fresnel)*strip(mix(pe.x,e,cap)-.06,.04,pA)+lit*gold*(.07+.16*glint))*shade+steel*(.05+.12*fresnel)*max(0.,n.y);
      }
    } else if (piece==SKYLIGHT) {
      vec2 tiles = panel*vec2(4.,3.), edge = abs(fract(tiles)-.5);
      float frame = max(strip(edge.x-.5,.06,puv.x*4.),strip(edge.y-.5,.06,puv.y*3.));
      vec3 pane = hash(floor(tiles));
      color = mix(tint*(.06+.05*pane.z+.06*sky)+gold*lit*.1,metal*.38+steel*.1*sky,frame);
      wet = true; pool = .88; mask = 1.-frame; ao = mix(design==2.?.8-.2*cos((panel.y-.5)*42.7):1.,1.,frame); warp = (pane.xy-.5)*.07;
    } else if (piece==LOUVER) {
      color *= mix(.26+.7*strip(fract(y/storey*18.)-.5,.2,dy/storey*18.),.85,strip(e,.06,pA))*(.4+.6*smoothstep(0.,.22,panel.y));
    } else if (piece==FAN) {
      vec2 p = panel-.5;
      float fan = length(p), edge = strip(e-.06,.035,pA), blade = (.5+.5*sin(5.*(atan(p.y,p.x+.0001)+time*1.8)-fan*7.))/(1.+12.*pA);
      color = mix(metal*(.15+.2*blade)+steel*.16*strip(fract(fan*11.)-.5,.13,pA*11.),metal*(1.1-.25*edge),smoothstep(.42-pA,.42+pA,fan));
    } else if (piece==BEACON) {
      color = vec3(3.4,.024,.007)*(.72+.28*sin(time*2.4+seed));
    } else if (piece==LEAVES) {
      float leaf = mix(wave(local.xz*5.+y*3.),wave(local.xz*14.+y*11.),.4/(1.+12.*px));
      color = (mix(vec3(.016,.06,.03),vec3(.13,.25,.065),clamp(leaf*.7+.4*max(0.,n.y),0.,1.))*(.35+.85*sky)+steel*(.05+.2*fresnel)*leaf*max(.1,n.y)+vec3(.14,.16,.03)*lit*(.2+.8*leaf))*(.48+.52*smoothstep(.15,.36,fp));
    } else if (piece==SOFFIT) {
      vec2 cell = local.xz/storey;
      vec2 p = fract(cell)-.5;
      float joint = max(strip(p.x,.021,pixel.x),strip(p.y,.021,pixel.y));
      float lamp = rect(abs(p)-.25,vec2(.046),pixel);
      color = (metal*.23+gold*lit*.136)*(1.-.78*joint)+gold*lit*lamp*1.8;
    } else if (piece==LANTERN) {
      color = gold*(.04+2.4*lit);
    }

    if (wet) {
      float ring = 0.;
      if (n.y>.7) {
        vec2 p = local.xz*1.6;
        vec3 h = hash(floor(p));
        float t = time*.7+h.x, age = fract(t);
        vec2 g = fract(p)-(.25+.5*fract(h.yz+floor(t)*.37));
        ring = strip(length(g)-.24*age,.02,px*1.6)*(1.-age)/(1.+25.*px);
        warp += g*ring*.8*pool;
      }
      vec3 reflected = farCity(vec3(r.x+warp.x,-.12+r.y*.15,r.z+warp.y),time)*mix(vec3(1.),steel*1.6,step(.5,n.y)*.45);
      float m = (.14+.44*pool+.26*fresnel)*mask;
      color = (mix(color,reflected*(.55+.55*pool)+gold*lit*.1,m)+(steel*.16+reflected*.5)*ring*m)*ao;
    }

    if (y>roofY && (piece==PIER || piece==BRONZE || piece==COPING)) {
      color += (piece==BRONZE ? gold*.6 : tint*.8)*(.07+.3*glint+.16*sky);
    }
    float altitude = smoothstep(.04,.97,(y-baseY)/(roofY-baseY));
    vec2 bearing = v.xz * inversesqrt(max(.0001,dot(v.xz,v.xz)));
    vec2 radial = local.xz * inversesqrt(max(.12,dot(local.xz,local.xz)));
    float outside = smoothstep(.39,.97,abs(dot(radial,vec2(-bearing.y,bearing.x))));
    vec3 skyLight = vec3(.38,.67,1.13);
    float facingSky = max(0.,dot(n,vec3(-.58,.64,-.504)));
    float source = smoothstep(-.89,.75,dot(radial,vec2(-.77,-.64)));
    float shell = piece==GLASS ? .64 : (piece==PIER || piece==RAIL || piece==COPING || piece==BRONZE) ? 1. : .23;
    float key = (.23+.77*altitude)*(.84+.16*chosen)*ao;
    float edge = (.33+.67*source)*(.08+.28*fresnel+.32*outside)*(.57+.43*glint);
    float shine = max(0.,dot(r,vec3(-.58,.64,-.504)));
    shine*=shine;shine*=shine;shine*=shine;
    color += skyLight*key*(.065*facingSky+shell*(edge+.28*shine))*(1.+flash*1.7);
    if (finish>.5 && finish<1.5) color = mix(color,vec3(1.,.86,.68)*dot(color,vec3(.3,.6,.1)),.62)+.036;
    if (finish>2.5) color = mix(color,steel*color.r,.46)+vec3(.0,.041,.068)*fresnel;
    if (y<roofY+storey*.08) {
      float line = strip(y-cutoff,.046*storey,dy);
      float halo = exp(-abs(y-cutoff)*11./storey);
      color += over*vec3(2.4,.28,.04)*strip(y-limitY,.029*storey,dy)*reveal;
      color += mix(vec3(.96,.98,1.),vec3(1.,.108,.032),over)*known*reveal
        *((4.1+chosen*1.85)*line+.46*halo);
    }
    gl_FragColor = vec4(color,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;
