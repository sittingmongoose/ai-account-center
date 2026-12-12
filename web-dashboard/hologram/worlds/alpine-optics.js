import * as THREE from 'three';

export const ridgeRise = `
  uniform float growth;
  float elevationAt(float x) {
    return smoothstep(0.,.38,growth-.59*max(0.,(x+35.)/70.));
  }
`;

export function rockAndIce(kit, ink, limit, focus, growth, depth) {
  return new THREE.ShaderMaterial({
    transparent: true, depthWrite: true, shadowSide: THREE.DoubleSide,
    uniforms: {
      focus, growth, depth: { value: depth }, seconds: kit.phase.time, limit: { value: limit },
      granite: { value:kit.textures?.acquire?.('strata') ?? null },
      graniteRelief: { value:kit.textures?.acquire?.('strata-relief') ?? null },
      tint: { value: new THREE.Color(ink) },
      finish: { value: ['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style) },
    },
    vertexShader: `
      ${ridgeRise}
      attribute vec3 geology;
      uniform float depth;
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
        view = -eye.xyz * mat3(modelViewMatrix);
        gl_Position = projectionMatrix*eye;
      }
    `,
    fragmentShader: `
      uniform float seconds, finish, focus;
      uniform vec3 tint;
      uniform sampler2D granite, graniteRelief;
      varying vec3 p, field, slope, view;
      varying float excess;
      float hash(vec2 v) {
        vec3 q = fract(v.xyx * vec3(.1031,.103,.0973));
        q += dot(q,q.yzx+33.33);
        return fract((q.x+q.y)*q.z);
      }
      float noiseAt(vec2 v) {
        vec2 i = floor(v), f = fract(v);
        f = f*f*(3.-2.*f);
        return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),
                   mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),f.x),f.y);
      }
      float contour(float x) {
        float w = max(.001,fwidth(x));
        return (1.-smoothstep(.02,.02+w,abs(fract(x+.5)-.5)))*(1.-smoothstep(.15,.5,w));
      }
      float sediment(vec3 q, float offset) {
        vec2 layer = vec2(q.x+.53*q.z,q.y+.18*q.x-.23*q.z);
        layer.y += offset+.54*noiseAt(layer*.65)+.17*noiseAt(layer*1.82);
        float cloudy = noiseAt(layer*vec2(.63,1.52));
        float lens = noiseAt(layer*vec2(1.43,6.1)+.31*cloudy);
        return .75*cloudy+.25*lens;
      }
      void main() {
        vec3 face = normalize(cross(dFdx(p),dFdy(p)));
        vec3 eye = normalize(view);
        float sunrise = .5-.5*cos(seconds*.056);
        vec3 sun = normalize(vec3(-.85,.36+.05*sunrise,.33+.06*sunrise));
        vec2 uv = vec2(p.x+.58*p.z-.12*p.y,p.y-.63*p.z);
        vec2 talus = vec2(p.x-.47*p.z,p.y+.29*p.x+.53*p.z);
        float basin = noiseAt(uv*.21);
        float flake = noiseAt(talus*.72+.57*basin);
        float chip = noiseAt(uv*vec2(2.32,1.24)+.83*flake);
        vec3 base = normalize(mix(face,slope,.55+.26*basin)+.0001);
        vec3 grain = p*.124+vec3(.014*basin,.017*flake,.021*chip);
        vec3 weight = base*base;
        weight *= weight;
        weight /= max(.0001,weight.x+weight.y+weight.z);
        vec3 edgeX = texture2D(graniteRelief,grain.zy).xyz*2.-1.;
        vec3 edgeZ = texture2D(graniteRelief,grain.xy).xyz*2.-1.;
        vec3 edgeY = texture2D(graniteRelief,grain.xz).xyz*2.-1.;
        vec3 bump = weight.x*vec3(0.,edgeX.yx)*step(-.5,edgeX.z)
          +weight.y*vec3(edgeY.x,0.,edgeY.y)*step(-.5,edgeY.z)
          +weight.z*vec3(edgeZ.xy,0.)*step(-.5,edgeZ.z);
        vec3 graniteRGB = texture2D(granite,grain.xz+.07*p.y).rgb;
        float fold = p.y+.25*p.z+.29*p.x+.78*basin+.21*flake;
        float cleave = noiseAt(vec2(.68*uv.x+.11*uv.y,.71*fold)+.41*flake);
        float lip = smoothstep(.6,.83,cleave)*smoothstep(.37,.82,chip+.16*flake);
        vec3 n = normalize(base+.48*bump+vec3(.099*(chip-.5),.14*lip,.071*(flake-.5)));
        float direct = dot(n,sun);
        float openSky = 1.-.88*field.z;
        float sunward = max(0.,direct)*openSky;
        float height = smoothstep(.3,23.,p.y);
        float edge = 1.-clamp(dot(n,eye),0.,1.);
        vec3 ray = refract(-eye,n,1./1.31);
        float nearBand = sediment(p+.24*ray,basin+.25*flake);
        float deepBand = sediment(p+ray*(1.26+.73*basin),1.43*basin);
        float firn = smoothstep(.56,.89,nearBand+.24*lip+.076*bump.y);
        float pocket = smoothstep(.32,.81,deepBand+.24*flake);
        float thickness = .71+2.67*(1.-basin)+.72*chip+1.23*field.z;
        vec3 transmission = exp(-thickness*vec3(2.8,.92,.41));
        vec3 blue = vec3(.005,.039,.103)+transmission*vec3(.083,.66,.92)*(.46+.54*pocket);
        blue += vec3(.019,.137,.206)*pocket*(.4+.6*openSky);
        blue += vec3(.16,.31,.39)*firn*(.42+.58*sunward);
        float scatter = smoothstep(-.72,.92,direct)*openSky;
        float strata = smoothstep(.29,.82,nearBand+.18*(basin-.5));
        float crevasse = smoothstep(.39,.96,field.z)*(.42+.58*strata);
        blue *= 1.-.33*crevasse;
        blue += vec3(.016,.108,.094)*strata*(1.-field.z);
        blue += vec3(.046,.17,.199)*scatter*(.34+.66*flake);
        blue += vec3(.29,.54,.72)*(edge*edge*.32+.36*lip);
        vec3 halfVector = normalize(eye+sun+.0001);
        float glint = pow(max(0.,dot(n,halfVector)),67.)*openSky;
        blue += vec3(1.76,1.28,.97)*glint*(.32+.68*chip);
        float toe = 1.-smoothstep(.09,1.19,p.y+.51*(basin-.5));
        float debris = (1.-smoothstep(.06,2.3,p.y))*(1.-smoothstep(.24,.71,n.y));
        float grit = dot(graniteRGB,vec3(.24,.62,.14));
        float moraine = smoothstep(.45,.74,.48*flake+.31*basin+.23*(1.-grit)+.22*lip);
        vec3 rock = (vec3(.048,.069,.12)+vec3(.41,.26,.14)*sunward)*clamp(.84+3.1*(grit-.6),.21,1.57);
        blue = mix(blue,rock,.83*debris*moraine);
        float cover = clamp(seconds/32.,0.,1.);
        float wind = noiseAt(p.xz*vec2(.77,1.37)+flake+.31*p.y);
        float drift = base.y+.33*(basin-.5)+.26*(wind-.5)+.16*cover+.11*toe+.14*firn;
        float cap = smoothstep(.42,.82,drift);
        float frost = smoothstep(.14,.76,.56*wind+.26*flake+.23*chip+.18*cover);
        float firnLine = smoothstep(.24,4.,p.y);
        float snow = cap*mix(.09+.56*frost,1.,firnLine);
        vec3 basal = vec3(.013,.063,.126)+vec3(.021,.168,.25)*pocket+.11*firn;
        basal += vec3(.076,.32,.34)*scatter*wind;
        blue = mix(basal,blue,.45+.55*firnLine);
        float warm = smoothstep(.22,.86,sunward+.12*(basin-.5))*(.44+.56*smoothstep(.25,2.8,p.y));
        vec3 powder = mix(vec3(.23,.374,.603),vec3(.18,.263,.455),height)*(.6+.4*max(n.y,0.));
        powder += mix(vec3(.77,.49,.31),vec3(1.02,.58,.32),height)*warm;
        powder /= 1.+.58*max(0.,powder.r-.7);
        powder *= .88+.16*wind+.073*flake;
        vec3 rgb = mix(blue,powder,snow)*(.64+.36*openSky)*(.71+.29*smoothstep(.04,.85,p.y));
        float surfaceLayer = smoothstep(.0,.065,field.x);
        rgb *= .58+.42*surfaceLayer;
        float depth = 1.-smoothstep(-17.,7.,p.z);
        rgb = mix(rgb,vec3(.116,.196,.321),.24*depth);
        float clearIce = (1.-snow)*(1.-firn)*(1.-edge*edge)*(1.-toe);
        float alpha = 1.-.096*clearIce;
        if (finish == 1.) rgb = mix(rgb,floor(rgb*9.+.5)/9.,.38);
        if (finish == 2.) rgb += tint*(.34*contour(fold*.8)+.59*contour(p.x*.33));
        if (finish == 3.) rgb = .43*rgb+tint*(.24+.46*contour(p.y*1.3)+.22*contour(p.x*.5));
        float crestBand = 1.-smoothstep(.008,.24,field.x);
        float vein = crestBand*crestBand*(.36+.64*openSky);
        rgb *= mix(.58,1.,focus);
        rgb = mix(rgb, tint*(.14+.63*rgb.b)+rgb*.42, .18+.36*crestBand);
        rgb += tint*vein*mix(.22,.47,focus);
        if (field.y > .5) rgb = mix(rgb,vec3(.37,.15,.04),.19);
        if (excess > 0.) rgb += vec3(.65,.025,.014)*(.82+.18*sin(seconds*3.));
        alpha *= smoothstep(0.,.23,p.y);
        if (field.y < -.5) {
          rgb = vec3(.035,.059,.087)+vec3(.09)*contour(uv.x+uv.y);
          alpha = 1.-smoothstep(.04,.48,field.x);
        }
        gl_FragColor = vec4(rgb,alpha);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
}
