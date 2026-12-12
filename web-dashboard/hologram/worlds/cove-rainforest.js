import { foliageMap } from './cove-rainforest-map.js';

const shader={
  declarations:'uniform sampler2D foliage;',
  motion:`
    float wind=sin(.89*seconds+p.x*.42)+.41*sin(seconds*2.17+p.z*.57+mark.z);
    p.x+=.083*wind*mark.y;
    p.y+=.048*mark.y*sin(2.2*seconds+p.x*.67+mark.z);
  `,
  shade:`
    float gap=smoothstep(.05,.87,sunlit);
    float species=floor(mark.w+.5);
    vec2 tile=vec2(mod(species,2.),floor(species*.5));
    vec2 uv=.5*(tile+vec2(.5+.49*mark.x,.01+mark.y*.98));
    vec4 leaf=texture2D(foliage,uv);
    vec3 face=normalize(cross(dFdx(p),dFdy(p)));
    if(mark.w<0.){
      float band=.5+.5*sin(p.y*32.+p.x*4.);
      float edge=max(dot(face,sun),0.);
      vec3 trunk=vec3(.094,.044,.018)*(.29+.42*band);
      trunk+=vec3(.96,.49,.088)*edge*(.21+.88*gap)*(.47+.53*band);
      gl_FragColor=vec4(trunk*reveal,1.);
    } else {
      float coverage=species==3. ? .23 : species==0. ? .36 : .49;
      if(leaf.a<coverage) discard;
      vec3 pigment=leaf.rgb/leaf.a;
      vec3 N=normalize(face+vec3(pigment.gb-.5,.08)*1.51);
      float light=dot(N,sun);
      float glow=1.-min(1.,abs(dot(view,N)));
      float tint=fract(mark.z);
      float tip=smoothstep(.04,.9,mark.y);
      float sky=max(0.,N.y);
      float palm=1.-step(.5,species);
      float root=step(2.5,species);
      float spread=.5+.5*sin(p.x*1.46+p.z*.97+sin(p.y*2.2));
      float edge=smoothstep(.6,.96,abs(mark.x));
      float leafLight=(.23+.77*tip)*(.29+pigment.r)*(.62+.38*spread);
      float beam=.09+.91*gap;
      float back=max(0.,-light);
      vec3 green=mix(vec3(.004,.042,.015),vec3(.091,.206,.009),tint*tint);
      vec3 color=green*leafLight*(vec3(.36,.67,.59)+vec3(1.34,1.27,.31)*sky);
      color+=vec3(.11,.171,.003)*leafLight*abs(light)*(.19+beam)*(.26+tint);
      float sunward=max(0.,light);
      float crown=.43*glow*glow+.29*edge+.37*sunward+.25*back*back;
      float radiance=crown*leafLight*beam*(.51+.91*tint+.62*palm);
      color+=vec3(1.36,.89,.049)*radiance;
      color*=1.-.57*root;
      float bounce=max(0.,dot(N,normalize(vec3(-p.x,4.-p.y,-31.-p.z))));
      color+=fire*.074*leafLight*bounce*(.27+glow);
      color+=vec3(.18,.27,.38)*flash*leafLight*(.07+.47*sky+.54*glow*glow)*(.18+beam);
      color=mix(color,vec3(.138,.104,.092),.091*smoothstep(24.,45.,-p.z));
      gl_FragColor=vec4(color*reveal,1.);
    }
  `,
};

export function rainforest(forest,random,kit) {
  const maps={foliage:foliageMap(kit,{})};
  const ledges=[];
  function crown([x,y,z],size,hanging) {
    const phase=random()*6.28;
    const hue=random()*.54;
    const radius=Math.min(size,(Math.abs(x)-16.45)*.84);
    for (let i=0;i<7;i++) {
      const a=phase+i*2.4, c=Math.cos(a), s=Math.sin(a);
      const vine=hanging && i===0;
      const tile=vine ? 3 : i===1 ? 2 : 1;
      const span=radius*(vine ? .51 : .61+.49*random());
      const height=radius*(vine ? -.91-1.69*random() : .29+.63*random());
      const width=radius*(vine ? .19+.24*random() : .46+.24*random());
      const twist=random()-.5;
      const color=hue+.45*random()+i;
      const steps=vine ? 3 : i===1 ? 2 : 1;
      for (let j=0;j<=steps;j++) {
        const t=j/steps;
        const reach=span*t*(1.35-.35*t);
        for (const edge of [-1,1]) {
          const w=edge*width*(vine ? 1.25-.99*t : 1.02-.28*t);
          const p=vine
            ? [x+w+.19*t*c+.14*Math.sin(6*t)*s,y+.18+t*height,z+.12+span*t*(2.-t)]
            : [x+reach*c-w*s,y-.21+height*t+1.62*radius*t*(1-t)+w*twist,z+reach*s+w*c];
          const k=forest.point(p,edge,t,color,tile);
          if (j && edge===1) forest.quad(k-3,k-2,k-1,k);
        }
      }
    }
  }
  function palm([x,y,z],h,lean) {
    for (let j=0;j<=4;j++) {
      const t=j/4, r=h*(.035-.017*t);
      for (let i=0;i<5;i++) {
        const a=i*2*Math.PI/5;
        const k=forest.point([x+lean*t*(1.6-.6*t)+r*Math.cos(a),y+h*t-.24,z+r*Math.sin(a)],0,t,0,-1);
        const next=k+(i===4 ? -4:1);
        if (j) forest.quad(k-5,k,next-5,next);
      }
    }
    const phase=random()*6.28;
    for (let i=0;i<13;i++) {
      const rank=i/13;
      const a=phase+2.4*i+random()*.32, c=Math.cos(a), s=Math.sin(a);
      const tint=.42+.56*random();
      const span=Math.min(h*(.67+.18*random()-.27*rank**3),.94*(Math.abs(x+lean)-16.35));
      const roll=.68*Math.cos(a+phase);
      const lift=.51+.64*rank+.16*random();
      for (let j=0;j<=4;j++) {
        const t=j/4, reach=span*t;
        const height=y+h*(1+t*(lift-.94*t))-.24;
        for (const edge of [-1,1]) {
          const w=span*.23*edge*(1.05-.35*t);
          const k=forest.point([x+lean+c*reach-s*w,height+w*roll,z+s*reach+c*w],edge,t,tint,0);
          if (j && edge===1) forest.quad(k-3,k-2,k-1,k);
        }
      }
    }
  }
  function understory() {
    for (const [point,size] of ledges) crown(point,size,true);
  }
  return {shader,maps,crown,palm,ledges,understory};
}
