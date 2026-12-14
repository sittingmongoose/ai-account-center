import assert from 'node:assert/strict';
import test from 'node:test';
import { Group, Vector3 } from 'three';
import { atlantic } from '../hologram/worlds/atlantic.js';
import { coastLight, seascape } from '../hologram/worlds/coast-light.js';
import { coastProfile } from '../hologram/worlds/outer-coast.js';

function ocean(heatView) {
  const kit={root:new Group(),exhibit:{heatView},textures:{acquire:name=>name}};
  const seconds={value:0};
  atlantic(kit,{seconds});
  assert.equal(kit.root.children.length,1);
  const [water]=kit.root.children;
  const {uniforms}=water.material;
  assert.equal(uniforms.seconds,seconds);
  assert.equal(uniforms.planar,kit.mirror.planar);
  assert.equal(uniforms.projector,kit.mirror.projector);
  assert.equal(uniforms.northsea.value,'northsea');
  return water;
}

test('Atlantic white water shares one non-pickable surface and the existing wave and mirror taps',()=>{
  for(const mode of ['day','dial','map','city']) {
    const water=ocean(mode);
    const {geometry,material}=water;
    const hits=[];
    water.raycast(null,hits);
    assert.deepEqual(hits,[]);
    assert.ok(geometry.index.count>0 && geometry.index.count/3<=42390);
    assert.ok(geometry.attributes.uv.array.every(value=>value>0 && Number.isFinite(value)));
    assert.equal(material.uniforms.dialMode.value,Number(mode==='dial'));
    assert.equal(material.uniforms.fieldMode.value,Number(mode==='map'||mode==='city'));
    assert.equal(material.fragmentShader.match(/texture2D\(planar,/g).length,3);
    assert.equal(material.fragmentShader.match(/texture2D\(northsea,/g).length,1);
    assert.equal(material.fragmentShader.match(/=spectrum\(/g).length,4);
  }
});

test('Long swells outrun chop, and only the incoming group drives crest compression',()=>{
  const {vertexShader}=ocean('dial').material;
  const crest=vertexShader.indexOf('crest=1.-swellNormal.y');
  const waves=Array.from(vertexShader.matchAll(/swell\(vec2\(([^)]+)\),([^,]+),([^,]+),([^,]+),([^,]+),p\)/g),
    match=>{
      const [x,z]=match[1].split(',').map(Number);
      assert.match(match[3],/^[\d.]+(?:\*energy|-[\d.]+\*current\.z)?$/);
      return {x,z,k:Number(match[2]),height:parseFloat(match[3]),speed:Number(match[4])/Number(match[2]),
        pinch:Number(match[5]),breaking:match.index<crest};
    });
  assert.equal(waves.length,vertexShader.match(/swell\(vec2\(/g).length);
  const incoming=waves.filter(wave=>wave.breaking);
  assert.ok(incoming.length>=2);
  const [main]=incoming;
  const alignment=wave=>main.x*wave.x+main.z*wave.z;
  assert.ok(incoming.every(wave=>alignment(wave)>.8));
  assert.ok(waves.some(wave=>!wave.breaking && alignment(wave)<0));
  waves.sort((a,b)=>a.k-b.k);
  assert.ok(waves.every((wave,i)=>!i || wave.speed<waves[i-1].speed));
  const compression=waves.reduce((sum,wave)=>sum+wave.height*wave.k*wave.pinch,0);
  assert.ok(compression<1);
  const [,attenuation]=vertexShader.match(/\(1\.-([\d.]+)\*shelter\)/);
  const height=waves.reduce((sum,wave)=>sum+wave.height,0);
  assert.ok(height*(1-Number(attenuation))<.66);
});

test('The distant shore and its reflections follow the same bearing while the dial turns',()=>{
  const kit={root:new Group(),axis:new Group(),exhibit:{heatView:'dial'},phase:{time:{value:0}},
    prepareView(fn){this.view=fn;},tick(){},release(){}};
  const {light}=coastLight(kit,0);
  seascape(kit,light);
  atlantic(kit,light);
  const sea=kit.root.children[0].material;
  for(const surface of [sea,kit.sky]) {
    assert.ok(surface.fragmentShader.includes(coastProfile));
    assert.match(surface.fragmentShader,/\+capeTurn\b/);
    assert.match(surface.fragmentShader,/bluff\(a\)/);
    assert.match(surface.fragmentShader,/village\(a,/);
    assert.equal(surface.uniforms.capeTurn,light.capeTurn);
  }
  for(const yaw of [0,Math.PI/2,Math.PI,-Math.PI/2,2*Math.PI]) {
    kit.axis.rotation.y=yaw;
    kit.root.rotation.y=yaw+.45;
    kit.view(new Vector3(70,180,240));
    assert.equal(sea.uniforms.capeTurn.value,yaw);
  }
});

test('Swell and chop cross in local space and only offshore ripples compress with depth',()=>{
  const {vertexShader:vertex,fragmentShader:shader}=ocean('dial').material;
  const matrix=name=>vertex.match(new RegExp('mat2 '+name+'=mat2\\(([^)]+)\\)'))[1].split(',').map(Number);
  const [x,,z]=matrix('fetch');
  const [u,v,w,t]=matrix('crosswind');
  const [a,b]=matrix('wind');
  const alignment=x*(a*u+b*v)+z*(a*w+b*t);
  assert.ok(Math.abs(alignment)<.75);
  const samples=shader.match(/vec3 \w+=spectrum\([^;]+;/g);
  assert.match(vertex,/wind\*\(fetch\*\(p\.xz\+/);
  assert.match(vertex,/crosswind\*\(p\.xz\+/);
  const [rx,ry,rz,rw]=matrix('ripRot');
  assert.ok(Math.abs(rx*rw-ry*rz-1)<.001);
  assert.ok(Math.abs(u*rx+v*ry)<.75);
  assert.match(vertex,/ripRot\*\(p\.xz\+/);
  assert.match(samples[0],/spectrum\(uvSC\.xy\)/);
  assert.match(samples[1],/spectrum\(uvSC\.zw\)/);
  assert.match(samples[2],/spectrum\(rp\+swell\.rg[^;]+chop\.rg/);
  assert.doesNotMatch(samples.join(''),/lengthScale|reach|elevation/);
  assert.match(vertex,/horizonData=vec4\(ny,vx,-dot\(along,p\.xz\)-[\d.]+,pLen\)/);
  assert.match(shader,/depth=max\(0\.,horizonData\.z\)/);
  const scale=Number(shader.match(/rp=uvRS\.xy\*\(1\.\+([\d.]+)\*depth\*depth\)/)[1]);
  for (let depth=0;depth<=240;depth+=.25) {
    const cross=1+scale*depth**2;
    const along=cross+2*scale*depth*(depth+9);
    assert.ok(cross>=1 && along>=cross && along/cross<3.1);
  }
  assert.ok(scale>0);
});
