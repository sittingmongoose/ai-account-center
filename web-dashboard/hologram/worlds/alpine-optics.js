export const grain = `
  float corner(vec3 q) {
    q += dot(q,q.yzx+33.33);
    return fract((q.x+q.y)*q.z);
  }
  vec3 seedAt(vec2 p) {
    return fract(p.xyx*vec3(.1031,.103,.0973));
  }
  float hash(vec2 p) {
    return corner(seedAt(p));
  }
  float noiseAt(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f*f*(3.-2.*f);
    vec3 a = seedAt(i), b = seedAt(i+1.);
    return mix(mix(corner(a),corner(vec3(b.x,a.y,b.z)),f.x),
               mix(corner(vec3(a.x,b.y,a.z)),corner(b),f.x),f.y);
  }
`;

export const ridgeRise = `
  uniform float growth;
  float elevationAt(float x) {
    return smoothstep(0.,.38,growth-.59*max(0.,(x+35.)/70.));
  }
`;

export const ice = {
    vertexShader: `
      ${ridgeRise}
      attribute vec3 geology;
      uniform float depth;
      uniform vec3 viewer;
      uniform float limit;
      varying vec3 p, field, slope, view;
      varying float excess;
      void main() {
        field = geology;
        p = position;
        if (growth<1.) {
          float rise = elevationAt(p.x);
          p.y *= rise;
          if (rise==0.) p.z = depth;
        }
        excess = p.y-limit;
        slope = normal;
        vec4 eye = modelViewMatrix*vec4(p,1.);
        view = viewer-p;
        gl_Position = projectionMatrix*eye;
      }
    `,
    fragmentShader: `
      uniform float seconds, finish, focus;
      uniform vec3 tint;
      uniform vec4 iceSlant;
      uniform sampler2D granite, graniteRelief;
      varying vec3 p, field, slope, view;
      varying float excess;
      ${grain}
      mediump float contour(float x) {
        float w = max(.001,fwidth(x));
        float f = abs(fract(x+.5)-.5);
        mediump float mw = w, mf = f;
        return (1.-smoothstep(.02,.02+mw,mf))*(1.-smoothstep(.15,.5,mw));
      }
      vec3 cleavage(vec3 q) {
        return vec3(dot(q,vec3(.47,-.14,.28)),dot(q,vec3(.22,.31,-.19)),dot(q,vec3(-.094,.43,.26)));
      }
      mediump vec3 cleavageM(mediump vec3 q) {
        return vec3(dot(q,vec3(.47,-.14,.28)),dot(q,vec3(.22,.31,-.19)),dot(q,vec3(-.094,.43,.26)));
      }
      mediump vec3 facingNormal(mediump vec3 axis) {
        mediump vec4 tilt = iceSlant;
        axis.y -= dot(axis,tilt.xyz)*tilt.w;
        return normalize(axis);
      }
      mediump vec3 seam(mediump vec3 distanceToCut,mediump vec3 width) {
        mediump vec3 invReach = 1./(.032+.9*width);
        mediump vec3 t = clamp(distanceToCut*invReach,0.,1.);
        return (1.-t*t*(3.-2.*t))*min(vec3(1.),.088*invReach)
          *(1.-smoothstep(vec3(.21),vec3(.5),width));
      }
      void main() {
        vec3 across = dFdx(p), along = dFdy(p);
        vec2 uv = vec2(p.x+.58*p.z-.12*p.y,p.y-.63*p.z);
        vec2 talus = vec2(p.x-.47*p.z,p.y+.29*p.x+.53*p.z);
        mediump float basin = noiseAt(uv*.21);
        mediump float flake = noiseAt(talus*.72+.57*basin);
        mediump float chip = noiseAt(uv*vec2(2.32,1.24)+.83*flake);
        vec3 grain = p*.124+vec3(.014*basin,.017*flake,.021*chip);
        vec3 dgx = dFdx(grain), dgy = dFdy(grain);
        vec3 planes = cleavage(p)+vec3(.63*basin+.082*flake,.8*basin+.17*flake,.58*basin+.21*flake);
        vec3 footprintH = fwidth(planes);
        mediump float fx = field.x;
        if (field.y < -.5) {
          float x = p.x+.88*p.y-.05*p.z;
          mediump float mw = max(.001,abs(dot(across,vec3(1.,.88,-.05)))+abs(dot(along,vec3(1.,.88,-.05))));
          mediump float mf = abs(fract(x+.5)-.5);
          mediump float c = (1.-smoothstep(.02,.02+mw,mf))*(1.-smoothstep(.15,.5,mw));
          gl_FragColor = vec4(vec3(.035,.059,.087)+vec3(.09)*c,1.-smoothstep(.04,.48,fx));
        } else {
        vec3 faceH = normalize(cross(across,along));
        mediump vec3 face = faceH;
        float sunrise = .5-.5*cos(seconds*.056);
        vec3 sunH = normalize(vec3(-.85,.36+.05*sunrise,.33+.06*sunrise));
        mediump vec3 sun = sunH;
        mediump vec3 mSlope = slope;
        mediump vec3 base = normalize(mix(face,mSlope,.55+.26*basin)+.0001);
        mediump vec3 weight = base*base;
        weight *= weight;
        weight *= step(.01*(weight.x+weight.y+weight.z),weight);
        weight /= max(.0001,weight.x+weight.y+weight.z);
        mediump vec3 bump = vec3(0.);
        if (weight.x>0.) {
          mediump vec3 t = textureGrad(graniteRelief,grain.zy,dgx.zy,dgy.zy).xyz;
          mediump vec3 e = t*2.-1.;
          bump.yz += weight.x*e.yx*step(-.5,e.z);
        }
        if (weight.z>0.) {
          mediump vec3 t = textureGrad(graniteRelief,grain.xy,dgx.xy,dgy.xy).xyz;
          mediump vec3 e = t*2.-1.;
          bump.xy += weight.z*e.xy*step(-.5,e.z);
        }
        if (weight.y>0.) {
          mediump vec3 t = textureGrad(graniteRelief,grain.xz,dgx.xz,dgy.xz).xyz;
          mediump vec3 e = t*2.-1.;
          bump.xz += weight.y*e.xy*step(-.5,e.z);
        }
        mediump float lip = smoothstep(.37,.82,chip+.16*flake);
        if (lip>0.) {
          float fold = p.y+.25*p.z+.29*p.x+.78*basin+.21*flake;
          mediump float cleave = noiseAt(vec2(.68*uv.x+.11*uv.y,.71*fold)+.41*flake);
          lip *= smoothstep(.6,.83,cleave);
        }
        mediump vec3 n = normalize(base+.48*bump+vec3(.099*(chip-.5),.14*lip,.071*(flake-.5)));
        mediump float py = p.y, pz = p.z, fz = field.z;
        mediump float moraineW = 0., moraineScale = 0.;
        if (py<2.3 && n.y<.71) {
          mediump float debris = (1.-smoothstep(.06,2.3,py))*(1.-smoothstep(.24,.71,n.y));
          vec2 rockUV = grain.xz+.07*p.y;
          mediump vec3 gTex = textureGrad(granite,rockUV,dgx.xz+.07*across.y,dgy.xz+.07*along.y).rgb;
          mediump float grit = dot(gTex,vec3(.24,.62,.14));
          mediump float moraine = smoothstep(.45,.74,.48*flake+.31*basin+.23*(1.-grit)+.22*lip);
          moraineW = .59*debris*moraine;
          moraineScale = clamp(.84+3.1*(grit-.6),.21,1.57);
        }
        mediump float openSky = 1.-.88*fz;
        mediump float toe = 1.-smoothstep(.09,1.19,py+.51*(basin-.5));
        float coverH = clamp(seconds/32.,0.,1.);
        mediump float cover = coverH;
        mediump float firnLine = smoothstep(.24,4.,py);
        mediump float driftBase = base.y+.46*(basin-.5)+.23*cover+.18*toe+.13*lip;
        mediump vec3 footprint = footprintH;
        mediump vec3 eye = normalize(view + iceSlant.xyz*view.y);
        mediump vec3 localEye = normalize(view);
        mediump vec3 mAcross = across, mAlong = along;
        mediump vec3 projectedNormal = mSlope/max(.22,dot(mSlope,localEye));
        mediump vec3 width = abs(cleavageM(mAcross-localEye*dot(mAcross,projectedNormal)))
          +abs(cleavageM(mAlong-localEye*dot(mAlong,projectedNormal)));
        width = max(vec3(.026),width+.18*footprint);
        vec3 offsetH = fract(planes)-.5;
        mediump vec3 offset = offsetH;
        mediump vec3 dist = abs(offset);
        mediump vec3 seams = seam(dist,width);
        mediump float firn = smoothstep(.54,.88,.59*flake+.35*chip+.31*lip+.22*seams.z);
        mediump float wind = 0., snow = 0., alpha = 1.;
        if (firnLine<1. || driftBase+.24*firn>.12) {
          wind = noiseAt(p.xz*vec2(.77,1.37)+flake+.31*p.y);
          mediump float drift = driftBase+.26*(wind-.5);
          if (firnLine<1. || drift<.71) {
            snow = smoothstep(.25,.71,drift+.24*firn);
            if (firnLine<1.) {
              mediump float frost = smoothstep(.14,.76,.56*wind+.26*flake+.23*chip+.18*cover);
              snow *= mix(.29+.58*frost,1.,firnLine);
            }
          } else {
            snow = 1.;
          }
        }
        mediump vec3 blue = vec3(0.);
        if (snow<1.) {
          mediump vec3 bevel = clamp(offset/width,-1.,1.)
            *smoothstep(vec3(0.),.06+width,.5-dist);
          mediump float split = smoothstep(.05,.31,dist.y+.33*(basin-.5));
          mediump vec3 cut = vec3(.24,-.07,.14)*bevel.x*split
            +vec3(.14,.21,-.12)*bevel.y*(1.-split)+vec3(-.023,.067,.028)*bevel.z;
          mediump vec3 facet = facingNormal(mix(n,mSlope,.41)+cut);
          mediump float edge = 1.-clamp(dot(facet,eye),0.,1.);
          mediump vec3 ray = refract(-eye,facet,1./1.31);
          ray -= iceSlant.xyz*(ray.y*iceSlant.w);
          vec3 inner = planes+vec3(cleavageM(ray)*(.61+.72*basin));
          vec3 bandH = abs(fract(inner)-.5);
          mediump vec3 band = bandH;
          vec3 depthPoint = p+vec3(ray)*(1.17+basin);
          mediump float pocket = noiseAt(vec2(depthPoint.x+.48*depthPoint.z,depthPoint.y-.31*depthPoint.z)*.69+basin);
          mediump float thickness = .59+1.93*(1.-basin)+1.12*fz+.75*band.y+.57*chip;
          mediump vec3 transmission = exp(-thickness*vec3(2.8,.94,.39));
          mediump float stratum = smoothstep(.12,.39,band.z+.14*(flake-.5));
          mediump float light = dot(facet,sun);
          mediump float scatter = smoothstep(-.63,.79,light)*openSky;
          mediump float rift = smoothstep(.05,.33,band.x)*(.42+.58*pocket);
          blue = vec3(.003,.017,.059)+transmission*vec3(.07,.72,.98)*(.3+.7*rift);
          blue += vec3(.013,.164,.21)*(.18+stratum)*(.18+.82*scatter);
          blue += vec3(.025,.179,.22)*rift+vec3(.13,.28,.39)*firn*(.35+.65*scatter);
          blue *= (.59+.41*stratum)*(.68+.58*scatter+.28*pocket);
          float lamina = inner.z*3.24-.47*inner.x+.31*pocket;
          float lamF = abs(fract(lamina)-.5);
          mediump vec3 layers = vec3(lamF,band.yz);
          mediump vec3 innerSeam = seam(layers,.029+1.26*vec3(3.24*width.z+.47*width.x,width.yz));
          mediump float threads = innerSeam.z*rift*(.24+.68*pocket)+.38*innerSeam.y*stratum;
          blue += vec3(.078,.48,.69)*(threads+.48*innerSeam.x*firn)*(.31+.69*scatter);
          if (moraineW>0.) {
            mediump float sunward = max(0.,dot(n,sun))*openSky;
            mediump vec3 rock = (vec3(.023,.042,.081)+vec3(.32,.23,.17)*sunward)*moraineScale;
            blue = mix(blue,rock,moraineW);
          }
          mediump vec3 reflected = reflect(-eye,facet);
          mediump float sky = smoothstep(-.14,.23,reflected.y);
          mediump float facing = max(0.,dot(reflected,sun));
          mediump float peach = (1.-smoothstep(.07,.47,abs(reflected.y-.21)))*smoothstep(.04,.86,facing);
          mediump vec3 horizon = mix(vec3(.075,.139,.274),vec3(.56,.76,1.13),sky);
          horizon += vec3(1.17,.51,.24)*peach*openSky;
          mediump float fresnel = edge*edge;
          blue = mix(blue,horizon,(.039+.82*fresnel*fresnel)*(.48+.52*openSky));
          mediump float fissure = seams.x*split+seams.y*(1.-split)+.48*seams.z*firn;
          mediump float fracture = fissure*smoothstep(.33,.81,.61*chip+.58*flake+.25*lip);
          blue += vec3(.42,.74,.89)*fracture*(.22+.78*scatter);
          mediump float glint = smoothstep(.87,.997,facing);
          mediump float crystal = max(seams.x*seams.y,seams.z*max(seams.x,seams.y));
          blue += vec3(2.07,1.49,1.04)*openSky*(glint*glint*(.26+.74*chip)
            +crystal*smoothstep(.08,.72,light)*(.34+1.48*peach+.49*facing)*(.21+1.42*chip));
          mediump float lens = smoothstep(.37,.88,.53*band.x+.52*basin+.52*pocket);
          mediump float pool = lens*(1.-.8*firn)*(.19+.81*scatter);
          blue += vec3(.009,.33,.29)*pool*(.39+innerSeam.x+.43*stratum);
          mediump float rime = smoothstep(.37,.9,.49*seams.z+.51*firn+.38*flake);
          blue += vec3(.42,.68,.82)*rime*(.27+.73*pocket)*(.24+.76*scatter);
          blue *= 1.-.46*toe;
          mediump float clearIce = (1.-snow)*(1.-firn)*(1.-fresnel)*(1.-toe);
          alpha = 1.-.096*clearIce;
        }
        mediump vec3 rgb = blue;
        if (snow>0.) {
          n = facingNormal(n);
          mediump float sunward = max(0.,dot(n,sun))*openSky;
          mediump float height = smoothstep(.3,23.,py);
          mediump float warm = smoothstep(.22,.86,sunward+.12*(basin-.5))*(.44+.56*smoothstep(.25,2.8,py));
          mediump vec3 powder = mix(vec3(.23,.374,.603),vec3(.18,.263,.455),height)*(.6+.4*max(n.y,0.));
          powder += mix(vec3(.77,.49,.31),vec3(1.02,.58,.32),height)*warm;
          powder /= 1.+.58*max(0.,powder.r-.7);
          powder *= .84+.21*wind+.097*flake;
          powder += vec3(1.79,1.24,.69)*smoothstep(.73,.96,wind)*warm*firn;
          rgb = mix(blue,powder,snow);
        }
        mediump float mFocus = focus;
        mediump vec3 mTint = tint;
        rgb = rgb*(.64+.36*openSky)*(.71+.29*smoothstep(.04,.85,py));
        mediump float surfaceLayer = smoothstep(.0,.065,fx);
        rgb *= .58+.42*surfaceLayer;
        mediump float depth = 1.-smoothstep(-17.,7.,pz);
        rgb = mix(rgb,vec3(.116,.196,.321),.12*depth);
        if (finish>.5) {
          if (finish == 1.) rgb = mix(rgb,floor(rgb*9.+.5)/9.,.38);
          else if (finish == 2.) {
            float fold = p.y+.25*p.z+.29*p.x+.78*basin+.21*flake;
            rgb += mTint*(.34*contour(fold*.8)+.59*contour(p.x*.33));
          } else if (finish == 3.) rgb = .43*rgb+mTint*(.24+.46*contour(p.y*1.3)+.22*contour(p.x*.5));
        }
        mediump float crestBand = 1.-smoothstep(.008,.24,fx);
        mediump float vein = crestBand*crestBand*(.36+.64*openSky);
        rgb *= mix(.58,1.,mFocus);
        rgb = mix(rgb, mTint*(.14+.63*rgb.b)+rgb*.42, .18+.36*crestBand);
        rgb += mTint*vein*mix(.22,.47,mFocus);
        if (field.y > .5) rgb = mix(rgb,vec3(.37,.15,.04),.19);
        if (excess > 0.) {
          float pulseH = .82+.18*sin(seconds*3.);
          mediump float pulse = pulseH;
          rgb += vec3(.65,.025,.014)*pulse;
        }
        alpha *= smoothstep(0.,.104,py);
        gl_FragColor = vec4(rgb,alpha);
        }
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
};
