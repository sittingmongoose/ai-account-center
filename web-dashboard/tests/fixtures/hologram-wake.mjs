export function projectWake(roadWater,sourceWake,ramp,speedDefault,component) {
  const constants=roadWater.match(/const float (?:frontAxle|rearAxle|track) = [^;]+;/g).join('\n');
  const source=(constants+sourceWake)
    .replace(/(float|vec4) (\w+)\(([^)]*)\) \{/g,(_,type,name,args)=>
      'function '+name+'('+args.replace(/(?:inout )?(?:float|vec2) /g,'')+'){')
    .replace(/const float /g,'const ')
    .replace(/abs\(vec4\([^)]*\)-vec4\([^)]*\)\)/,'[0,1,2,3].map(()=>abs(lateral))')
    .replace(/ivec4\(([^)]*)\)/g,'[$1]')
    .replace(/\b(?:int|bool|float|i?vec[234]) /g,'let ')
    .replace('traffic[i]','{z:i===1?strength:0}')
    .replace('length(velocity[i])','speedIn')
    .replace('velocity[i]/speed','1')
    .replace('vec2(-forward.y,forward.x)','1')
    .replace('p+forward*min(behind,0.)-side*across','along+min(behind,0.),tire=lateral-side*across')
    .replace('waterLevel(t-age)','depthAt(contact,t-age,tire)')
    .replace('roadHeight(contact)','0')
    .replace('abreast = vec2(height,1.)','Object.assign(abreast,vec2(height,1.))')
    .replace('side*across-forward*min(0.,behind)',component===0?'-min(0.,behind)':'side*across')
    .replace('p-car.xy','p')
    .replace('dot(offset,offset)','along*along+lateral*lateral')
    .replace('dot(offset,forward)','along')
    .replace('dot(offset,side)','lateral')
    .replace('length(vec2(min(0.,behind),across))','Math.hypot(min(0,behind),across)')
    .replaceAll('vec4(0.)','0')
    .replace('vec4(bend,rut,ridge)',['bend','bend','rut','ridge'][component]);
  const run=Function('smoothstep','speedIn','along','lateral','aa','depthAt','strength','moving','roadSlope',
    'const {min,max,abs,sin}=Math,float=Number,vec2=(x,y=x)=>({x,y}),clamp=(v,a,b)=>max(a,min(b,v)),mix=(a,b,t)=>a+t*(b-a),displaced=d=>smoothstep(-.014,.18,d);'+
    source+'return wheelWake(0,0,aa);');
  return (x,z,aa,speed=speedDefault,depth=()=>.2,strength=1,moving=1,slope=0)=>
    run(ramp,speed,x,z,aa,depth,strength,moving,()=>slope);
}
