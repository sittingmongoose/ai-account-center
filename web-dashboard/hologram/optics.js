import * as THREE from 'three';
import { encodeHighlights } from './highlight-codes.js';
import { paneContact, paneContactTaps, paneShadow, panePlane } from './pane-shadows.js';
import { clothing, dressed, measure, pattern, tracing } from './looks.js';

const vertex = `
  varying vec2 point;
  void main() {
    point = position.xy * 0.5 + 0.5;
    gl_Position = vec4(position.xy, 0., 1.);
  }
`;

const prefilter = `
#ifdef CONTACT_PAIRS
#define TAP_PAIRS CONTACT_PAIRS
#else
#define TAP_PAIRS 3
#endif
  varying vec2 point;
  uniform sampler2D image, depths;
  uniform vec2 texel, divide;
  uniform mat4 topWorld, bottomWorld;
  uniform float softness, radius, veiled;
#ifdef DRESSED
  uniform vec3 looks[2];
  ${clothing}
#endif
  vec3 positionAt(vec2 p) {
    float d = texture2D(depths, p).x;
    mat4 frame = p.y < divide.x ? bottomWorld : topWorld;
    vec3 world = frame[0].xyz * p.x + frame[1].xyz * p.y + frame[2].xyz * d + frame[3].xyz;
    return world / (frame[2].w * d + frame[3].w);
  }
#ifdef PANE_SHADOWS
  uniform sampler2DShadow shadowDepth;
  uniform mat4 shadowMatrix;
  uniform vec4 floorPlane, wallPlane, contactShape;
  uniform vec3 eye;
  uniform vec2 shadowBias;
  uniform float glassFall, shadowStrength;
  const vec2 contactTaps[4] = vec2[4](${paneContactTaps.map(([x, y]) => `vec2(${x.toFixed(2)}, ${y.toFixed(2)})`).join(', ')});
  vec3 shadowPoint(vec3 world, vec3 lift) {
    vec4 coord = shadowMatrix * vec4(world + lift, 1.);
    return coord.xyz / coord.w;
  }
  vec3 glassPoint(vec3 surface, vec4 plane) {
    vec3 ray = surface - eye;
    return eye - ray * (dot(plane.xyz, eye) + plane.w) / dot(plane.xyz, ray);
  }
  float occluded(vec3 texel, vec2 slope, float radius, float reach) {
    float open = 0.;
    for (int i = 0; i < 4; i++) {
      vec2 offset = contactTaps[i] * radius;
      open += texture(shadowDepth, vec3(texel.xy + offset, texel.z - reach + dot(slope, offset)));
    }
    return 1. - .25 * open;
  }
  float contact(vec3 p, vec3 a, vec3 b, vec3 toward, float fall) {
    if (p.x <= 0. || p.y <= 0. || p.x >= 1. || p.y >= 1. || p.z >= 1.) return 0.;
    vec3 n = cross(a, b);
    float facing = -n.z * inversesqrt(max(dot(n, n), 1e-30)) * (dot(n, toward) < 0. ? -1. : 1.);
    float lit = smoothstep(.05, .35, facing);
    if (lit <= 0.) return 0.;
    float det = a.x * b.y - a.y * b.x;
    vec2 slope = abs(det) > 1e-12 ? clamp(vec2(a.z * b.y - b.z * a.y, b.z * a.x - a.z * b.x) / det, -4., 4.) : vec2(0.);
    vec3 texel = vec3(p.xy, p.z + shadowBias.x);
    float hold = min(contactShape.x, fall);
    float touching = occluded(texel, slope, contactShape.z, 0.);
    float casting = fall > hold ? occluded(texel, slope, contactShape.w, hold) : 0.;
    if (touching + casting <= 0.) return 0.;
    float near = touching > 0. ? touching - occluded(texel, slope, contactShape.z, hold) : 0.;
    float far = casting > 0. ? casting - occluded(texel, slope, contactShape.w, fall) : 0.;
    return lit * clamp(near + .5 * far, 0., 1.);
  }
  float paneShadow(vec2 p) {
    vec4 plane = p.y < divide.x ? floorPlane : wallPlane;
    vec3 lift = plane.xyz * shadowBias.y;
    vec3 surface = positionAt(p);
    vec3 left = positionAt(p - vec2(texel.x, 0.)), right = positionAt(p + vec2(texel.x, 0.));
    vec3 below = positionAt(p - vec2(0., texel.y)), above = positionAt(p + vec2(0., texel.y));
    bool ahead = distance(right, surface) <= distance(surface, left), rising = distance(above, surface) <= distance(surface, below);
    vec3 s = shadowPoint(surface, lift);
    vec3 a = ahead ? shadowPoint(right, lift) - s : s - shadowPoint(left, lift);
    vec3 b = rising ? shadowPoint(above, lift) - s : s - shadowPoint(below, lift);
    float shade = contact(s, a, b, shadowPoint(mix(surface, eye, .5), lift) - s, contactShape.y);
    if (dot(plane.xyz, surface) + plane.w < 0.) {
      vec3 glass = glassPoint(surface, plane);
      vec3 g = shadowPoint(glass, lift);
      shade = max(shade, contact(g, shadowPoint(glassPoint(right, plane), lift) - g, shadowPoint(glassPoint(above, plane), lift) - g,
        shadowPoint(mix(glass, eye, .5), lift) - g, glassFall));
    }
    return shade;
  }
#endif
  float horizon(vec3 world, vec3 n, vec2 offset) {
    vec3 delta = positionAt(point + texel * offset) - world;
    float d = dot(delta,delta);
    return max(0.,dot(delta,n) * inversesqrt(d + 0.006) - 0.13) * max(0.,1.0 - d * radius);
  }
  void main() {
    vec2 stepSize = texel * 0.73;
    vec4 hdr = texture2D(image, point + stepSize)
      + texture2D(image, point - stepSize)
      + texture2D(image, point + stepSize * vec2(-1.,1.))
      + texture2D(image, point + stepSize * vec2(1.,-1.));
    vec3 rgb = max(hdr.rgb * 0.25,vec3(0.0));
#ifdef DRESSED
    float shade = 0., clear = touched(.25 * hdr.a);
#else
    float shade = 0., clear = 1. - veiled * smoothstep(1., 1.94, .25 * hdr.a);
#endif
    if (softness > 0.0) {
      vec3 world = positionAt(point);
      vec3 normal = cross(dFdx(world),dFdy(world));
#ifdef DRESSED
      bool solid = clear > 0.;
#else
      bool solid = hdr.a > 2.99 && clear > 0.;
#endif
      if (solid && dot(normal,normal) > 1e-10) {
        normal = normalize(normal);
        vec2 a = vec2(2.57, 1.25) * softness;
        vec2 b = vec2(-2.1, 4.3) * softness;
        vec2 c = vec2(6.4,-3.4) * softness;
        shade = horizon(world, normal, a) + horizon(world, normal, -a)
#if TAP_PAIRS > 1
          + horizon(world, normal, b) + horizon(world, normal, -b)
#endif
#if TAP_PAIRS > 2
          + horizon(world, normal, c) + horizon(world, normal, -c)
#endif
          ;
#if TAP_PAIRS < 3
        shade *= 3. / float(TAP_PAIRS);
#endif
      }
    }
    shade = clear * min(0.56, shade * 0.17);
    float peak = max(rgb.r, max(rgb.g, rgb.b));
    vec3 bloom = min(rgb, vec3(8.0)) * smoothstep(0.45,1.7,peak) * (0.4 + 0.6 * smoothstep(0.17,0.89, dot(rgb,vec3(0.24,0.68,0.08))));
#ifdef DRESSED
    bloom = dressGlow(looks[int(point.y < divide.x)], bloom);
#endif
#ifdef PANE_SHADOWS
    gl_FragColor = vec4(bloom, (1.0 - shade) * (1. - shadowStrength * paneShadow(point)));
#else
    gl_FragColor = vec4(bloom, 1.0 - shade);
#endif
  }
`;

