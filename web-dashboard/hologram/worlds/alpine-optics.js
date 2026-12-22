import { accumulation } from './powder-wind.js';
import { writeLayerDepth } from './layered-depth.js';
export const noiseCorners = `
  float corner(vec3 q) {
    q += dot(q,q.yzx+33.33);
    return fract((q.x+q.y)*q.z);
  }
  vec3 seedAt(vec2 p) {
    return fract(p.xyx*vec3(.1031,.103,.0973));
  }
  float interpolateNoise(vec2 i,vec2 f) {
    vec3 a = seedAt(i), b = seedAt(i+1.);
    return mix(mix(corner(a),corner(vec3(b.x,a.y,b.z)),f.x),
               mix(corner(vec3(a.x,b.y,a.z)),corner(b),f.x),f.y);
  }
`;

export const grain = noiseCorners+`
  float hash(vec2 p) {
    return corner(seedAt(p));
  }
  float noiseAt(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    return interpolateNoise(i,f*f*(3.-2.*f));
  }
`;

export const projection = `
  mediump vec3 projectionWeights(mediump vec3 shading, mediump float fringe) {
    mediump vec3 weight = shading*shading;
    weight *= weight;
    weight = max(weight-fringe*(weight.x+weight.y+weight.z),0.);
    return weight/max(.0001,weight.x+weight.y+weight.z);
  }
`;

export const ridgeRise = `
  uniform float growth;
  float elevationAt(float x) {
    return smoothstep(0.,.38,growth-.59*max(0.,(x+35.)/70.));
  }
`;

