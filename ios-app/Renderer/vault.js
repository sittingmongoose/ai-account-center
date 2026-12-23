import * as THREE from 'three';

const corners=[[-39,-26],[39,-26],[45,-20],[45,20],[39,26],[-39,26],[-45,20],[-45,-20]];
const tau=2*Math.PI;
const length=138;

function passage(add) {
  for(let i=0;i<8;i++) {
    const [x0,y0]=corners[i], [x1,y1]=corners[(i+1)%8];
    const heading=Math.atan2(y1-y0,x1-x0), span=Math.hypot(x1-x0,y1-y0);
    const c=Math.cos(heading), s=Math.sin(heading);
    const x=(x0+x1)*.5, y=(y0+y1)*.5;
    function trim(inset,z,w,d,paint,along=0,l=span+1) {
      add(new THREE.BoxGeometry(l,w,d).rotateZ(heading),paint+8,
        x-s*inset+c*along,y+c*inset+s*along,z);
    }
    trim(-.54,-length*.5-.2,1.15,length-.4,0);
    const diagonal=i%2===1;
    for (const z of [-2.42,-21,-53,-92,-134]) {
      const mouth=z>-5;
      trim(.5,z,1.14,3.28,1);
      trim(1.03,z+.66,.47,1.19,1);
      trim(.33,z+1.68,.44,.44,1);
      if(diagonal) {
        trim(1.3,z+.54,.42,1.24,mouth?3:2,0,3.5);
      } else {
        for(const side of [-1,1]){
          const end=(.5*span-3.1)*side;
          trim(1.12,z+.66,.88,1.39,1,end,4.1);
          trim(1.39,z+1.44,.51,.44,mouth?4:3,end,2.49);
        }
      }
    }
    for(const side of [-1,1]){
      const edge=side*(span*.5-2.1);
      trim(.28,-length*.5,.68,length-.1,1,edge,1.12);
      trim(.64,-length*.5,.43,length-.1,diagonal?3:2,edge,.49);
    }
    if(!diagonal) {
      for(let j=1;j<12;j++){
        const station=span/12*(j-6);
        trim(.15,-length*.5,.47,length-.2,1,station,.41);
        trim(1.38,-1.44,.41,.77,j%3===0?2:1,station,j%3===0?.86:.39);
      }
    }
  }
}

function heavens(add) {
  add(new THREE.BoxGeometry(92,55,1),5,0,0,-length-.3);
  for (const [r,size,paint] of [[24,.65,1],[23.65,.39,2],[22,.16,3],[19.1,.23,2],[11.8,.13,2],[6,.28,4]]) {
    add(new THREE.TorusGeometry(r,size,8,104),paint,0,1,-length+1);
  }
  for(let i=0;i<72;i++){
    const angle=i*tau/72, major=i%6===0;
    const r=major?20.3:20.7;
    add(new THREE.BoxGeometry(major?1.42:.59,major?.48:.13,.46).rotateZ(angle),
      major?4:2,r*Math.cos(angle),1+r*Math.sin(angle),-length+1.6);
    if(major){
      add(new THREE.CylinderGeometry(.13,1.09,4.72,5).rotateZ(angle-Math.PI*.5),
        2,15.15*Math.cos(angle),1+15.15*Math.sin(angle),-length+1.35);
    }
  }
  add(new THREE.SphereGeometry(4.76,40,24),4,0,1,-length+2);
  add(new THREE.SphereGeometry(7.16,60,40),6,24,7,-44);
  for(const [r,s,f] of [[8.93,.19,2],[9.64,.46,2],[10.19,.21,4],[10.76,.15,2],[11.94,.53,2],[12.74,.11,4]]){
    add(new THREE.TorusGeometry(r,s,8,112).rotateX(1.25).rotateZ(.45),f,24,7,-44,-44);
  }
  add(new THREE.SphereGeometry(5.54,54,32),7,-24,6,-83);
  add(new THREE.SphereGeometry(1.87,28,16),6,-16,12,-88);
  add(new THREE.SphereGeometry(1.23,28,16),7,36,1,-36);
}

