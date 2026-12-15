
const {cos,sin,PI}=Math;
const climb=2.12, reach=21-1.54*climb, rise=climb*.55/.46;
const turn=2*PI/256, track=[0];
for(let i=0;i<256;i++){
  const a=(i+.5)*turn;
  track.push(track[i]+turn*Math.hypot(reach*cos(a),-4.145*sin(a)-rise*cos(a)));
}

function headingAt(distance){
  const d=distance-track[256]*Math.floor(distance/track[256]);
  let i=0;
  for(let half=128;half;half>>=1) if(track[i+half]<=d) i+=half;
  return turn*(i+(d-track[i])/(track[i+1]-track[i]));
}

function swift() {
  const shape=[],index=[];
  function pin(u,v,h,part) {
    shape.push(u,v,h,part);
    return shape.length/4-1;
  }
  const bill=pin(.574,0,.004,0);
  let prev;
  for(const [u,w,y,r] of [[.488,.079,.041,.077],[.362,.126,.064,.117],[.091,.153,.021,.136],[-.23,.097,.027,.098]]){
    const row=[];
    for(let k=0;k<6;k++) {
      const a=PI*k/3;
      row.push(pin(u,w*cos(a),y+r*sin(a),0));
    }
    for(let k=0;k<6;k++){
      const j=(k+1)%6;
      if(prev) index.push(prev[k],prev[j],row[k],row[k],prev[j],row[j]);
      else index.push(bill,row[j],row[k]);
    }
    prev=row;
  }
  const rump=pin(-.49,0,.045,0);
  for(let k=0;k<6;k++) index.push(rump,prev[k],prev[(k+1)%6]);
  for(const s of [-1,1]){
    const face=(a,b,c)=>s>0 ? index.push(a,b,c) : index.push(a,c,b);
    let a=pin(.205,.046*s,.052,1), b=pin(-.26,.048*s,.025,1);
    for(const [v,x,z,h] of [[.272,.294,-.164,.089],[.539,.351,-.069,.141],[.786,.341,-.055,.169],[1.068,.233,-.125,.172],[1.327,.026,-.247,.142]]){
      const c=pin(x,v*s,h,1), d=pin(z,(v-.009)*s,h-.075,1);
      face(a,b,c);
      face(c,b,d);
      a=c;
      b=d;
    }
    face(a,b,pin(-.436,1.546*s,.079,1));
    const center=pin(-.269,0,.04,2),edge=pin(-.264,.053*s,.023,2);
    const fork=pin(-.562,0,.084,2), corner=pin(-.669,.152*s,.104,2);
    face(center,fork,edge);
    face(edge,fork,corner);
    face(fork,pin(-.872,.231*s,.156,2),corner);
  }
  return {shape,index};
}

const vertexShader=`
  attribute vec4 quill;
  varying vec4 local;
  varying vec3 lightNormal,sight;
  void main(){
    local=quill;
    lightNormal=normal;
    vec4 p=modelViewMatrix*vec4(position,1.);
    sight=normalize(transpose(mat3(modelViewMatrix))*(-p.xyz));
    gl_Position=projectionMatrix*p;
  }
`;

