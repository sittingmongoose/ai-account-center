import assert from 'node:assert/strict';
import test from 'node:test';
import { Box3, Group, MathUtils, Raycaster, RedFormat, RGFormat, Vector3 } from 'three';
import { volcanoPlume } from '../hologram/worlds/volcano-plume.js';
import { turbulenceField } from '../hologram/worlds/squall-field.js';

function scene() {
  const root = new Group();
  const light = {
    seconds:{value:0}, reveal:{value:1}, flare:{value:0}, flash:{value:0},
    eye:{value:new Vector3(0,22,75)},
  };
  const releases = [];
  volcanoPlume({root,release:fn=>releases.push(fn)},light);
  root.updateMatrixWorld();
  return {root,light,release:()=>releases.forEach(fn=>fn())};
}

function occupied(mesh) {
  const {shape,low} = mesh.material.uniforms;
  const {width,height,data} = shape.value.image;
  const points = [];
  for (let i=0;i<data.length;i++) {
    if (data[i]<128) continue;
    const p = new Vector3(i%width,Math.floor(i/width)%height,Math.floor(i/(width*height)));
    points.push(p.addScalar(.5).add(low.value).applyMatrix4(mesh.matrixWorld));
  }
  return points;
}

test('accelerated ash and steam keep the full trilinear footprint of every occupied voxel',t=>{
  const {root,release}=scene();
  t.after(release);
  for(const {material,name} of root.children.slice(0,2)){
    const {low,shape}=material.uniforms;
    const {data,width,height}=shape.value.image;
    const parts=material.fragmentShader.match(/#ifdef STEAM\s+(vec3 a = [\s\S]*?)#else\s+(vec3 a = [\s\S]*?)#endif/);
    const source=parts[material.defines.STEAM?1:2];
    const vectors=Array.from(source.matchAll(/vec([34])\(([-.\d,]+)\)/g),([,n,values])=>{
      const v=values.split(',').map(Number);
      return v.length===1?Array(+n).fill(v[0]):v;
    });
    const [base,top]=vectors;
    assert.equal(vectors.length,12);
    const floor=base[1]/2;
    assert.ok(floor*floor*(3-2*floor)<.005);
    const planes=[[1,0,0],[0,1,0],[0,0,1]];
    const lo=[...base],hi=[...top];
    for(let i=2;i<vectors.length;i+=5){
      const [x,y,z,minimum,maximum]=vectors.slice(i,i+5);
      planes.push(...x.map((v,j)=>[v,y[j],z[j]]));
      lo.push(...minimum);
      hi.push(...maximum);
    }
    let filled=0;
    for(let i=0;i<data.length;i++){
      if(!data[i]) continue;
      filled++;
      const cx=low.value.x+i%width+.5;
      const cy=low.value.y+Math.floor(i/width)%height+.5;
      const cz=low.value.z+Math.floor(i/(width*height))+.5;
      for(let j=0;j<planes.length;j++){
        const [a,b,c]=planes[j];
        const center=a*cx+c*cz;
        const radius=Math.abs(a)+Math.abs(c);
        const bottom=b*Math.max(base[1],cy-1),cap=b*(cy+1);
        if(center-radius+Math.min(bottom,cap)<lo[j]-1e-7||center+radius+Math.max(bottom,cap)>hi[j]+1e-7)
          assert.fail(name+' clips voxel '+i+' against plane '+j);
      }
    }
    assert.ok(filled>1000);
  }
});

test('The plume stores every red turbulence sample at full resolution without the unused noise channel',t=>{
  const {root,release}=scene();
  t.after(release);
  const source=turbulenceField();
  t.after(()=>source.dispose());
  const field=root.children[0].material.uniforms.field.value;
  assert.equal(source.format,RGFormat);
  assert.equal(field.format,RedFormat);
  for(const mesh of root.children) assert.equal(mesh.material.uniforms.field.value,field);
  for(const k of ['wrapS','wrapT','wrapR','magFilter','minFilter']) assert.equal(field[k],source[k]);
  for(const k of ['width','height','depth']) assert.equal(field.image[k],source.image[k]);
  const {data,width,height,depth}=field.image;
  assert.equal(data.length,width*height*depth);
  assert.equal(source.image.data.length,data.length*2);
  assert.ok(data.every((v,i)=>v===source.image.data[i*2]));
});

test('Ash rises behind the vent, with a high cap and a deep bank behind the lightning',()=>{
  const {root} = scene();
  const ash = occupied(root.children[0]);
  const stem = ash.filter(p=>p.y<46);
  assert.ok(stem.length>80);
  assert.ok(stem.every(p=>p.z<-89 && Math.abs(p.x+20)<4.4));
  const top = new Box3().setFromPoints(ash.filter(p=>p.y>63));
  assert.ok(top.max.y>=83 && top.max.y<=86);
  assert.ok(top.min.x<-22 && top.max.x>36);
  assert.ok(top.max.z-top.min.z>20);
  assert.ok(ash.filter(p=>Math.abs(p.x-18)<2 && Math.abs(p.y-57)<2 && p.z<-100).length>100);
});

test('Both steam banks touch the sea and spread downwind in three dimensions',()=>{
  const {root} = scene();
  for (const [index,x,z] of [[1,8,-27],[2,-40,-37]]) {
    const steam = occupied(root.children[index]);
    const box = new Box3().setFromPoints(steam);
    assert.ok(box.min.y>=0 && box.min.y<.12);
    assert.ok(box.max.y>6 && box.max.y<9);
    assert.ok(box.max.z-box.min.z>3);
    assert.ok(steam.some(p=>p.distanceTo(new Vector3(x,0,z))<.25));
    assert.ok(steam.filter(p=>p.y>5).every(p=>p.x>x+1));
    assert.ok(box.max.x>x+9);
  }
});

test('Three bounded draws share the scene clock, cannot intercept picks and release each texture once',()=>{
  const {root,light,release} = scene();
  assert.equal(root.children.length,3);
  const textures = new Map();
  for (const mesh of root.children) {
    const {uniforms,defines,transparent,depthWrite} = mesh.material;
    for (const [name,value] of Object.entries(light)) assert.equal(uniforms[name],value);
    assert.ok(mesh.userData.light && transparent && !depthWrite);
    assert.ok(defines.STEPS>0 && defines.STEPS<=24);
    assert.equal(mesh.geometry.index.count,36);
    const direction = new Box3().setFromObject(mesh).getCenter(new Vector3()).sub(light.eye.value).normalize();
    assert.deepEqual(new Raycaster(light.eye.value,direction).intersectObject(mesh),[]);
    for (const texture of [uniforms.field.value,uniforms.shape.value]) {
      if (textures.has(texture)) continue;
      assert.ok(texture.isData3DTexture);
      textures.set(texture,0);
      texture.addEventListener('dispose',()=>textures.set(texture,textures.get(texture)+1));
    }
  }
  assert.equal(textures.size,3);
  assert.ok([...textures.keys()].reduce((n,t)=>n+t.image.data.byteLength,0)<1024*1024);
  release();
  assert.deepEqual([...textures.values()],[1,1,1]);
});

test('The density tapers to empty space at every boundary except the source plane',()=>{
  const {root} = scene();
  for (const mesh of root.children.slice(0,2)) {
    const {width,height,depth,data} = mesh.material.uniforms.shape.value.image;
    let edge = 0;
    for (let i=0;i<data.length;i++) {
      const x = i%width, y = Math.floor(i/width)%height, z = Math.floor(i/(width*height));
      if (!x || !z || x===width-1 || y===height-1 || z===depth-1) edge = Math.max(edge,data[i]);
    }
    assert.equal(edge,0);
  }
});

function billowDepth(shader) {
  const [,before]=shader.match(/vec4 volume = vec4\(0\.\);([\s\S]*?)for \(int i=i0;/);
  const [,lit]=shader.match(/if \(([^{}]*density>=\.005)\) \{/);
  const [,after]=shader.match(/if \(volume\.a>\.988\) break;\s+\}\s+\}\s+\}([\s\S]*?)\n  \}\n  if \(volume\.a<\.002\) discard;/);
  const [,base,reach]=shader.match(/s0 = ([.\d]+)\+([.\d]+)\*jitter/);
  const script=source=>source.replace(/(?:const )?(?:M )?\b(?:float|int|bool) (?=\w+ =)/g,'let ');
  const march=Function('profile','stride','s0','mix','smoothstep','int','marchRange',`
    let t0=0,t1=24*stride,i1=24,p=stride*s0,dp=stride,opacity=0,depth=0;
    ${script(before)}
    for (let i=0;i<i1;i++) {
      let mass=profile(p);
      const density=smoothstep(.24,.61,mass);
      if (${lit}) {
        const weight=(1-opacity)*(1-Math.exp(-.49*density*stride));
        depth+=p*weight;
        opacity+=weight;
      }
      ${script(after)}
    }
    return {depth:depth/opacity,opacity};`);
  const range=(t0,t1,stride,s0)=>({y:Math.min(24,Math.floor(t1/stride-s0+1e-3)+1)});
  return (profile,stride,jitter)=>march(profile,stride,+base+reach*jitter,MathUtils.lerp,(a,b,x)=>MathUtils.smoothstep(x,a,b),Math.trunc,range);
}

test('Neighboring pixels look equally deep into a billow of smoke, so its surface shows no grain',()=>{
  const {root}=scene(),stride=3.2,jitters=Array.from({length:33},(_,i)=>i/32);
  for (const {name,material} of root.children.slice(0,2)) {
    const look=billowDepth(material.fragmentShader);
    for (const start of [4.1,17.3,29.8]) for (const rise of [2.5,5,9]) {
      const billow=p=>Math.min(1,Math.max(0,(p-start)/rise));
      const seen=jitters.map(jitter=>look(billow,stride,jitter));
      const depths=seen.map(({depth})=>depth), spread=Math.max(...depths)-Math.min(...depths);
      assert.ok(seen.every(({opacity})=>opacity>.95),name+' lets the sky through a full billow');
      assert.ok(spread<.08*stride,name+' looks '+(spread/stride).toFixed(2)+' steps deeper beside a neighbor');
    }
    const thin=jitters.map(jitter=>look(p=>.5*Math.max(0,1-Math.abs(p-20)/6),stride,jitter));
    assert.ok(thin.every(({opacity})=>opacity>.3),name+' loses a thin billow');
  }
});