const tent = 1, cubic = 2;

export const spline = `
  vec2 bell(vec2 d, float reach) {
    d = abs(d);
    vec2 skirt = max(reach - d, 0.);
    return reach < 2. ? skirt : mix(skirt * skirt * skirt / 6., 2. / 3. - d * d * (1. - .5 * d), step(d, vec2(1.)));
  }
  vec4 pair(vec2 p, vec2 breadth, float reach, float k) {
    vec2 first = floor(p - reach * breadth - .5) + 1.5 + 2. * k;
    vec2 a = bell((first - p) / breadth, reach), b = bell((first + 1. - p) / breadth, reach);
    return vec4(first + b / max(a + b, 1e-6), (a + b) / breadth);
  }
  vec4 blend(sampler2D image, vec2 texel, vec2 p, vec2 breadth, float reach) {
    vec4 taps[4];
    for (int k = 0; k < 4; k++) taps[k] = pair(p, breadth, reach, float(k));
    ivec2 pairs = ivec2(reach * breadth);
    vec4 glow = vec4(0.);
    for (int j = 0; j < pairs.y; j++) for (int i = 0; i < pairs.x; i++)
      glow += texture2D(image, vec2(taps[i].x, taps[j].y) * texel) * taps[i].z * taps[j].w;
    return glow;
  }
`;

