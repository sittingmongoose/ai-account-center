import * as THREE from 'three';

const vertex = `
  varying vec2 point;
  void main() {
    point = position.xy * 0.5 + 0.5;
    gl_Position = vec4(position.xy, 0., 1.);
  }
`;

const prefilter = `
  varying vec2 point;
  uniform sampler2D image, depths;
  uniform vec2 texel, divide;
  uniform mat4 topWorld, bottomWorld;
  uniform float softness, radius;
  vec3 positionAt(vec2 p) {
    vec4 q = vec4(p, texture2D(depths, p).x, 1.0);
    vec4 world = p.y < divide.x ? bottomWorld * q : topWorld * q;
    return world.xyz / world.w;
  }
  float horizon(vec3 world, vec3 n, vec2 offset) {
    vec3 delta = positionAt(point + texel * offset) - world;
    float d = dot(delta,delta);
    return max(0.,dot(delta,n) * inversesqrt(d + 0.006) - 0.13) * max(0.,1.0 - d * radius);
  }
  void main() {
    vec3 world = positionAt(point);
    vec3 normal = cross(dFdx(world),dFdy(world));
    vec2 stepSize = texel * 0.73;
    vec4 hdr = texture2D(image, point + stepSize)
      + texture2D(image, point - stepSize)
      + texture2D(image, point + stepSize * vec2(-1.,1.))
      + texture2D(image, point + stepSize * vec2(1.,-1.));
    vec3 rgb = max(hdr.rgb * 0.25,vec3(0.0));
    float shade = 0.;
    if (hdr.a > 2.99 && softness > 0.0 && dot(normal,normal) > 1e-10) {
      normal = normalize(normal);
      vec2 a = vec2(2.57, 1.25) * softness;
      vec2 b = vec2(-2.1, 4.3) * softness;
      vec2 c = vec2(6.4,-3.4) * softness;
      shade = horizon(world, normal, a) + horizon(world, normal, -a)
        + horizon(world, normal, b) + horizon(world, normal, -b)
        + horizon(world, normal, c) + horizon(world, normal, -c);
    }
    float peak = max(rgb.r, max(rgb.g, rgb.b));
    vec3 bloom = min(rgb, vec3(8.0)) * smoothstep(0.45,1.7,peak) * (0.4 + 0.6 * smoothstep(0.17,0.89, dot(rgb,vec3(0.24,0.68,0.08))));
    gl_FragColor = vec4(bloom, 1.0 - min(0.56, shade * 0.17));
  }
`;

const diffusion = `
  varying vec2 point;
  uniform sampler2D image;
  uniform vec2 texel;
  void main() {
    vec4 glow = texture2D(image,point) * 4.;
    glow += texture2D(image,point + texel);
    glow += texture2D(image,point - texel);
    glow += texture2D(image,point + vec2(texel.x,-texel.y));
    glow += texture2D(image,point + vec2(-texel.x,texel.y));
    gl_FragColor = glow * 0.125;
  }
`;

