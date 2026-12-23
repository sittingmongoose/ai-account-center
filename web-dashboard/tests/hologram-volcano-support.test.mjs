import assert from 'node:assert/strict';
import test from 'node:test';
import {Group} from 'three';
import {volcanoPlume} from '../hologram/worlds/volcano-plume.js';

test('The shape cutoff rejects work below the density floor and keeps the first possible contributions',t=>{
  const root=new Group();
  volcanoPlume({root,release:fn=>t.after(fn)},{});
  for(const {material} of root.children) {
    const source=material.fragmentShader;
    const cutoff=Number(source.match(/if \(m>=(\.[0-9]+)\)/)[1]);
    const floor=Number(source.match(/ density>=(\.[0-9]+)\) \{/)[1]);
    const [start,end]=source.match(/\*smoothstep\((\.[0-9]+),(\.[0-9]+),m\)\*smoothstep/).slice(1).map(Number);
    assert.ok(cutoff>start,'the old gate still evaluates turbulence where the shape taper cannot pass');
    const up=1+2**-10,down=1-2**-10;
    const x=(cutoff*up-start*down)*up*up/((end*down-start*up)*down);
    assert.ok(3*x*x*up**5<floor*down);
    const next=(.036-start)/(end-start);
    assert.ok(next*next*(3-2*next)>floor && cutoff<.036);
    const skin=Number(source.match(/skin = (\.[0-9]+);/)[1]);
    const [thin,full]=source.match(/smoothstep\((\.[0-9]+),(\.[0-9]+),mass\)/).slice(1).map(Number);
    const surface=(skin-thin)/(full-thin);
    assert.ok(surface>0 && surface*surface*(3-2*surface)<floor,'the smoke already shows before the march reaches its surface');
  }
});

test('Plume skips only cells outside the trilinear footprint of all nonzero texels',t=>{
  const root=new Group();
  volcanoPlume({root,release:fn=>t.after(fn)},{});
  for(const mesh of root.children) {
    const {fragmentShader,uniforms}=mesh.material;
    const table=fragmentShader.match(/const uint support\[(\d+)\] = uint\[\]\(([^)]+)\)/);
    assert.ok(table,mesh.name+' has no empty cell rejection');
    const {data,width,height,depth}=uniforms.shape.value.image;
    const cells=table[2].split(',').map(v=>Number(v.slice(0,-1)));
    const grid=fragmentShader.match(/ivec3\(pu\*vec3\((\d+),(\d+),(\d+)\)\)/);
    const [nx,ny,nz]=grid.slice(1).map(Number);
    assert.equal(cells.length,+table[1]);
    assert.equal(cells.length,nx*ny);
    assert.ok(nz<=32);
    assert.ok(fragmentShader.includes('ivec3('+(nx-1)+','+(ny-1)+','+(nz-1)+')'));
    assert.ok(fragmentShader.includes('(support[cell.y*'+nx+'+cell.x] & (1u<<cell.z))!=0u ? textureLod(shape,pu,0.).r : 0.'));
    const dx=width/nx,dy=height/ny,dz=depth/nz;
    assert.ok([dx,dy,dz].every(Number.isInteger));
    let skipped=0,border=0,inside=0;
    for(let z=0;z<depth;z+=dz) for(let y=0;y<height;y+=dy) for(let x=0;x<width;x+=dx){
      let core=false,halo=false;
      for(let k=Math.max(0,z-1);k<Math.min(depth,z+dz+1);k++)
        for(let j=Math.max(0,y-1);j<Math.min(height,y+dy+1);j++)
          for(let i=Math.max(0,x-1);i<Math.min(width,x+dx+1);i++) {
            if(data[(k*height+j)*width+i]===0)continue;
            if(k>=z&&k<z+dz&&j>=y&&j<y+dy&&i>=x&&i<x+dx)core=true;
            else halo=true;
          }
      const covered=!!(cells[(y/dy)*nx+x/dx]&(1<<(z/dz)));
      assert.equal(covered,core||halo,mesh.name+' cell at '+[x,y,z]);
      skipped+=!covered;
      border+=!core&&halo;
      inside+=core;
    }
    assert.ok(skipped>0 && border>0 && inside>0);
  }
});