const diffusion = `
  varying vec2 point;
  uniform sampler2D image;
  uniform vec2 texel, breadth;
  uniform float reach;
  ${spline}
  void main() {
    gl_FragColor = blend(image, texel, point / texel, breadth, reach);
  }
`;

const swell = `
  varying vec2 point;
  uniform sampler2D localLight, airLight;
  uniform vec2 texel;
  ${spline}
  void main() {
    vec4 middle = texture2D(localLight, point);
    vec4 broad = blend(airLight, texel, point / texel, vec2(1.), ${cubic.toFixed(1)});
    gl_FragColor = vec4(middle.rgb * .36 + broad.rgb * .71, middle.a);
  }
`;

const soften = `
  varying vec2 point;
  uniform sampler2D image, outgoing;
  uniform vec2 divide, oldDivide;
  uniform vec3 grid;
  uniform float dissolve, pixel, oldPixel;
  uniform bool captured;
  vec4 samplePane(sampler2D field, vec2 uv, vec2 bounds, float halfRow) {
    float row=clamp(mix(bounds.x,bounds.y,uv.y),bounds.x+halfRow,bounds.y-halfRow);
    return texture2D(field,vec2(uv.x,row));
  }
  void main() {
    bool floorPanel=point.y<grid.z;
    vec2 panel=floorPanel ? vec2(0.,grid.z) : vec2(grid.z,1.);
    vec2 now=floorPanel ? vec2(0.,divide.x) : vec2(divide.y,1.);
    vec2 old=floorPanel ? vec2(0.,oldDivide.x) : vec2(oldDivide.y,1.);
    float height=panel.y-panel.x;
    vec2 uv=vec2(point.x,(point.y-panel.x)/height);
    float start=.225*(1.-mix(now.x,now.y,uv.y))+.085*abs(uv.x-.5);
    float amount=dissolve>0. ? smoothstep(start,start+.53,1.-dissolve) : 1.;
    vec4 field=captured ? samplePane(outgoing,uv,old,oldPixel) : vec4(0.);
    vec4 sum=vec4(0.);
    for(int i=0;i<16;i++){
      vec2 d=(vec2(float(i&3),float(i>>2))-1.5)*.25;
      vec2 p=uv+vec2(d.x+.31*d.y,d.y-.31*d.x)*vec2(grid.x,grid.y/height);
      vec4 color=vec4(0.);
      if(amount>0.) color+=samplePane(image,p,now,pixel)*amount;
      if(amount<1.) color+=(captured ? field : samplePane(outgoing,p,old,oldPixel))*(1.-amount);
      sum+=clamp(color,vec4(0.),vec4(4.,4.,4.,1.));
    }
    gl_FragColor=sum*.0625;
  }
`;