export const ice = {
    onBeforeCompile: writeLayerDepth,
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
      uniform sampler2D granite, graniteRelief, caustic;
      varying vec3 p, field, slope, view;
      varying float excess;
      ${grain}
      ${projection}
      const mat3 crystalFrame = mat3(
        vec3(0.707106781,-0.27059805,0.653281482),
        vec3(0,0.923879533,0.382683432),
        vec3(-0.707106781,-0.27059805,0.653281482)
      );
      mediump float contour(float x) {
        float w = max(.001,fwidth(x));
        float f = abs(fract(x+.5)-.5);
        mediump float mw = w, mf = f;
        return (1.-smoothstep(.02,.02+mw,mf))*(1.-smoothstep(.15,.5,mw));
      }
      mediump float resolved(mediump float cyclesPerPixel) {
        return 1.-smoothstep(.25,.6,cyclesPerPixel);
      }
      mediump float lineResolved(mediump float texelsPerPixel,mediump float widthTexels) {
        return resolved(.5*texelsPerPixel/widthTexels);
      }
      mediump float softEdge(mediump float low,mediump float high,mediump float soft,mediump float value) {
        mediump float centre = .5*(low+high), reach = max(.5*(high-low),soft);
        return smoothstep(centre-reach,centre+reach,value);
      }
      mediump vec3 facingNormal(mediump vec3 axis) {
        mediump vec4 tilt = iceSlant;
        axis.y -= dot(axis,tilt.xyz)*tilt.w;
        return normalize(axis);
      }
      void crystalAt(vec3 at,vec3 atX,vec3 atY,vec3 sunk,vec3 shardShift,vec3 hairShift,mediump vec3 facing,mediump float hairGate,mediump float depthLod,out mediump vec4 shardHair,out mediump vec3 depths) {
        vec3 shard = at*.1+shardShift, hair = at*.34+hairShift, deep = sunk*.0715+vec3(.53,.19,.37);
        shardHair = vec4(0.);
        depths = vec3(0.);
        if (facing.x>0.) {
          shardHair.rgb += facing.x*textureGrad(caustic,shard.zy,.1*atX.zy,.1*atY.zy).rgb;
          if (hairGate>0.) shardHair.a += facing.x*textureGrad(caustic,hair.zy,.34*atX.zy,.34*atY.zy).b;
          depths += facing.x*textureLod(caustic,deep.zy,depthLod).rgb;
        }
        if (facing.z>0.) {
          shardHair.rgb += facing.z*textureGrad(caustic,shard.xy,.1*atX.xy,.1*atY.xy).rgb;
          if (hairGate>0.) shardHair.a += facing.z*textureGrad(caustic,hair.xy,.34*atX.xy,.34*atY.xy).b;
          depths += facing.z*textureLod(caustic,deep.xy,depthLod).rgb;
        }
        if (facing.y>0.) {
          shardHair.rgb += facing.y*textureGrad(caustic,shard.xz,.1*atX.xz,.1*atY.xz).rgb;
          if (hairGate>0.) shardHair.a += facing.y*textureGrad(caustic,hair.xz,.34*atX.xz,.34*atY.xz).b;
          depths += facing.y*textureLod(caustic,deep.xz,depthLod).rgb;
        }
      }
      mediump float bubbles(vec2 q,mediump float cellsPerPixel) {
        vec3 seed = seedAt(floor(q));
        if (corner(seed+.37)<.43) return 0.;
        vec2 centre = .22+.56*vec2(corner(seed),corner(seed.zxy));
        mediump float size = .08+.1*corner(seed.yzx);
        vec2 offsetH = (fract(q)-centre)*vec2(1.,.68);
        mediump vec2 offset = offsetH;
        return (1.-smoothstep(.42*size,size,length(offset)))*resolved(cellsPerPixel/(2.*size));
      }
      void main() {
        vec3 across = dFdx(p), along = dFdy(p);
        vec2 uv = vec2(p.x+.58*p.z-.12*p.y,p.y-.63*p.z);
        vec2 talus = vec2(p.x-.47*p.z,p.y+.29*p.x+.53*p.z);
        vec2 reach = max(fwidth(uv),fwidth(talus));
        mediump float footprint = max(reach.x,reach.y);
        mediump float coarse = resolved(.72*footprint);
        mediump float breeze = resolved(1.37*footprint);
        mediump float fine = resolved(2.32*footprint);
        mediump float basin = noiseAt(uv*.21);
        float flakeH = .5;
        if (coarse>0.) flakeH = mix(.5,noiseAt(talus*.72+.57*basin),coarse);
        mediump float flake = flakeH, chip = .5;
        if (fine>0.) chip = mix(.5,noiseAt(uv*vec2(2.32,1.24)+.83*flake),fine);
        vec3 crystalP = crystalFrame*p;
        vec3 grain = crystalP*.124+vec3(.014*basin,.017*flake,.021*chip);
        vec3 dgx = dFdx(grain), dgy = dFdy(grain);
        mediump float fx = field.x;
        if (field.y < -.5) {
          float x = p.x+.88*p.y-.05*p.z;
          mediump float mw = max(.001,abs(dot(across,vec3(1.,.88,-.05)))+abs(dot(along,vec3(1.,.88,-.05))));
          mediump float mf = abs(fract(x+.5)-.5);
          mediump float c = (1.-smoothstep(.02,.02+mw,mf))*(1.-smoothstep(.15,.5,mw));
          gl_FragColor = vec4(vec3(.035,.059,.087)+vec3(.09)*c,1.-smoothstep(.04,.48,fx));
        } else {
        float sunrise = .5-.5*cos(seconds*.056);
        vec3 sunH = normalize(vec3(-.85,.36+.05*sunrise,.33+.06*sunrise));
        mediump vec3 sun = sunH;
        mediump vec3 mSlope = normalize(slope);
        mediump vec3 base = mSlope;
        mediump vec3 crystalBase = crystalFrame*base;
        mediump vec3 weight = projectionWeights(crystalBase,.0625);
        mediump vec3 bump = vec3(0.);
        if (weight.x>0.) {
          mediump vec3 t = textureGrad(graniteRelief,grain.zy,dgx.zy,dgy.zy).xyz;
          mediump vec3 e = t*2.-1.;
          bump.yz += weight.x*e.yx*smoothstep(-.6,-.4,e.z);
        }
        if (weight.z>0.) {
          mediump vec3 t = textureGrad(graniteRelief,grain.xy,dgx.xy,dgy.xy).xyz;
          mediump vec3 e = t*2.-1.;
          bump.xy += weight.z*e.xy*smoothstep(-.6,-.4,e.z);
        }
        if (weight.y>0.) {
          mediump vec3 t = textureGrad(graniteRelief,grain.xz,dgx.xz,dgy.xz).xyz;
          mediump vec3 e = t*2.-1.;
          bump.xz += weight.y*e.xy*smoothstep(-.6,-.4,e.z);
        }
        bump = bump*crystalFrame;
        mediump float lip = smoothstep(.37,.82,chip+.16*flake);
        if (lip>0.) {
          float fold = p.y+.25*p.z+.29*p.x+.78*basin+.21*flake;
          mediump float cleave = noiseAt(vec2(.68*uv.x+.11*uv.y,.71*fold)+.41*flake);
          lip *= smoothstep(.6,.83,cleave)*fine;
        }
        mediump vec3 n = normalize(base+.48*bump+vec3(.099*(chip-.5),.14*lip,.071*(flake-.5)));
        mediump float py = p.y, pz = p.z, fz = clamp(field.z,0.,1.);
        mediump float openSky = 1.-.88*fz;
        mediump float toe = 1.-smoothstep(.09,1.19,py+.51*(basin-.5));
        float coverH = clamp(seconds/${accumulation}.,0.,1.);
        mediump float cover = coverH;
        mediump float firnLine = smoothstep(.24,4.,py);
        mediump float driftBase = base.y+.46*(basin-.5)+.23*cover+.18*toe+.13*lip;
        mediump vec3 eye = normalize(view + iceSlant.xyz*view.y);
        float sastrugiH = dot(p.xz,vec2(1.9,1.27))+3.4*flake+2.2*basin;
        mediump float carve = 0.;
        if (breeze>0.) carve = sin(sastrugiH)*breeze;
        mediump float firn = smoothstep(.54,.88,.59*flake+.35*chip+.31*lip+.08*carve);
        mediump float wind = 0., snow = 0., alpha = 1.;
        if (firnLine<1. || driftBase+.24*firn>.12) {
          wind = .5;
          if (breeze>0.) wind = mix(.5,noiseAt(p.xz*vec2(.77,1.37)+flake+.31*p.y),breeze);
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
          vec3 crystalDX = crystalFrame*across, crystalDY = crystalFrame*along;
          mediump vec3 causticWeight = projectionWeights(crystalBase,.25);
          mediump vec3 clearAxis = mix(n,mSlope,.41);
          mediump vec3 clear = facingNormal(clearAxis);
          mediump vec3 deepRay = refract(-eye,clear,1./1.31);
          deepRay -= iceSlant.xyz*(deepRay.y*iceSlant.w);
          mediump float open = smoothstep(.22,.62,basin+.42*(flake-.5)+.18*lip);
          mediump float texelSize = float(textureSize(caustic,0).x);
          mediump float span = sqrt(max(dot(across,across),dot(along,along)));
          mediump float texels = texelSize*span;
          mediump float hairFade = lineResolved(.34*texels,1.);
          mediump float shardSoft = .3*min(1.,.1*texels);
          mediump float sinking = 1.6+1.1*basin;
          mediump float reliefTexels = float(textureSize(graniteRelief,0).x)*sqrt(max(dot(dgx,dgx),dot(dgy,dgy)));
          mediump float depthLod = log2(max(1.,.143*texelSize*(span+.023*sinking*min(1.,reliefTexels))));
          mediump vec4 shardHair;
          mediump vec3 depths;
          crystalAt(crystalP,crystalDX,crystalDY,crystalP+crystalFrame*deepRay*sinking,vec3(.13*basin,.07*flake,.13*basin),vec3(.11*chip),causticWeight,fine*open*hairFade,depthLod,shardHair,depths);
          mediump vec3 shards = shardHair.rgb;
          mediump float crack = softEdge(mix(.5,.7,fine),mix(.78,.93,fine),shardSoft,shards.r)*open;
          mediump float lipEdge = softEdge(mix(.36,.46,fine),mix(.66,.82,fine),shardSoft,shards.r)*open;
          mediump float seal = smoothstep(.7,.94,shards.g)*(1.-.5*open);
          mediump vec3 polish = vec3(.12,.05,-.09)*(shards.g-shards.b)*(.4+.6*open);
          mediump vec3 facet = facingNormal(clearAxis+polish);
          mediump float edge = 1.-clamp(dot(facet,eye),0.,1.);
          mediump vec3 ray = refract(-eye,facet,1./1.31);
          ray -= iceSlant.xyz*(ray.y*iceSlant.w);
          vec2 sink = vec2(dot(ray,vec3(1.,-.12,.58)),dot(ray,vec3(0.,1.,-.63)));
          mediump float hairline = mix(.0075,smoothstep(.8,.96,shardHair.a),hairFade)
            *fine*open*(1.-crack);
          vec3 depthPoint = p+vec3(ray)*(1.17+basin);
          mediump float pocket = noiseAt(vec2(depthPoint.x+.48*depthPoint.z,depthPoint.y-.31*depthPoint.z)*.69+basin);
          float foliationH = dot(depthPoint,vec3(.09,.41,.05))+.37*basin;
          mediump float foliation = smoothstep(.18,.46,abs(fract(foliationH)-.5)+.12*(flake-.5));
          mediump float plane = smoothstep(mix(.4,.46,fine),mix(.7,.86,fine),max(depths.g,.85*depths.b));
          mediump float thickness = .59+1.93*(1.-basin)+1.12*fz+.62*foliation+.57*chip+.9*plane;
          mediump vec3 transmission = exp(-thickness*vec3(2.8,.94,.39));
          mediump float light = dot(facet,sun);
          mediump float scatter = smoothstep(-.63,.79,light)*openSky;
          mediump float glow = .42+.58*pocket;
          mediump float sheet = plane*glow;
          blue = vec3(.003,.017,.059)+transmission*vec3(.07,.72,.98)*(.3+.7*glow);
          blue += vec3(.013,.164,.21)*(.18+foliation)*(.18+.82*scatter);
          blue += vec3(.025,.179,.22)*glow+vec3(.13,.28,.39)*firn*(.35+.65*scatter);
          blue *= (.66+.34*foliation)*(.68+.58*scatter+.28*pocket);
          blue += vec3(.18,.56,.74)*sheet*(.34+.66*scatter);
          vec2 trail = (uv+sink*(.55+.45*basin))*vec2(2.9,4.6);
          mediump float bubble = bubbles(trail,4.6*footprint)*(.45+.55*foliation);
          blue += vec3(.5,.74,.84)*bubble*(.35+.65*scatter);
          blue += vec3(.29,.5,.6)*seal*(.25+.75*scatter);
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
          blue *= 1.-.3*(lipEdge-crack);
          blue += vec3(.1,.38,.52)*lipEdge*(.35+.65*scatter)*(.6+.4*shards.g);
          blue = mix(blue,vec3(.56,.84,.98)*(.42+.58*scatter),crack*(.2+.3*shards.b+.18*pocket));
          blue += vec3(.42,.74,.89)*.45*hairline*(.22+.78*scatter);
          mediump float glint = smoothstep(.87,.997,facing)*fine;
          mediump float crystal = crack*max(shards.g,shards.b)*.7+.4*hairline*sheet;
          blue += vec3(2.07,1.49,1.04)*openSky*(glint*glint*(.26+.74*chip)
            +crystal*smoothstep(.08,.72,light)*(.34+1.48*peach+.49*facing)*(.21+1.42*chip));
          mediump float lens = smoothstep(.37,.88,.53*depths.r+.52*basin+.52*pocket);
          mediump float pool = lens*(1.-.8*firn)*(.19+.81*scatter);
          blue += vec3(.009,.33,.29)*pool*(.39+.6*sheet+.43*foliation);
          mediump float rime = smoothstep(.37,.9,.49*seal+.51*firn+.38*flake);
          blue += vec3(.42,.68,.82)*rime*(.27+.73*pocket)*(.24+.76*scatter);
          blue *= 1.-.46*toe;
          mediump float clearIce = (1.-snow)*(1.-firn)*(1.-fresnel)*(1.-toe);
          alpha = 1.-.096*clearIce;
        }
        mediump vec3 rgb = blue;
        if (snow>0.) {
          mediump vec3 sastrugi = vec3(0.);
          if (breeze>0.) sastrugi = vec3(.83,0.,.56)*(.13*cos(sastrugiH)*breeze);
          n = facingNormal(n+sastrugi);
          mediump vec3 form = facingNormal(mSlope);
          mediump float lit = dot(n,sun);
          mediump float wrap = clamp((lit+.24)/1.24,0.,1.);
          mediump float sunward = wrap*wrap*(3.-2.*wrap)*openSky;
          mediump float height = smoothstep(.3,23.,py);
          mediump float hollow = (1.-smoothstep(.08,1.35,py))*(1.-smoothstep(.35,.9,form.y));
          mediump float cradle = (.56+.44*openSky)*(1.-.38*hollow);
          mediump float warm = smoothstep(.12,.82,sunward+.1*(basin-.5))*(.48+.52*smoothstep(.25,2.8,py));
          mediump float skylight = .52+.48*max(n.y,0.);
          mediump vec3 powder = mix(vec3(.25,.39,.62),vec3(.2,.29,.49),height)*skylight*cradle;
          powder += mix(vec3(.8,.53,.34),vec3(1.04,.62,.36),height)*warm;
          mediump float rim = 1.-clamp(dot(form,eye),0.,1.);
          powder += vec3(.2,.29,.42)*rim*rim*(.35+.65*openSky)*(1.-.6*warm);
          mediump vec3 mirror = reflect(-eye,n);
          mediump float sheen = smoothstep(.62,.95,dot(mirror,sun))*warm;
          powder += vec3(.33,.27,.2)*sheen*(.55+.45*breeze);
          powder /= 1.+.58*max(0.,powder.r-.7);
          powder *= .86+.18*wind+.082*flake;
          powder += vec3(1.79,1.24,.69)*smoothstep(.73,.96,wind)*warm*firn*breeze;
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
