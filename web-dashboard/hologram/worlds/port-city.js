import { arcades } from './port-gardens.js';
export { dawn, rollingLight } from './port-dawn.js';
export { gardens, gardenFinish, terraces } from './port-gardens.js';

export { channel, channelMotion, channelFinish } from './port-channel.js';

export function portCity(box,beam) {
  const stone = 0xe7c499, iron = 0x384447;
  for(const [x,z,w,h,type] of [
    [-56,-89,8,13,4],[-50,-102,7,19,0],[-43.5,-91,7,25,2],[-43,-108,5,9,1],
    [-48,-83,6,8,0],[-36,-120,6,10,0],[-29,-124,5,14,2],[-24,-120,3,6,1],
    [4,-122,4,5,1],[8,-125.4,4,16,3],[12,-122,3,11,3],[18,-123,6,8,0],
    [24,-122,4,7,1],[33,-110,5,12,4],[47,-111,6,18,1],[56,-94,8,12,3],
  ]) {
    const [glass,taper,rise,step,scale]=[
      [0xbd8051,1,.63,.09,1],
      [0x348e83,.69,.83,0,.87],
      [0x42618a,1,.79,.17,.54],
      [0x275470,.75,.73,-.18,.72],
      [0xc69f78,.94,.72,.15,1],
    ][type];
    const top=h+.56;
    box(x,top-h/2,z,.62*w,h,.74*w,glass,0,0,0,3,taper);
    for(const s of [-1,1]) {
      const u=x+s*.34*w, leg=h*(rise+s*step), roof=.56+leg;
      box(u,.56+leg/2,z,.33*w,leg,.6*w,glass,0,s*.27,0,3,scale);
      const fin=(y,t)=>[u+s*.08*w*t,y,z+.29*w*t];
      if(type&&type!==4) beam(fin(.56,1),fin(roof,scale),.17,.18,stone);
      if(scale>.8) box(u,roof+.09,z,.36*w*scale,.18,.63*w*scale,stone,0,s*.27);
      if(!type || type===4) box(u,roof+.37,z,.3*w,.39,.53*w,0x4e7d41,0,s*.27,0,23);
    }
    box(x,top+.11,z,.66*w*taper,.22,.78*w*taper,stone);
    if(type===2) {
      box(x,top+1.22,z,.58*w,2,.68*w,glass,0,0,0,26);
      beam([x-.29*w,top+2.22,z],[x+.29*w,top+.62,z],.13,.7*w,stone);
    } else if(type===1) {
      for(const s of [-1,1]) box(x+s*.15*w,top+.94,z,.1*w,1.44,.39*w,iron);
      box(x,top+1.77,z,.52*w,.22,.53*w,stone);
    } else if(type===3) {
      box(x,top+1.16,z,.31*w,1.88,.4*w,glass,0,0,0,28);
      box(x,top+2.91,z,.11*w,1.66,.18*w,iron);
      box(x,top+4,z,.083,1.34,.083,stone);
    } else {
      box(x-.09*w,top+.64,z,.32*w,.84,.46*w,iron,0,0,0,28);
      box(x-.09*w,top+1.14,z,.39*w,.16,.49*w,stone);
    }
    if(h>=12) {
      const deck=.56+Math.round(h*.14)*3.52;
      box(x,deck,z,.7*w,.26,.86*w,stone);
      box(x,deck+.36,z+.38*w,.63*w,.47,.44,0x365a36,0,0,0,23);
    }
  }
  arcades(box,beam,stone,iron);
}

export const cityVertex = `
  if(kind==3.) {
    float taper = section.y;
    pos.xz *= mix(1.,taper,local.y+.5);
    n.y += .5*(1.-taper)*length(mat3(instanceMatrix)*vec3(n.x,0.,n.z))/length(instanceMatrix[1].xyz);
  } else if(kind==26.) {
    pos.y -= .8*(local.x+.5)*(local.y+.5);
    n.x += .8*max(0.,n.y);
  }
`;

export const cityFragment = `
  } else if(kind==26.) {
    float blade = band(mod(v.x,.49)-.245,.085,aa);
    glow = paint*.35+amber*(.1+.38*blade);
    wear = 0.;
  } else if(kind==24.) {
    glow=canopy(local,normalize(n),origin,normalize(face),paint,aa);
    pigment=vec3(0.);
    bevel=wear=polish=0.;
  } else if(kind==3.) {
    float x = v.x*n.z-v.z*n.x;
    float y = p.y-.56;
    float bronze = step(paint.g,paint.r);
    float fin = step(paint.b,paint.g)*(1.-bronze);
    float pitch=.72+.19*bronze-.08*fin;
    float slab = band(mod(y+.44,.88)-.44,.061+.071*bronze,aa);
    float rib = band(mod(x+.5*pitch,pitch)-.5*pitch,.035+.056*fin,aa);
    float resolve = 1.-smoothstep(.13,.39,aa);
    float frame = max(rib,slab)*resolve;
    float sky = smoothstep(1.,18.,y);
    float flare = band(x+.13*y-1.4+(face.x-.55*ray.x)*3.,.28,.63);
    float horizon = smoothstep(.34,.63,stain.b+.12*local.y);
    float belt = band(mod(y+1.76,3.52)-1.76,.082,aa);
    float fascia=max(belt,max(bronze*slab,fin*rib)*resolve);
    float trim=band(edge,.125,aa);
    float recess=band(mod(y+2.09,3.52)-1.76,.24,aa);
    pigment *= .17+.3*sky;
    glow = paint*(.16+.78*sky)*(.78+.39*stain.r);
    glow += vec3(.073,.128,.183)*sky*horizon;
    glow += amber*(.47*flare+.25*max(0.,-face.x))*(.19+sky);
    glow=windows(glow,vec2(x/pitch,y/.88),face,ray,origin,aa,frame,bronze);
    glow*=1.-.68*frame;
    glow*=1.-recess*(.31+.4*bronze);
    glow+=mix(vec3(.24,.19,.15),vec3(.47,.316,.163),bronze)*max(fascia,.6*trim);
    float shadow=1.-.57*band(edge-.24,.18,aa+.08);
    glow*=shadow*(.46+.54*smoothstep(0.,5.,y));
    polish=.036;
    wear = 0.;
`;