const scatter = `
  varying vec2 point;
  uniform sampler2D image;
  uniform vec3 grid;
  void main(){
    vec2 d=grid.xy*1.43;
    vec2 pane=point.y<grid.z ? vec2(0.,grid.z) : vec2(grid.z,1.);
    float a=max(pane.x+grid.y*.5,point.y-d.y);
    float b=min(pane.y-grid.y*.5,point.y+d.y);
    gl_FragColor=texture2D(image,point)*.5+.125*(
      texture2D(image,vec2(point.x-d.x,a))+texture2D(image,vec2(point.x+d.x,a))
      +texture2D(image,vec2(point.x-d.x,b))+texture2D(image,vec2(point.x+d.x,b)));
  }
`;

const costume = `
  struct Pane { mat4 frame; mat3 facing; vec3 eye, look; float ground, recede, front, focal, stride; };
  uniform Pane panes[2];
  uniform sampler2D depths;
  float nearness(Pane pane, float depth);
  float nearAt(sampler2D depths, Pane pane, ivec2 pixel) { return nearness(pane,texelFetch(depths,pixel,0).x); }
  vec4 blended(sampler2D carved, vec2 uv) { return texture(carved,uv); }
  vec4 single(sampler2D carved, ivec2 pixel) { return texelFetch(carved,pixel,0); }
  ivec2 sizeOf(sampler2D carved) { return textureSize(carved,0); }
  ${tracing}
  ivec4 rimOf(int side) {
    ivec2 size = textureSize(depths,0);
    return side == 1 ? ivec4(0,0,size.x-1,int(divide.x/texel.y+.5)-1) : ivec4(0,int(divide.y/texel.y+.5),size-1);
  }
`;

const carving = `
  varying vec2 point;
  uniform vec2 divide, texel;
  ${costume}
  void main() {
    int side = int(point.y < divide.x);
    gl_FragColor = relief(depths,panes[side],point/texel,rimOf(side));
  }
`;

const drawing = `
  varying vec2 point;
  uniform vec2 divide, texel;
  uniform sampler2D carved;
  ${costume}
  void main() {
    int stride = int(panes[0].stride);
    ivec2 pixel = ivec2(gl_FragCoord.xy) * stride + stride - 1;
    vec2 place = gl_FragCoord.xy * panes[0].stride * texel;
    int side = int(place.y < divide.x);
    gl_FragColor = trace(depths,carved,panes[side],pixel,place,rimOf(side));
  }
`;

