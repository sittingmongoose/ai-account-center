import { scenicProfile, stageReach } from './scenic-depth.js';
import * as THREE from 'three';
import { courseUniforms, wash } from './port-tide.js';
import { sightline } from './port-light.js';

const highestBow = { power:1.46, still:.19, ramp:.082, chop:.039*1.51, sunk:.017 };
export const washCrest = highestBow.power*(highestBow.still+highestBow.ramp+highestBow.chop)-highestBow.sunk;

export function seaSurface() {
  const vertices = Array(18).fill(0);
  const indices = [0,2,1,2,3,1,2,4,3,4,5,3];
  function sheet(rows,columns,kind) {
    const start = vertices.length/3;
    for(let i=0;i<=rows;i++){
      for(let j=0;j<=columns;j++){
        vertices.push(i/rows,j/columns,kind);
        if(i===rows || j===columns) continue;
        const a = start+i*(columns+1)+j, b = a+columns+1;
        if(kind<0) indices.push(a,b,a+1,a+1,b,b+1);
        else indices.push(a,a+1,b,a+1,b+1,b);
      }
    }
  }
  sheet(12,4,1);
  sheet(12,4,-1);
  sheet(6,4,2);
  for(let i=0;i<30;i++){
    const a = vertices.length/3;
    for(let j=0;j<4;j++) vertices.push(i,j,3);
    indices.push(a,a+2,a+1,a,a+3,a+2,a,a+1,a+3,a+1,a+2,a+3);
  }
  const geometry = new THREE.BufferGeometry();
  const positions = new Float32Array(vertices.length);
  positions.set([-1200,0,1200,1200,0,1200,-1200,0,-stageReach,1200,0,-stageReach,-1200,0,-1200,1200,0,-1200]);
  geometry.setAttribute('position',new THREE.BufferAttribute(positions,3));
  geometry.setAttribute('washPart',new THREE.Float32BufferAttribute(vertices,3));
  geometry.setIndex(indices);
  return geometry;
}

export const surfaceVertex = `
  ${scenicProfile}
  attribute vec3 washPart;
  varying vec2 shore;
  varying vec3 breaker;
  uniform vec3 boat, trim;
  uniform vec4 portAxis;
  ${courseUniforms}
  uniform float clock;
  float seed(float x){
    return fract(52.982*fract(x*.06711056));
  }
  vec2 shoulder(float s){
    float a = min(1.,s)*1.5707963;
    return vec2(1.513+1.815*cos(a)-4.88*max(0.,s-1.),1.141*sin(a));
  }
  vec2 outboard(float s){
    float a = min(1.,s)*1.5707963;
    return normalize(vec2(1.141*cos(a),1.815*sin(a)));
  }
  float lift(vec2 hull,float side){
    float draft = boat.y+.124+trim.x*hull.x-trim.y*side*hull.y;
    return clamp(1.-1.8*draft-.24*side*trim.z*smoothstep(.0,.8,hull.y),.61,1.46);
  }
  void main(){
    vec2 uv = washPart.xy;
    float kind = washPart.z;
    mat2 basis = mat2(course.x,course.y,-course.y,course.x);
    float h = 0.;
    breaker = vec3(0.);
    if(kind==0.){
      vec2 across=vec2(-portAxis.y,portAxis.x);
      float horizon=portAxis.z*(1.-${1-sightline.compression}*portAxis.w);
      float facing=dot(portAxis.xy,scenicPlane.xz);
      float crease=scenicLift.w>0. && facing>0. ? min(horizon,-(scenicPlane.w+position.x*dot(across,scenicPlane.xz))/facing) : ${stageReach}.;
      float run=position.z<-${stageReach}. ? horizon : position.z==-${stageReach}. ? crease : -position.z;
      shore=portAxis.xy*run+across*position.x;
    } else if(abs(kind)==1.){
      float s = uv.x*2.;
      vec2 hull = shoulder(s);
      float flow = 10.7*s-clock*5.7;
      float chop = sin(flow)+.51*sin(2.34*flow+kind*s);
      float ramp = smoothstep(.0,.52,s);
      float power = lift(hull,kind)*(1.-smoothstep(.78,2.,s));
      float width = .31+.32*ramp+.48*max(0.,s-1.)+.046*chop*ramp;
      float u = uv.y;
      float lip = u==.25 ? .58 : u==.5 ? .48 : u==.75 ? .72 : u;
      float rise = u==.25 ? .32 : u==.5 ? 1. : u==.75 ? .57 : 0.;
      vec2 point = hull+outboard(s)*mix(-.095,width,lip);
      h = rise*(.19+.082*ramp+.039*chop)*power-.017;
      shore = boat.xz+basis*(point*vec2(1.,kind));
      breaker = vec3(h,rise*power,0.);
    } else if(kind==2.){
      float age = uv.x*2.;
      vec2 run = uv.x<.5 ? trail[1]-trail[0] : trail[2]-trail[1];
      vec2 path = uv.x<.5 ? trail[0]+run*age : trail[1]+run*(age-1.);
      vec2 tangent = mix(run,(trail[2]-trail[0])*.5,1.-abs(age-1.));
      float beam = uv.y*2.-1.;
      float phase = 12.*uv.x-6.8*clock+beam*2.;
      float boil = (1.-beam*beam)*sin(uv.x*3.14159265);
      h = boil*(.114+.059*sin(phase)+.036*cos(phase*1.74))-.018;
      shore = boat.xz+path+normalize(vec2(tangent.y,-tangent.x))*beam*(.75+.44*uv.x);
      breaker = vec3(h,boil,0.);
    } else if(kind==3.){
      float id = uv.x+1.;
      float side = mod(id,2.)*2.-1.;
      float cycle = clock*(1.92+.73*seed(id*3.71))+seed(id*5.23);
      float t = fract(cycle);
      float spray = seed(id*1.71+floor(cycle)*.113);
      float s = .18+.87*seed(id*2.17)+.11*spray;
      vec2 hull = shoulder(s);
      float power = lift(hull,side);
      float height = (.14+.29*spray)*power;
      float travel = (.27+.084*spray)*(.94+.18*side*trim.z);
      float arc = s+travel*t;
      arc -= .44*max(0.,arc-1.);
      float spread = (.33+.51*seed(id*4.23))*power;
      vec2 outward = outboard(arc);
      vec2 drift = outward*spread+vec2(-outward.y,outward.x)*travel*2.64;
      vec2 point = shoulder(arc)+outward*(.177+spread*t);
      point.y *= side;
      float launch = .135*power;
      h = (launch+4.*height*t)*(1.-t)-.025;
      vec3 axis = normalize(vec3(drift.x,4.*height*(1.-2.*t)-launch,side*drift.y));
      vec3 across = normalize(vec3(axis.z,0.,-axis.x));
      float a = uv.y*2.0943951;
      vec3 corner = uv.y==3. ? axis*2.6 : across*cos(a)+cross(axis,across)*sin(a)-axis;
      float size = (.017+.027*seed(id*6.61))*smoothstep(.0,.13,t)*(1.-smoothstep(.88,1.,t));
      point += corner.xz*size;
      h += corner.y*size;
      shore = boat.xz+basis*point;
      breaker = vec3(h,1.,1.);
    }
    gl_Position = projectionMatrix*(modelViewMatrix*scenicPoint(vec4(shore.x,h,shore.y,1.)));
  }
`;