const fragmentShader=`
  varying vec4 local;
  varying vec3 lightNormal,sight;
  void main() {
    vec3 n=normalize(lightNormal);
    vec3 eye=normalize(sight);
    vec3 sun=normalize(vec3(-.86,.46,-.55));
    if(dot(n,eye)<0.) n=-n;
    float day=dot(n,sun);
    float width=abs(local.y);
    float x=local.x, h=local.z;
    vec3 iris=vec3(.018,.025,.049);
    float shaft=0.,tip=0.;
    if(local.w<.5) {
      float chest=(1.-smoothstep(-.012,.031,h+.024*x-.122*x*x+.014*cos(15.*x)))*smoothstep(-.198,-.013,x)*(1.-smoothstep(.411,.48,x));
      float rump=(1.-smoothstep(.049,.126,abs(x+.228-.16*h-.018*cos(width*68.))))*smoothstep(.005,.067,width+h*.46);
      float cornea=length(vec2(x-.401,(h-.083+.112*(x-.401))*1.132));
      iris=mix(iris,vec3(.695,.67,.608),max(chest,rump*.527));
      iris=mix(iris,vec3(.004,.004,.009),1.-smoothstep(.024,.037,cornea));
      iris+=vec3(.69,.58,.47)*(1.-smoothstep(.002,.009,length(vec2(x-.410,h-.094))));
      iris+=vec3(.13,.119,.11)*smoothstep(.133,.164,h);
      float bill=smoothstep(.483,.504,x);
      iris=mix(iris,mix(vec3(.018,.009,.007),vec3(.164,.132,.07),1.-smoothstep(.001,.011,abs(h-.018))),bill);
    } else {
      float reach=local.w<1.5 ? width : .36-x;
      float radius=max(0.,width-.647);
      float edge=1.-smoothstep(.013,.074,abs(x-.357+.97*radius*radius));
      float primaries=9.4*(width+x*(.308+width*.53)+.35*x*x);
      float quills=primaries+.064*sin(primaries*4.29);
      float vane=local.w<1.5 ? quills : local.y*15./(.051-x);
      float comb=smoothstep(.282,.496,abs(fract(vane)-.5))*(1.-smoothstep(.127,.49,fwidth(vane)));
      tip=smoothstep(.466,1.37,reach);
      shaft=comb*(.19+.66*tip);
      float web=.113*sin(4.06*vane)*tip*(1.-smoothstep(.092,.41,fwidth(vane)));
      iris=mix(vec3(.023,.037,.078),vec3(.094,.084,.103),tip)*(1.-.461*shaft+web);
      float silk=smoothstep(-.075,.012,x-.115+.27*radius+.032*cos(width*11.)+.031*comb);
      float bar=smoothstep(-.027,.022,.145-.35*radius-x+.014*sin(6.28*vane));
      iris+=vec3(.014,.037,.05)*silk+vec3(.056,.09,.14)*edge;
      iris+=vec3(.114,.097,.063)*comb*bar*max(.014,.38*(.66+.34*cos(2.38*vane)));
      iris+=vec3(.04,.037,.027)*smoothstep(.22,.44,width)*(1.-smoothstep(.53,.83,width))*bar;
      iris*=.76+.242*smoothstep(-.151,.172,x);
    }
    vec3 sky=vec3(.39,.53,.82)*(.76+.24*n.y);
    vec3 sand=vec3(.86,.38,.184)*(.59-.50*n.y);
    vec3 halfLight=eye+sun;
    float sheen=pow(max(0.,dot(n,halfLight)*inversesqrt(max(.00001,dot(halfLight,halfLight)))),14.);
    float edge=pow(max(0.,1.-dot(n,eye)),2.);
    vec3 lit=iris*(sky+sand+vec3(2.46,1.44,.68)*max(0.,day));
    lit+=vec3(.70,.47,.22)*(.26*edge+.41*sheen+.064*tip)*(1.-shaft);
    lit+=vec3(.36,.19,.09)*(tip*.75+.09)*max(-day,0.);
    gl_FragColor=vec4(lit,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

let surfaceNormals;
export function installFlightNormals(compute){
  surfaceNormals=compute;
}

function flightNormals(THREE,geometry) {
  const points=geometry.attributes.position.array, indices=geometry.index.array;
  const normals=new THREE.BufferAttribute(new Float32Array(points.length),3);
  geometry.setAttribute('normal',normals);
  const n=normals.array;
  return ()=>{
    if(surfaceNormals?.(points,indices,n)){
      normals.needsUpdate=true;
      return;
    }
    n.fill(0);
    for(let i=0;i<indices.length;i+=3){
      const a=indices[i]*3,b=indices[i+1]*3,c=indices[i+2]*3;
      const ux=points[c]-points[b],uy=points[c+1]-points[b+1],uz=points[c+2]-points[b+2];
      const vx=points[a]-points[b],vy=points[a+1]-points[b+1],vz=points[a+2]-points[b+2];
      const x=uy*vz-uz*vy,y=uz*vx-ux*vz,z=ux*vy-uy*vx;
      n[a]+=x; n[a+1]+=y; n[a+2]+=z;
      n[b]+=x; n[b+1]+=y; n[b+2]+=z;
      n[c]+=x; n[c+1]+=y; n[c+2]+=z;
    }
    for(let i=0;i<n.length;i+=3){
      const x=n[i],y=n[i+1],z=n[i+2],s=1/(Math.sqrt(x*x+y*y+z*z)||1);
      n[i]=x*s; n[i+1]=y*s; n[i+2]=z*s;
    }
    normals.needsUpdate=true;
  };
}

export function flock(THREE,kit) {
  const geometry = new THREE.BufferGeometry();
  const {shape,index}=swift();
  const count=7, stride=shape.length/4;
  const position=new THREE.BufferAttribute(new Float32Array(count*stride*3),3);
  const quills=new Float32Array(count*shape.length), indices=[];
  for(let i=0;i<count;i++){
    quills.set(shape,i*shape.length);
    for(const n of index) indices.push(n+i*stride);
  }
  geometry.setAttribute('position',position);
  geometry.setAttribute('quill',new THREE.BufferAttribute(quills,4));
  geometry.setIndex(indices);
  const faceNormals=flightNormals(THREE,geometry);
  function add(name,material){
    const mesh=new THREE.Mesh(geometry,material);
    mesh.name=name;
    mesh.frustumCulled=false;
    mesh.userData.light=true;
    mesh.raycast=()=>{};
    kit.root.add(mesh);
    return mesh;
  }
  add('Soaring swifts',new THREE.ShaderMaterial({vertexShader,fragmentShader,side:THREE.DoubleSide}));
  const shadows=add('Swift shadows',new THREE.MeshBasicMaterial({
    color:0x512234,side:THREE.DoubleSide,transparent:true,opacity:.31,depthWrite:false,forceSinglePass:true,
  }));
  shadows.matrixAutoUpdate=false;
  shadows.matrix.set(1,.86/.46,0,0, 0,.0001,0,-.019, 0,.55/.46,1,0, 0,0,0,1);
  kit.tick(t=>{
    for(let i=0;i<count;i++){
      const a=headingAt(t*3.54-i*4.39+.198*sin(2*PI*i/7+.51)+.49*sin(t*.885));
      const thermal=climb*(1+sin(a));
      const x=-23.829+21*sin(a)-thermal*1.54;
      const y=15.29+.71*cos(2*a+i*.51)+1.72*cos(i*3.063)+.23*sin(3*i+t*1.18)+thermal;
      const z=-23.034+4.145*cos(a)+.2*cos(i*2.44)+.36*sin(a+i)-thermal*.55/.46;
      const flutter=THREE.MathUtils.smoothstep(cos(t*1.87+i),.01,.97);
      const beat=t*(18.3+.39*i)+i*4.3;
      const heading=Math.atan2(-4.145*sin(a)-rise*cos(a)+.36*cos(a+i),reach*cos(a));
      const forward=cos(heading),side=sin(heading);
      const bank=.819*side*side+.152*cos(a*3+i);
      const up=cos(bank),lean=sin(bank);
      const stroke=.468*sin(beat)*flutter;
      const wrist=.263*sin(beat-1.12)*flutter;
      const c=cos(stroke),s=sin(stroke);
      const cw=cos(wrist),sw=sin(wrist);
      const fan=.89+.21*side*side+.119*cos(a*6+i);
      const bend=.101-.097*cos(beat-.91),tilt=.075*flutter*sin(beat-.13)+.103*sin(3*a+i);
      const p=position.array;
      for(let j=0;j<stride;j++){
        const k=j*4;
        let u=shape[k],v=shape[k+1],h=shape[k+2];
        if(shape[k+3]===1){
          const sign=Math.sign(v);
          let reach=Math.abs(v);
          if(reach>.62){
            const d=reach-.59;
            u-=d*flutter*bend;
            reach=.59+cw*d-sw*(h-.11);
            h=.11+sw*d+cw*(h-.11);
          }
          const wing=reach-.05;
          v=sign*(.05+c*wing-s*(h-.062));
          h=.062+s*wing+c*(h-.062);
        }else if(shape[k+3]===2){
          v*=fan;
          h+=(u+.262)*tilt;
        }
        const w=v*up-h*lean;
        const at=3*(i*stride+j);
        p[at]=x+u*forward-w*side;
        p[at+1]=y+v*lean+h*up;
        p[at+2]=z+u*side+w*forward;
      }
    }
    position.needsUpdate=true;
    faceNormals();
  });
}