const film = `
  varying vec2 point;
  uniform vec2 divide;
  uniform sampler2D image, micro, localLight, airLight;
  uniform float intensity, contrast, limit, maximumCode, cinematic, reconstruction;
  uniform vec2 texel;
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
    return core+detail*reconstruction;
  }
  vec3 expose(vec3 x, float direct) {
    vec3 ink = max(vec3(0.),x - min(x, vec3(0.031)) * 0.31);
    float peak = max(ink.x,max(ink.y,ink.z));
    if (cinematic>0. && peak>0.) {
      float tone = peak*(.72+.425*smoothstep(.015,.49,peak));
      ink = pow(max(vec3(0.),ink/peak),vec3(1.+cinematic*.219))*tone;
      peak = tone;
    }
    float rolloff = max(0.0, peak - 0.72);
    float bright = 0.72 + rolloff / (1.0 + rolloff * 3.58);
    float headroom = max(0.,limit - 1.);
    float h = max(0.,direct - 1.06);
    float extra = headroom * h * h / (h * h + (1.4 + headroom) * (1. + h));
    float highlight = min(peak, bright + extra);
    vec3 mapped = ink * (highlight / max(0.0001,peak));
    return mix(mapped,vec3(highlight),rolloff / (rolloff + 4.2 + cinematic*14.8 + headroom*2.5));
  }
  void main() {
    if (point.y >= divide.x && point.y < divide.y) {
      gl_FragColor = vec4(0.);
      return;
    }
    vec4 src = reconstruction>0. ? restoreDetail(point) : texture2D(image,point);
    vec4 fine = texture2D(micro,point);
    vec4 middle = texture2D(localLight,point);
    vec3 broad = texture2D(airLight,point).rgb;
    vec3 glare = (fine.rgb * 0.17 + middle.rgb * 0.36 + broad * 0.71) * intensity;
    vec3 direct = max(vec3(0.),src.rgb) * mix(1.,fine.a * 0.80 + middle.a * 0.20,contrast);
    vec3 rgb = direct + glare;
    float alpha = clamp(src.a + max(glare.r,max(glare.g,glare.b)) * 1.3,0.,1.);
    float weight = max(rgb.r,max(rgb.g,rgb.b));
    alpha = max(alpha,sqrt(clamp(weight, 0.0, 1.0)) * 0.83);
    if (limit > 0.) alpha = floor(alpha * 255. + .5) / 255.;
    vec3 mapped = expose(rgb / max(0.0001,alpha),max(direct.r,max(direct.g,direct.b)));
    if (limit > 0.) mapped /= 1. + mapped;
    gl_FragColor = vec4(mapped,alpha);
    #include <colorspace_fragment>
    gl_FragColor.rgb *= alpha;
    if (limit > 0.) gl_FragColor.rgb = min(gl_FragColor.rgb,vec3(floor(maximumCode * alpha) / 255.));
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

export function supportsHdr(renderer) {
  return renderer.extensions.has('EXT_color_buffer_float') || renderer.extensions.has('EXT_color_buffer_half_float');
}

export function optics(renderer) {
  if (!supportsHdr(renderer)) return null;
  const hdr = { type: THREE.HalfFloatType, depthBuffer: false };
  const depths = new THREE.DepthTexture(1, 1);
  const negative = new THREE.WebGLRenderTarget(1, 1, { ...hdr, depthBuffer: true, depthTexture: depths });
  const micro = new THREE.WebGLRenderTarget(1, 1, hdr);
  const local = new THREE.WebGLRenderTarget(1, 1, hdr);
  const air = new THREE.WebGLRenderTarget(1, 1, hdr);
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
  const first = pass(prefilter, { image: negative.texture, depths, texel, topWorld, bottomWorld, divide, softness: 1, radius: 1 });
  const spread = pass(diffusion, { image: null, texel: new THREE.Vector2() });
  const final = pass(film, { image: negative.texture, micro: micro.texture, localLight: local.texture,
    airLight: air.texture, divide, texel, reconstruction: 0, cinematic: 0, intensity: 1, contrast: 1, limit: 0, maximumCode: 255 });
  function render(target, material) {
    quad.material = material;
    renderer.setRenderTarget(target);
    renderer.render(scene, camera);
  }
  function blur(input, output, step) {
    spread.uniforms.image.value = input.texture;
    spread.uniforms.texel.value.set(step / input.width, step / input.height);
    render(output, spread);
  }
  let division = 2, outputWidth, outputHeight;
  return {
    begin(width, height, ratio, presentWidth = width, presentHeight = height) {
      outputWidth = presentWidth;
      outputHeight = presentHeight;
      final.uniforms.reconstruction.value = outputWidth > width || outputHeight > height ? .92 : 0;
      division = ratio > 1.8 ? 3 : 2;
      negative.setSize(width,height);
      texel.set(1 / width, 1 / height);
      micro.setSize(Math.ceil(width / division),Math.ceil(height / division));
      local.setSize(Math.ceil(width / (division * 2)),Math.ceil(height / (division * 2)));
      air.setSize(Math.ceil(width / (division * 6)),Math.ceil(height / (division * 6)));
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
    present(passes, scale, brightness, quality, limit = 0, cinematic = false) {
      const [upper, lower] = passes;
      const rows = negative.height;
      worldLookup(topWorld, upper, rows);
      worldLookup(bottomWorld, lower || upper, rows);
      divide.set((lower?.height || 0) / rows,upper.y / rows);
      first.uniforms.softness.value = quality >= 0.88 ? division * 0.76 : 0;
      first.uniforms.radius.value = 1 / (scale * scale * 42.25);
      final.uniforms.cinematic.value = Number(cinematic);
      final.uniforms.intensity.value = brightness * (cinematic ? .68 : 1);
      final.uniforms.contrast.value = quality >= 0.88 ? 1 : 0;
      final.uniforms.limit.value = limit;
      if (limit > 0) final.uniforms.maximumCode.value = 255 * (1.055 * (limit / (1 + limit)) ** (1 / 2.4) - .055);
      renderer.setScissorTest(false);
      render(micro, first);
      blur(micro, local, 1.43);
      blur(local, air, 2.35);
      renderer.setViewport(0,0,outputWidth,outputHeight);
      render(null, final);
    },
    standardRange() {
      final.uniforms.limit.value = 0;
      render(null, final);
    },
    dispose() {
      for (const resource of [first, spread, final, geometry, negative, micro, local, air]) resource.dispose();
    },
  };
}