export const wakeField = `
  float wake = 0.;
  float textureFoam = .46*wave.b+.72*chop.b+.91*ripple.b+.54*(bubbles.r-.5);
  float surge = .13*tide.b+.17*wave.b+.084*chop.b;
  vec3 surfacePoint = vec3(shore.x,breaker.x,shore.y);
  vec3 face = cross(dFdx(surfacePoint),dFdy(surfacePoint));
  if(nearWake){
    vec4 path = wakePath(offset);
    float aged = path.y;
    float track = path.x+surge*1.36+textureFoam*.084;
    float fade = (1.-smoothstep(4.,14.8,aged))*smoothstep(.0,.53,aged);
    float ridge = track-${wash.beam}-aged*${wash.divergence};
    float feather = 5.1*aged+3.2*ridge-.93*clock+textureFoam*1.6;
    float train = 8.7*ridge-.79*sin(feather)+textureFoam*1.15;
    float envelope = fade*exp(-abs(ridge)*1.53)*(.72+.28*cos(feather));
    float cap = smoothstep(.32,.94,cos(train));
    float transverse = 6.4*aged+.65*track*track+textureFoam;
    float inner = fade*(1.-smoothstep(-1.2,.01,ridge));
    float boil = 5.3*aged-3.6*clock+track*3.7+textureFoam*2.;
    float jet = exp(-track*track/(.37+.119*aged))*fade;
    float shoulders = abs(d.y)-1.46-(1.63-d.x)*.23+surge;
    float run = smoothstep(-3.9,-.2,d.x)*(1.-smoothstep(1.46,2.48,d.x));
    float curl = run*exp(-abs(shoulders)*3.8);
    float spray = exp(-abs(keel-.14+surge)*5.5);
    wake = jet*(.94+.32*sin(boil)) + envelope*(.23+cap*.91);
    wake += .12*inner*smoothstep(.69,1.,cos(transverse))+.53*curl;
    wake += spray*(.39+.73*smoothstep(-1.,3.,d.x));
    slope += path.zw*(.26*envelope*sin(train)+.13*jet*cos(boil));
    slope -= course*(.097*inner*sin(transverse)+.12*jet*sin(boil));
    slope += vec2(course.y,-course.x)*sign(d.y)*(.19*curl*cos(shoulders*9.)+.11*spray);
    float echo = fade*exp(-abs(ridge+1.48*dist)*1.13)*(1.-smoothstep(.0,1.64,dist));
    float rebound = train+dist*15.6;
    slope -= path.zw*.115*echo*sin(rebound);
    wake += echo*(.27+.19*cos(rebound));
    slope += face.xz*sign(face.y)*(.54*breaker.y/max(.0000001,abs(face.y)+length(face.xz)));
    float foamTip = smoothstep(.18,.39,breaker.x);
    wake += breaker.y*(.28+.43*foamTip)+breaker.z*(.21+.35*abs(slope.x));
  }
`;
