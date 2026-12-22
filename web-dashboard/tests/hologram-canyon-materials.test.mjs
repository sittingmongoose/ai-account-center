import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { assembly } from '../hologram/stage.js';
import { exhibit } from './browser/optics/samples.js';
import { surfaceMap } from '../hologram/worlds/textures.js';

const maps = new Map();
const chart = exhibit('stack');
const kit = assembly(chart,chart.items[1].id,'cinematic',true,(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),{
  acquire(name) {
    if (!maps.has(name)) maps.set(name,surfaceMap(name));
    return maps.get(name);
  },
},true);
const sky = kit.sky.fragmentShader;
const rock = kit.root.getObjectByName('Navajo sandstone').material;
const ground = kit.root.getObjectByName('Painted dunes').material;
const cliffs = kit.root.getObjectByName('Painted cliffs').material;
test.after(()=>{
  kit.dispose();
  for (const map of maps.values()) map.dispose();
});

test('an opaque ridge stops deeper banks and the moving sky while a soft edge admits them',()=>{
  assert.match(sky,/bool openSky = true;[\s\S]+front = rangeAt\(true,[\s\S]+middle = rangeAt\(front\.a<1\.,[\s\S]+distant = rangeAt\(front\.a<1\. && middle\.a<1\.,/,'The rear banks run even when a nearer bank is opaque');
  assert.match(sky,/openSky = front\.a<1\. && middle\.a<1\. && distant\.a<1\.;[\s\S]+if \(openSky\) \{\s*float r = length\([\s\S]+float corona = exp\([\s\S]+float billow = airNoise/);
  assert.match(sky,/return vec4\(bank,smoothstep\(-aa,aa,depth\)\);/);
  assert.match(sky,/mix\(sky,distant\.rgb,distant\.a\)[\s\S]+mix\(sky,middle\.rgb,middle\.a\)[\s\S]+mix\(sky,front\.rgb,front\.a\)/);
  const blend = (a,b,t)=>a*(1-t)+b*t;
  const coverage = [0,.000001,.43,.999999,1];
  for (const a of coverage) for (const b of coverage) for (const c of coverage) {
    const old = blend(blend(blend(4.36,.84,c),1.57,b),.19,a);
    const background = a<1 && b<1 && c<1 ? 4.36 : 0;
    const far = a<1 && b<1 ? blend(background,.84,c) : 0;
    const middle = a<1 ? blend(far,1.57,b) : 0;
    assert.equal(blend(middle,.19,a),old);
  }
});

test('a discarded ridge height cannot change a neighboring silhouette derivative',()=>{
  assert.match(sky,/const float edgePad = maxAA\+maxAA\/widthScale\+\.001;/,'Off-range heights still fetch all four octaves');
  assert.match(sky,/if \(q\.y<=base\+rise\*maxHeight\+edgePad && \(visible \|\| q\.y>=base-edgePad\)\) \{[\s\S]+headland = airNoise[\s\S]+depth = ridge-q\.y;\s*\}\s*float aa = clamp\(widthScale\*fwidth\(depth\),\.001,maxAA\);\s*if \(visible && depth>-aa\)/);
  const scalar = key=>Number(sky.match(new RegExp('const float '+key+' = ([.0-9]+);'))[1]);
  const limit = scalar('maxAA'), scale = scalar('widthScale');
  const pad = limit+limit/scale+.001;
  assert.match(sky,/float mass = \.63\*headland\+\.31\*spur\+\.06\*tooth;/);
  assert.match(sky,/float ridge = base\+rise\*\(\.4\*mass\+\.29\*wall\+\.13\*tier\+\.13\*stack\+\.043\*tooth\+\.038\*fleck\);/);
  assert.ok(scalar('maxHeight')>=.4*(.63+.31+.06)+.29+.13+.13+.043+.038);
  const grain = kit.sky.uniforms.grain.value;
  assert.equal(grain.type,THREE.UnsignedByteType);
  assert.equal(grain.format,THREE.RedFormat);
  const width = (a,b,c)=>Math.max(.001,Math.min(limit,scale*(Math.abs(a-b)+Math.abs(a-c))));
  for (const sign of [-1,1]) for (let i=-100;i<=100;i++) {
    const a = limit*i/100;
    assert.equal(width(a,sign*pad,a),width(a,-1,a));
    assert.equal(width(a,a,sign*pad),width(a,a,-1));
  }
  assert.ok(width(-.008,-.012,-.008)<width(-.008,-1,-.008));
});

test('the flank and badlands keep the full noise support before pruning off-band work',()=>{
  assert.match(sky,/if \(q\.x>-.40 && q\.x<-.31\) \{\s*float flankNoise = airNoise/,'Flank noise runs outside both spires');
  assert.match(sky,/float shelf = airNoise\(flatQ\);\s*float cover = [^;]+;\s*if \(cover==0\.\) return bank;\s*float wash = airNoise/,'Hidden badlands still sample both erosion layers');
  for (const threshold of [0,1]) {
    for (const [x,radius] of [[-.365-.006*threshold,.025],[-.331-.003*threshold,.012]]) {
      assert.ok(x-radius>-.40 && x+radius<-.31);
    }
  }
});

test('both grain projections retain derivatives before selecting the exact nonzero weights',()=>{
  const code = rock.fragmentShader;
  assert.match(code,/return needed \? textureGrad\(grain,uv,dx,dy\)\.r : 0\.;/,'Even a zero-weight rock grain sample still runs');
  assert.match(code,/grainGrad\(uv,dFdx\(uv\),dFdy\(uv\),needed\)/);
  assert.match(code,/vec3 dx = dFdx\(uv\), dy = dFdy\(uv\);[\s\S]+grainGrad\(uv\.xy,dx\.xy,dy\.xy,blend<1\.\)[\s\S]+grainGrad\(uv\.zy,dx\.zy,dy\.zy,blend>0\.\)[\s\S]+return mix\(front,side,blend\);/);
  assert.match(code,/plane = grainWhen\(p\.xz\*1\.54\+\.36\*vein,capWeight>0\.\)/);
  assert.match(code,/lamina = grainWhen\(band\*vec2\(2\.1,15\.\),capWeight<1\.\)/);
  assert.match(code,/seam = noiseAt\(band\*vec2\(1\.,5\.9\)\)/);
});

test('flat dunes omit only the weightless ledge and pebble reshaping',()=>{
  const code = ground.fragmentShader;
  assert.match(code,/float strata = noiseAt\(apron[\s\S]+ledge = grainWhen\(apron\*\.054\+vec2\(\.25\*strata,\.94\*vein\),bluff!=0\. \|\| fence>0\.\)/,'Flat dunes pay for an unused ledge lookup');
  assert.match(code,/float density = smoothstep\(\.48,\.74,seed\);\s*if \(density==0\.\) return 0\.;\s*r \+=/);
  assert.match(code,/if \(bluff!=0\.\) \{\s*float rind = smoothstep/);
  assert.match(code,/return density\*\(rock\*/);
});

test('negative helper samples beside a sloping dune still contribute to its rind',()=>{
  const mask = ground.fragmentShader.match(/ledge = grainWhen\([^;]+,(bluff[^;]+)\);/);
  assert.ok(mask,'An unconditional ledge lookup has no contribution mask');
  assert.equal(mask[1],'bluff!=0. || fence>0.');
  const rind = ledge=>THREE.MathUtils.smoothstep(.17*.87+ledge*.44,.19,.42);
  const N = .6414648590958368;
  const slope = 1.-THREE.MathUtils.smoothstep(N,.46,.94);
  for(const ao of [-.007534298799888756,0,.03]) {
    const weight = slope*ao;
    const gain = ledge=>1+weight*THREE.MathUtils.lerp(-.39,.42,rind(ledge));
    assert.equal(gain(.48)!==gain(0),ao!==0);
  }
});

test('clear air short-circuits before dust and leaves the entire transition in place',()=>{
  for (const material of [ground,cliffs,kit.root.getObjectByName('Yucca and scree').material]) {
    assert.match(material.fragmentShader,/if \(d<=46\.\) return color;[\s\S]+smoothstep\(60\.,122\.,d\)[\s\S]+smoothstep\(46\.,126\.,d\)/,'The close range still evaluates zero haze and dust');
  }
});

test('raw sandstone keeps three axes, three slopes, separate decoding and full shadow receivers',()=>{
  for (const [material,name,map] of [[rock,'sandstone','sandstone'],[cliffs,'photo','sandstone'],[ground,'photo','arid']]) {
    const relief = material===rock ? 'sandstoneRelief' : 'normalPhoto';
    for (const [uniform,id] of [[name,map],[relief,map+'-relief']]) {
      const tex = material.uniforms[uniform].value;
      assert.equal(tex.name,id);
      assert.equal(tex.colorSpace,THREE.NoColorSpace);
      assert.equal(tex.anisotropy,8);
      assert.equal(tex.minFilter,THREE.LinearMipmapLinearFilter);
    }
    assert.match(material.fragmentShader,/#include <tonemapping_fragment>\s*#include <colorspace_fragment>/);
  }
  assert.match(rock.fragmentShader,/texture2D\(sandstone,uv,-\.42\)[\s\S]+pow\(\(rgb\+\.055\)\/1\.055,vec3\(2\.4\)\)/);
  for (const name of ['stoneLinear','slopeAt']) assert.equal(rock.fragmentShader.split(name+'(').length,5);
  assert.equal(cliffs.fragmentShader.split('texture2D(photo,').length,4);
  assert.equal(cliffs.fragmentShader.split('relief(q.').length,4);
  for (const material of [ground,cliffs]) {
    for (const expr of ['passingShade(receiver)','hawkShade(receiver)','surveyShade(p)','mesaShade(p,']) assert.ok(material.fragmentShader.includes(expr));
  }
});
