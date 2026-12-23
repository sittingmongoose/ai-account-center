import * as THREE from 'three';

const noop = () => {};

function halo(pulse, geometry) {
  const shader = new THREE.ShaderMaterial({
    uniforms: {
      seconds: { value: 0 }, lock: { value: 0 }, tap: { value: +pulse },
      light: { value: 0 }, grip: { value: 0 },
    },
    vertexShader: `
      varying vec2 point;
      void main() {
        point = uv * 2.0 - 1.0;
        gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
      }
    `,
    fragmentShader: `
      varying vec2 point;
      uniform float seconds, lock, tap, light, grip;
      const float pi = 3.14159265;
      float band(float r, float center, float w, float aa) {
        return 1.0 - smoothstep(w, w + aa, abs(r - center));
      }
      void main() {
        float r = length(point);
        float t = seconds;
        float a = atan(point.y,point.x);
        float aa = min(0.14, max(0.003, fwidth(r)));
        float streak = pow(0.5 + 0.5 * cos(a * 4.0 + 0.7854), 60.0);
        float ticks = step(0.46, cos(a * 24.0 - t * 1.5));
        vec3 mint = mix(vec3(0.22, 0.95, 1.0), vec3(0.0,0.27,0.61), light);
        vec3 gold = mix(vec3(1.0, 0.64, 0.14), vec3(0.89,0.23,0.03), light);
        float bezel = band(r, 0.66, 0.018, aa) * smoothstep(-0.4,-0.22,cos(a*3.0 - t));
        float inner = band(r, 0.44, 0.013, aa) * (0.78 + 0.2 * sin(a + t));
        float dust = band(r, 0.80, 0.038, aa) * ticks * 0.74;
        float focus = max(0.0, 1.0 - smoothstep(0.04, 0.115 + aa, r));
        float alpha = bezel + inner + dust + focus + 0.26 * exp(-r * 3.1);
        vec3 color = mix(mint, gold, max(lock,grip));
        if (tap > 0.5) {
          float spark = pow(max(0.0,cos(a*17.0 + sin(a*8.0)*2.0)), 16.0);
          float arc = smoothstep(0.23,0.71,r) * (1.0 - smoothstep(0.74,1.0,r));
          float charge = exp(-3.8 * t);
          alpha = (band(r,0.51 + t*0.24,0.012,aa) + 0.48*band(r,0.65,0.006,aa)
            + 0.48 * exp(-abs(r - 0.54 - t*0.23)*14.0) + 1.75 * spark * arc
            + 4.5 * (0.5 + streak) * charge * (1.0 - smoothstep(0.0,0.62,r))) * (1.0-t);
          color = mix(mix(gold,vec3(1.0),charge),mint,0.75 * smoothstep(0.2,0.75,r));
        }
        gl_FragColor = vec4(color, min(1.0, alpha));
        #include <colorspace_fragment>
      }
    `,
    transparent: true, depthTest: false, depthWrite: false, toneMapped: false,
  });
  const mesh = new THREE.Mesh(geometry, shader);
  mesh.visible = false;
  mesh.frustumCulled = true;
  mesh.renderOrder = 1000;
  mesh.raycast = noop;
  return mesh;
}

export function beacon(scene) {
  const geometry = new THREE.PlaneGeometry(1, 1);
  geometry.boundingBox = new THREE.Box3(new THREE.Vector3(-.5, -.5, 0), new THREE.Vector3(.5, .5, 0));
  geometry.boundingSphere = new THREE.Sphere(new THREE.Vector3(0, 0, 0), Math.SQRT1_2);
  const reticle = halo(false, geometry);
  const impact = halo(true, geometry);
  scene.add(reticle, impact);
  const center = new THREE.Vector3();
  function locate(mesh, projection, size, scale, eye, lock, grip, dark, inset, coord, radius, time, fixed) {
    if (!coord) {
      if (mesh.visible) mesh.visible = false;
      return;
    }
    let position = fixed;
    if (!position) {
      center.set(0, 22 * scale, (26 - inset) * scale);
      position = projection.cursor(coord.x * size.width, coord.y * size.height, center);
      if (!position) {
        if (mesh.visible) mesh.visible = false;
        return;
      }
    }
    mesh.position.copy(position);
    mesh.lookAt(eye);
    mesh.scale.setScalar(radius * scale);
    mesh.visible = true;
    const { uniforms } = mesh.material;
    uniforms.lock.value = lock;
    uniforms.grip.value = grip;
    uniforms.seconds.value = time;
    uniforms.light.value = dark;
    mesh.updateMatrixWorld(true);
  }
  return function update(projection, size, scale, eye, state, clock, hover, dark, inset = 0) {
    const pointer = state?.pointer;
    const flash = state?.flash;
    if (!pointer && !flash) {
      if (reticle.visible) reticle.visible = false;
      if (impact.visible) impact.visible = false;
      return;
    }
    const lock = +!!hover;
    const grip = +!!state?.grabbing;
    const light = +!dark;
    locate(reticle, projection, size, scale, eye, lock, grip, light, inset, pointer, grip ? 4.6 : hover ? 5.1 : 6.2, clock, hover?.point);
    locate(impact, projection, size, scale, eye, lock, grip, light, inset, flash, flash && 2.6 + (1 - (1 - flash.progress) ** 3) * 20.4, flash?.progress, flash?.hit?.point);
  };
}