export function vault({add,geometry}) {
  passage(add);
  heavens((part,finish,x,y,z,plane)=>add(part,finish,x,y,z,plane ?? (finish<5.5?-length:z)));
  const material=new THREE.ShaderMaterial({
    uniforms:{grade:{value:0},viewer:{value:new THREE.Vector3()}},
    vertexShader:`
      attribute float finish,station;
      uniform float grade;
      varying vec3 p,n;
      varying float material;
      void main(){
        p=position;
        n=normal;
        material=finish;
        vec3 physical=position+vec3(0.,.81*station*grade,-.19*station);
        gl_Position=projectionMatrix*modelViewMatrix*vec4(physical,1.);
      }
    `,
    fragmentShader:`
      varying vec3 p,n;
      varying float material;
      uniform vec3 viewer;
      float hash(vec2 p) {
        vec3 q=fract(vec3(p.xyx)*vec3(.1337,.1313,.1177));
        q+=dot(q,q.yzx+23.238);
        return fract((q.x+q.y)*q.z);
      }
      float grain(vec2 uv){
        vec2 b=floor(uv), t=fract(uv);
        t=t*t*(3.-2.*t);
        return mix(mix(hash(b),hash(b+vec2(1.,0.)),t.x),
                   mix(hash(b+vec2(0.,1.)),hash(b+vec2(1.)),t.x),t.y);
      }
      void main(){
        float paint=material>7.5 ? material-8. : material;
        vec3 N=normalize(n), V=normalize(viewer-p);
        vec3 key=normalize(vec3(-.92,.68,.42));
        float sun=dot(N,key), facing=clamp(dot(N,V),0.,1.);
        vec3 R=reflect(-V,N);
        float rim=pow(1.-facing,3.);
        float d=-p.z;
        vec3 blue=vec3(.025,.22,.32);
        vec3 brass=vec3(.97,.51,.18);
        float fall=exp(-.0115*d);
        float cove=max(.0,1.-abs(p.y)*.036)*max(.0,1.-abs(p.x)*.02);
        float rail=exp(-.18*min(min(abs(d-21.),abs(d-53.)),min(abs(d-92.),abs(d-134.))));
        float soft=.22+.78*max(0.,sun);
        float gloss=pow(max(0.,dot(R,key)),18.);
        float streak=smoothstep(.84,.98,abs(R.y-.08*R.x));
        float glint=.5+.5*sin(.108*p.x+.094*p.y);
        vec3 color=vec3(.006,.023,.052)*(.6+soft)+blue*(.2*rail+.31*rim+.53*cove);
        if (paint>.5) color=vec3(.015,.046,.072)*soft+blue*(.38*rim+.24*rail)+brass*.06*glint;
        if (paint>1.5) color=brass*(.076+.26*soft+.18*glint+.24*gloss)+vec3(1.,.75,.46)*(.096*rim+.082*streak);
        if (paint>2.5) color=vec3(.008,.53,.81);
        if (paint>3.5) color=vec3(.79,.36,.087)*(.52+.49*soft);
        if (material>7.5) color*=(.31+.45*exp(-.056*d))*(.24+.76*smoothstep(1.,16.,d));
        color*=.34+.66*fall;
        if (paint>4.5) {
          vec2 st=p.xy;
          vec2 seed=floor(st*.34);
          vec2 point=fract(st*.34)-.15-.7*vec2(hash(seed),hash(seed+74.));
          float radius=length(point);
          float l=length(p.xy-vec2(0.,1.));
          float stars=smoothstep(.50,.99,hash(seed+41.))*exp(-650.*radius*radius);
          float haze=grain(st*.075)+.47*grain(st*.22);
          color=vec3(.004,.01,.03)+blue*haze*.16+vec3(.33,.67,1.)*stars;
          color+=brass*(.71*exp(-.16*l)+.075*exp(-abs(l-21.)*.9));
          color+=blue*.22*exp(-abs(l-14.)*.18);
        }
        if (paint>5.5) {
          float latitude=dot(N,normalize(vec3(-.44,.9,.06)));
          vec2 uv=N.xy+N.z*vec2(.24,.07);
          float cloud=grain(uv*5.)+.38*grain(uv*14.)+.19*grain(uv*38.);
          float folds=latitude+.029*cloud+.012*sin(17.*N.x);
          float bands=.54+.22*sin(21.*folds)+.16*cos(57.*folds)+.14*cloud;
          vec3 stone=mix(vec3(.25,.027,.014),vec3(.99,.55,.22),bands);
          vec3 air=vec3(1.,.29,.058);
          if(paint>6.5) {
            stone=mix(vec3(.035,.093,.16),vec3(.61,.77,.81),smoothstep(.38,1.16,cloud));
            air=vec3(.092,.53,.83);
          }
          float lit=smoothstep(-.21,.49,sun);
          color=stone*(.052+.86*lit*(.44+.56*max(sun,0.)))+blue*(.016+.12*max(-sun,0.));
          color+=air*(.11+.72*lit)*pow(1.-facing,2.);
          color+=.08*gloss;
        }
        float separation=smoothstep(8.,126.,d);
        color=mix(color,vec3(.004,.015,.03)+color*vec3(.41,.54,.61),separation);
        gl_FragColor=vec4(color,1.);
      }
    `,
  });
  return new THREE.Mesh(geometry(),material);
}