const film = `
  varying vec2 point;
  uniform vec2 divide;
  uniform sampler2D image, micro, bloomLight, haze;
  uniform float dissolve, defocus;
  uniform vec3 grid;
  uniform float intensity, contrast, limit, reconstruction;
  ${encodeHighlights}
  uniform vec2 texel;
#ifdef DRESSED
  uniform sampler2D traced;
  uniform vec2 cells;
  uniform vec3 looks[2];
  ${clothing}
#endif
  vec4 restoreDetail(vec2 p) {
    vec2 center=floor(p/texel-.5)+.5;
    vec2 f=clamp(p/texel-center,0.,1.);
    vec2 ff=f*f;
    vec2 left=-.5*f*(1.-f)*(1.-f);
    vec2 right=.5*ff*(f-1.);
    vec2 middle=1.-left-right;
    vec2 sub=(.5*f+2.*ff-1.5*ff*f)/middle;
    vec2 q=(center+sub)*texel;
    vec2 lo=(center-1.)*texel;
    vec2 hi=(center+2.)*texel;
    float y0=p.y<divide.x ? 0. : divide.y;
    float y1=p.y<divide.x ? divide.x : 1.;
    float halfRow=.5*texel.y;
    q.y=clamp(q.y,y0+halfRow,y1-halfRow);
    lo.y=max(lo.y,y0+halfRow);
    hi.y=min(hi.y,y1-halfRow);
    vec4 core=texture2D(image,q);
    vec4 west=texture2D(image,vec2(lo.x,q.y));
    vec4 east=texture2D(image,vec2(hi.x,q.y));
    vec4 south=texture2D(image,vec2(q.x,lo.y));
    vec4 north=texture2D(image,vec2(q.x,hi.y));
    vec4 dx=left.x*(west-core)+right.x*(east-core);
    vec4 dy=left.y*(south-core)+right.y*(north-core);
    vec4 room=min(core,abs(core-west)+abs(core-east)+abs(core-north)+abs(core-south));
    vec4 detail=clamp(dx+dy,-.48*room,.44*room);
#ifdef DRESSED
    detail.a=0.;
#endif
    return core+detail*reconstruction;
  }
  vec3 expose(vec3 x, float direct) {
    vec3 ink = max(vec3(0.),x - min(x, vec3(0.031)) * 0.31);
    float peak = max(ink.x,max(ink.y,ink.z));
    if (peak>0.) {
      float tone = peak*(.72+.425*smoothstep(.015,.49,peak));
      ink = pow(max(vec3(0.),ink/peak),vec3(1.219))*tone;
      peak = tone;
    }
    float rolloff = max(0.0, peak - 0.72);
    float bright = 0.72 + rolloff / (1.0 + rolloff * 3.58);
    float headroom = max(0.,limit - 1.);
    float h = max(0.,direct - 1.06);
    float extra = headroom * h * h / (h * h + (1.4 + headroom) * (1. + h));
    float highlight = min(peak, bright + extra);
    vec3 mapped = ink * (highlight / max(0.0001,peak));
    return mix(mapped,vec3(highlight),rolloff / (rolloff + 4.2 + 14.8 + headroom*2.5));
  }
  void main() {
    if (point.y >= divide.x && point.y < divide.y) {
      gl_FragColor = vec4(0.);
      return;
    }
    vec4 src = reconstruction>0. ? restoreDetail(point) : texture2D(image,point);
    vec4 fine = texture2D(micro,point);
    vec4 broad = texture2D(bloomLight,point);
    vec3 glare = (fine.rgb * 0.17 + broad.rgb) * intensity;
    float shade = mix(1.,fine.a * 0.80 + broad.a * 0.20,contrast);
    vec3 direct = max(vec3(0.),src.rgb) * shade;
#ifdef DRESSED
    int side = int(point.y < divide.x);
    vec2 held = side == 1 ? vec2(0.,divide.x) : vec2(divide.y,1.);
    vec4 drawn = texture2D(traced,cells*vec2(point.x,clamp(point.y,held.x+texel.y,held.y-texel.y)));
    direct = clothe(looks[side],direct,src.a,shade,smoothstep(.74,.95,broad.a),drawn);
    src.a = 1.;
#endif
    if (dissolve>0. || defocus>0.) {
      bool floorPanel=point.y<divide.x;
      vec2 panel=floorPanel ? vec2(0.,grid.z) : vec2(grid.z,1.);
      float v=floorPanel ? point.y/max(divide.x,.0001) : (point.y-divide.y)/max(1.-divide.y,.0001);
      float y=clamp(mix(panel.x,panel.y,v),panel.x+grid.y*.5,panel.y-grid.y*.5);
      vec4 veil=texture2D(haze,vec2(point.x,y));
#ifdef DRESSED
      veil=vec4(clothe(looks[side],veil.rgb,0.,1.,1.,vec4(0.)),1.);
#endif
      float row=1.-point.y;
      float level=dissolve>0. ? max(defocus,1.-smoothstep(.19+.24*row,.69+.31*row,1.-dissolve)) : defocus;
      direct=mix(direct,veil.rgb,level);
      glare*=1.-level;
      src.a=mix(clamp(src.a,0.,1.),veil.a,level);
    }
    vec3 rgb = direct + glare;
    float alpha = clamp(src.a + max(glare.r,max(glare.g,glare.b)) * 1.3,0.,1.);
    float weight = max(rgb.r,max(rgb.g,rgb.b));
    alpha = max(alpha,sqrt(clamp(weight, 0.0, 1.0)) * 0.83);
    if (limit > 0.) alpha = floor(alpha * 255. + .5) / 255.;
    vec3 ink = rgb / max(0.0001,alpha);
    float strongest = max(direct.r,max(direct.g,direct.b));
    vec3 mapped = expose(ink,strongest);
    if (limit > 0.) mapped /= 1. + mapped;
    gl_FragColor = vec4(mapped,alpha);
    #include <colorspace_fragment>
    if (limit > 0.) gl_FragColor.rgb = highlightCodes(mapped,gl_FragColor.rgb,alpha,limit);
    else gl_FragColor.rgb *= alpha;
  }
`;

