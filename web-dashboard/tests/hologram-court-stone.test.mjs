import assert from 'node:assert/strict';
import test from 'node:test';
import { Group } from 'three';
import { ramp } from '../hologram/worlds/motion-phase.js';
import { plaza } from '../hologram/worlds/rain.js';

const root=new Group();
plaza({root,phase:{time:{value:0}},animate(){}},[],{});
const shader=root.getObjectByName('Rain garden').material.fragmentShader;
const fract=x=>x-Math.floor(x);
function hash([x,z]){
  const a=fract(x*.1031),b=fract(z*.103),c=fract(x*.0973);
  const d=a*(b+33.33)+b*(c+33.33)+c*(a+33.33);
  return {z:fract((b+c+2*d)*(a+d))};
}

function tileSampler(){
  const [,sx,sz]=shader.match(/vec2 tile = p \* vec2\(([^,]+),([^)]+)\)/);
  const [,walk,sidewalk]=shader.match(/(float seam =[^]*?)surface = mix\(vec3\([^)]+\)\*\(([^,]+)\),/);
  const [,circle]=shader.match(/(float sector=[^]*?)mediump vec3 graphite=/);
  const [,inlay]=shader.match(/surface=mix\(surface,graphite\*\(([^;]+)\),fill\);/);
  const helpers=shader.match(/float (?:stripe|stoneTone)\([^]*?\n  }/g).join('\n');
  const code=(helpers+'\n'+walk+'if(!court)return '+sidewalk+';\n'+circle+'return ['+inlay+',edge,cut];')
    .replaceAll(/float (\w+)\(([^)]*)\) \{/g,(_,name,args)=>'function '+name+'('+args.replaceAll('float ','')+'){')
    .replaceAll('float ','let ')
    .replace('floor(tile+.5)','tile.map(v=>floor(v+.5))');
  const evaluate=Function('smoothstep','fract','hash','tile','radius','rot','softness','court',
    'const {min,max,abs,floor}=Math,mod=(x,m)=>x-m*floor(x/m),mix=(a,b,t)=>a+(b-a)*t,vec2=(...args)=>args,'+
    'line={x:abs(fract(tile[0])-.5),y:abs(fract(tile[1])-.5)},color={r:.15};'+code);
  return (x,z,aa=.019,court=true)=>evaluate(ramp,fract,hash,[x*sx,z*sz],Math.hypot(x-1,z-36.5),Math.atan2(x-1,z-36.5),aa,court);
}

const stone=tileSampler();
const polar=(radius,sector,aa)=>stone(1+radius*Math.sin(sector*Math.PI/24),36.5+radius*Math.cos(sector*Math.PI/24),aa);

test('The rectangular sidewalk grid cannot split a stone in the radial fountain court',()=>{
  let checks=0,peak=0;
  for(let i=-12;i<=12;i++) for(let j=-16;j<=16;j++){
    const x=(i+.5)/1.12,z=36.5+j*.55,r=Math.hypot(x-1,z-36.5);
    if(r<5.8 || r>12.3) continue;
    const [a,edge,cut]=stone(x-1e-7,z);
    if(edge>0 || cut>0) continue;
    checks++;
    peak=Math.max(peak,Math.abs(stone(x+1e-7,z)[0]-a));
  }
  assert.ok(checks>250);
  assert.ok(peak<1e-4,'spurious square tone step '+peak);
});

test('Angular mortar turns only where a circular joint separates the two courses',()=>{
  for(const i of [4,5,6,7,8]){
    const r=i/.67;
    const a=polar(r-1e-6,0),b=polar(r+1e-6,0);
    assert.equal(a[1]+b[1],0);
    assert.ok(Math.abs(a[2]-b[2])<1e-4,'radial cut moved through a slab at '+r);
    assert.ok(polar((i+.28)/.67,.2)[1]>.9);
  }
});

test('Wet rectangular neighbors meet at mortar and keep individual tones inside',()=>{
  for(const aa of [.01,.045,.21]){
    const x=4.5/1.12;
    const at=d=>stone(x+d,18,aa,false);
    assert.ok(Math.abs(at(-1e-7)-at(1e-7))<1e-5,'sidewalk tint jumps inside the seam');
    assert.ok(Math.abs(at(-.38)-at(.38))>.002);
    assert.ok(at(0)<Math.min(at(-.38),at(.38)));
  }
});

test('The court has distinct stones and continuous light over ring joints and the angle wrap',()=>{
  const tones=new Set();
  for(const aa of [.012,.05,.18]) for(let n=4;n<8;n++){
    const r=(n+.28)/.67;
    for(const angle of [-24,-3.5,-.2,0,3.1,6.5,17,24]){
      const delta=Math.abs(polar(r-1e-7,angle,aa)[0]-polar(r+1e-7,angle,aa)[0]);
      assert.ok(delta<1e-4,'ring joint tone step '+delta);
      tones.add(polar(r+.5,angle,aa)[0].toFixed(3));
    }
    assert.ok(Math.abs(polar(r+.5,-24+1e-7,aa)[0]-polar(r+.5,24-1e-7,aa)[0])<1e-4);
  }
  assert.ok(tones.size>15);
});