export function worldLookup(out, pass, rows) {
  const { camera, y, height } = pass;
  out.set(
    2, 0, 0, -1,
    0, 2 * rows / height, 0, -1 - 2 * y / height,
    0, 0, 2, -1,
    0, 0, 0, 1,
  );
  return out.premultiply(camera.projectionMatrixInverse).premultiply(camera.matrixWorld);
}

export function contactPairs(quality, scaled = false) {
  if (quality >= 0.88) return 3;
  return scaled ? Math.max(1, Math.min(3, Math.round(3 * (quality / 0.88) ** 2))) : 0;
}

export function supportsHdr(renderer) {
  return renderer.extensions.has('EXT_color_buffer_float') || renderer.extensions.has('EXT_color_buffer_half_float');
}

export function optics(renderer) {
  if (!supportsHdr(renderer)) return null;
  const hdr = { type: THREE.HalfFloatType, depthBuffer: false };
  const exposure = () => new THREE.WebGLRenderTarget(1, 1, { ...hdr, depthBuffer: true, depthTexture: new THREE.DepthTexture(1,1) });
  let negative=exposure(), previous, departing=false;
  const micro = new THREE.WebGLRenderTarget(1, 1, hdr);
  const local = new THREE.WebGLRenderTarget(1, 1, hdr);
  const air = new THREE.WebGLRenderTarget(1, 1, hdr);
  const bloom = new THREE.WebGLRenderTarget(1, 1, hdr);
  const carved = new THREE.WebGLRenderTarget(1, 1, hdr);
  const traced = new THREE.WebGLRenderTarget(1, 1, { depthBuffer: false });
  const topWorld = new THREE.Matrix4();
  const bottomWorld = new THREE.Matrix4();
  const divide = new THREE.Vector2();
  const texel = new THREE.Vector2();
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.Float32BufferAttribute([-1,-1,0, 3,-1,0, -1,3,0],3));
  const camera = new THREE.OrthographicCamera(-1,1,1,-1,0,1);
  const scene = new THREE.Scene();
  const quad = new THREE.Mesh(geometry, null);
  quad.frustumCulled = false;
  scene.add(quad);
  function pass(fragmentShader, values) {
    return new THREE.ShaderMaterial({
      vertexShader: vertex, fragmentShader,
      uniforms: Object.fromEntries(Object.entries(values).map(([name, value]) => [name, { value }])),
      depthTest: false, depthWrite: false, blending: THREE.NoBlending,
    });
  }
  const floorPlane = new THREE.Vector4(), wallPlane = new THREE.Vector4(), panes = [pattern(), pattern()], looks = panes.map(pane => pane.look);
  const first = pass(prefilter, { image: negative.texture, depths: negative.depthTexture, texel, topWorld, bottomWorld, divide, softness: 1, radius: 1, veiled: 0,
    shadowDepth: null, shadowMatrix: new THREE.Matrix4(), shadowBias: new THREE.Vector2(), floorPlane, wallPlane, eye: new THREE.Vector3(),
    contactShape: new THREE.Vector4(), glassFall: 0, shadowStrength: paneShadow.strength, looks });
  const spread = pass(diffusion, { image: null, texel: new THREE.Vector2(), breadth: new THREE.Vector2(), reach: cubic });
  const gathered = pass(swell, { localLight: local.texture, airLight: air.texture, texel: new THREE.Vector2() });
  const grid = new THREE.Vector3();
  let frost = new THREE.WebGLRenderTarget(1,1,hdr);
  const haze = new THREE.WebGLRenderTarget(1,1,hdr);
  const blurField = pass(soften,{image:null, outgoing:null, captured:false, grid, divide, oldDivide:new THREE.Vector2(), oldPixel:0, pixel:0, dissolve:0});
  const scatterField = pass(scatter,{image:frost.texture, grid});
  const carver = pass(carving, { depths: negative.depthTexture, divide, texel, panes });
  const tracer = pass(drawing, { depths: negative.depthTexture, carved: carved.texture, divide, texel, panes });
  const final = pass(film, { image: negative.texture, micro: micro.texture, bloomLight: bloom.texture, traced: traced.texture,
    haze: haze.texture, grid, defocus:0, dissolve:0,
    divide, texel, reconstruction: 0, intensity: 1, contrast: 1, limit: 0, looks, cells: new THREE.Vector2() });
  function dress(wear, passes) {
    const worn = !!wear?.model && dressed(wear.look);
    for (const shown of [first, final]) {
      if (!!shown.defines.DRESSED === worn) continue;
      if (worn) shown.defines.DRESSED = 1;
      else delete shown.defines.DRESSED;
      shown.needsUpdate = true;
    }
    if (worn) for (const [i, pass] of passes.entries()) measure(panes[i], wear, pass, negative.height);
    return worn;
  }
  function render(target, material) {
    quad.material = material;
    renderer.setRenderTarget(target);
    renderer.render(scene, camera);
  }
  function blur(input, output, reach) {
    spread.uniforms.image.value = input.texture;
    spread.uniforms.texel.value.set(1 / input.width, 1 / input.height);
    spread.uniforms.breadth.value.set(Math.ceil(input.width / output.width), Math.ceil(input.height / output.height));
    spread.uniforms.reach.value = reach;
    render(output, spread);
  }
  let division = 2, outputWidth, outputHeight;
  return {
    begin(width, height, ratio, presentWidth = width, presentHeight = height, dissolve = 0, defocus = 0, retainField = false) {
      const parameters=blurField.uniforms;
      if (dissolve<=0 || presentWidth!==outputWidth || presentHeight!==outputHeight) {
        previous?.dispose();
        previous=undefined;
        parameters.captured.value=false;
      } else if (retainField && previous) {
        previous.dispose();
        previous=frost;
        parameters.oldDivide.value.set(grid.z,grid.z);
        parameters.oldPixel.value=.5/previous.height;
        parameters.captured.value=true;
        frost=new THREE.WebGLRenderTarget(1,1,hdr);
        scatterField.uniforms.image.value=frost.texture;
      } else if (departing) {
        parameters.captured.value=false;
        previous=negative;
        negative=exposure();
        first.uniforms.image.value=final.uniforms.image.value=negative.texture;
        first.uniforms.depths.value=carver.uniforms.depths.value=tracer.uniforms.depths.value=negative.depthTexture;
        parameters.oldDivide.value.copy(divide);
        parameters.oldPixel.value=.5/previous.height;
      }
      departing=dissolve<0;
      parameters.image.value=negative.texture;
      parameters.outgoing.value=(previous??negative).texture;
      final.uniforms.defocus.value=defocus;
      parameters.dissolve.value=previous ? dissolve : 0;
      outputWidth = presentWidth;
      outputHeight = presentHeight;
      final.uniforms.reconstruction.value = outputWidth > width || outputHeight > height ? .92 : 0;
      division = ratio > 1.8 ? 3 : 2;
      negative.setSize(width,height);
      texel.set(1 / width, 1 / height);
      micro.setSize(Math.ceil(width / division),Math.ceil(height / division));
      local.setSize(Math.ceil(width / (division * 2)),Math.ceil(height / (division * 2)));
      air.setSize(Math.ceil(width / (division * 6)),Math.ceil(height / (division * 6)));
      bloom.setSize(local.width,local.height);
      negative.viewport.set(0,0,width,height);
      negative.scissorTest = false;
      renderer.setRenderTarget(negative);
    },
    region({ x, y, width, height }) {
      negative.viewport.set(x,y,width,height);
      negative.scissor.copy(negative.viewport);
      negative.scissorTest = true;
      renderer.setRenderTarget(negative);
    },
    present(passes, scale, brightness, quality, limit = 0, wear = null, contact = false, shadow = null, veiled = false) {
      const [upper, lower] = passes;
      const rows = negative.height;
      worldLookup(topWorld, upper, rows);
      worldLookup(bottomWorld, lower || upper, rows);
      divide.set((lower?.height || 0) / rows,upper.y / rows);
      const field=blurField.uniforms;
      if (previous && !!lower !== (field.oldDivide.value.x>0)) {
        previous.dispose();
        previous=undefined;
        field.outgoing.value=negative.texture;
        field.captured.value=false;
        field.dissolve.value=0;
      }
      const pairs = contactPairs(quality, contact);
      const reduced = pairs > 0 && pairs < 3 ? pairs : undefined;
      const shaded = !!shadow?.map && !!lower;
      if (first.defines.CONTACT_PAIRS !== reduced || !!first.defines.PANE_SHADOWS !== shaded) {
        if (reduced) first.defines.CONTACT_PAIRS = reduced;
        else delete first.defines.CONTACT_PAIRS;
        if (shaded) first.defines.PANE_SHADOWS = 1;
        else delete first.defines.PANE_SHADOWS;
        first.needsUpdate = true;
      }
      if (shaded) {
        first.uniforms.shadowDepth.value = shadow.map.depthTexture;
        first.uniforms.shadowMatrix.value.copy(shadow.matrix);
        first.uniforms.shadowBias.value.set(shadow.bias, shadow.normalBias);
        const contact = paneContact(shadow);
        first.uniforms.contactShape.value.set(contact.hold, contact.fall, contact.sharp, contact.soft);
        first.uniforms.glassFall.value = contact.glass;
        panePlane(lower.camera, floorPlane);
        panePlane(upper.camera, wallPlane);
        first.uniforms.eye.value.setFromMatrixPosition(upper.camera.matrixWorld);
      }
      first.uniforms.softness.value = pairs ? division * 0.76 : 0;
      first.uniforms.radius.value = 1 / (scale * scale * 42.25);
      const worn = dress(wear, passes);
      first.uniforms.veiled.value = Number(veiled);
      final.uniforms.intensity.value = brightness * .68;
      final.uniforms.contrast.value = pairs || shaded ? 1 : 0;
      final.uniforms.limit.value = limit;
      renderer.setScissorTest(false);
      final.uniforms.dissolve.value=field.dissolve.value;
      if(field.dissolve.value || final.uniforms.defocus.value) {
        const w=Math.min(150,Math.ceil(outputWidth*.5));
        const span=n=>Math.max(1,Math.min(256,Math.round(n*w/negative.width)));
        const floor=lower ? span(lower.height) : 0;
        const h=floor+span(upper.height);
        field.pixel.value=.5/rows;
        grid.set(1/w,1/h,floor/h);
        frost.setSize(w,h);
        haze.setSize(w,h);
        render(frost,blurField);
        render(haze,scatterField);
      }
      if (worn) {
        carved.setSize(micro.width,micro.height);
        const [{ stride }] = panes, { width, height } = negative;
        traced.setSize(Math.floor(width / stride),Math.floor(height / stride));
        final.uniforms.cells.value.set(width / (stride * traced.width),height / (stride * traced.height));
        render(carved, carver);
        render(traced, tracer);
      }
      render(micro, first);
      blur(micro, local, cubic);
      blur(local, air, tent);
      gathered.uniforms.texel.value.set(1 / air.width, 1 / air.height);
      render(bloom, gathered);
      renderer.setViewport(0,0,outputWidth,outputHeight);
      render(null, final);
    },
    standardRange() {
      final.uniforms.limit.value = 0;
      render(null, final);
    },
    dispose() {
      previous?.dispose();
      for (const resource of [first, spread, gathered, carver, tracer, final, geometry, negative, micro, local, air, bloom, carved, traced, blurField, scatterField, frost, haze]) resource.dispose();
    },
  };
}
