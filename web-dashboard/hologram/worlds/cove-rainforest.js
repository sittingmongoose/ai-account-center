const shader={
  declarations:'uniform sampler2D foliage;',
  motion:`
    vec2 sw=vec2(sin(.82*seconds+p.x*.16+p.z*.11),cos(.74*seconds+p.z*.18-p.x*.13));
    float gs=.45*sin(1.48*seconds+p.x*.32+p.z*.26+mark.z),pm=step(mark.w,.5),tk=step(mark.w,-.5);
    float cr=pm*(tk*mark.y*mark.y+1.-tk),fl=(1.-tk)*mark.y*(.35+.65*mark.y);
    p.xz+=.045*cr*sw+vec2(.062,.038)*fl*(sw+gs);
    p.y+=.028*fl*sin(1.75*seconds+p.x*.42+mark.z);
  `,
  shade:`
    vec2 texel=mark.xy*vec2(.245,.49),dx=dFdx(texel),dy=dFdy(texel);
float gp=smoothstep(.06,.86,sunlit),bm=.1+.9*gp;
    vec3 vn=normalize(n+vec3(0,.0001,0)),c;
    vn*=dot(vn,view)<0.?-1.:1.;
    if(mark.w<0.){
      float rb=smoothstep(.52,.82,fract(p.y*1.71+.08*sin(p.x*5.+p.z*5.))),ba=.48+.52*smoothstep(0.,2.,p.y);
      c=(vec3(.11,.064,.044)*(.18+.36*rb+.22*max(vn.y,0.))*(.56+.62*gp)+vec3(1.18,.68,.12)*max(dot(vn,sun),0.)*(.52+.5*rb)*bm)*ba+vec3(.032,.046,.082)*pow(1.-clamp(dot(view,vn),0.,1.),2.);
    }else{
      float sp=floor(mark.w+.5);
      vec2 uv=.5*(vec2(mod(sp,2.),floor(sp*.5))+vec2(.5+.49*mark.x,.01+mark.y*.98));
      vec4 lf=textureGrad(foliage,uv,dx,dy);
      float lod=clamp(log2(max(length((abs(dx)+abs(dy))*512.),1.)),0.,4.),ct=sp>2.5?.24:sp<.5?.34:.4;
      if(lf.a<mix(ct,ct*.48,lod*.25))discard;
      float pm=1.-step(.5,sp),fn=step(1.5,sp)*(1.-step(2.5,sp)),rt=step(2.5,sp),tp=smoothstep(.04,.92,mark.y);
      vec3 N=normalize(mix(vn,normalize(vec3(-sign(p.x)*.28+mark.x*.42,.82+.34*tp,.32-.18*rt)),mix(.56,.34,pm))+vec3(lf.g-.5,.14*(lf.r-.5),lf.b-.5)*(.95-.16*lod));
      float lt=dot(N,sun),sw=max(0.,lt),bk=max(0.,-lt),sk=.24+.76*max(0.,N.y),rm=pow(1.-clamp(dot(view,N),0.,1.),2.2);
      float gl=pow(max(0.,dot(N,normalize(view+sun))),22.)*(.35+.65*lf.r),tn=fract(mark.z),ao=(.3+.7*tp)*(.28+.82*lf.r)*(.76+.24*sin(p.x*.9+p.z*.7+p.y*.6));
      c=mix(mix(vec3(.012,.075,.028),vec3(.067,.175,.015),tn),vec3(.05,.165,.01),.28*pm+.22*fn)*ao*(mix(vec3(.06,.17,.205),vec3(.18,.26,.37),sk)*(.55+.45*gp)+vec3(1.18,.84,.24)*sw*bm);
      c+=(vec3(.5,.54,.047)*(bk*bk*.68+pow(clamp(dot(-view,sun),0.,1.),2.)*.42)*(.35+.65*tp)*(.65+.55*tn+.45*pm)+vec3(.86,.65,.062)*(.32*sw+.26*rm*(.3+.7*tp))*(.55+.55*tn+.42*pm))*ao*bm+vec3(.95,.74,.32)*gl*(.14+.56*tp)*bm;
      c=(c*(1.-.38*rt))+(fire*.085*max(0.,dot(N,normalize(vec3(-p.x,4.-p.y,-31.-p.z))))*(.32+.68*rm)+vec3(.18,.26,.4)*flash*(.08+.46*sk+.52*rm)*(.2+.8*bm))*ao;
    }
    gl_FragColor=vec4(mix(c,vec3(.135,.098,.112),.11*smoothstep(24.,45.,-p.z))*reveal,1.);
  `,
};

export function rainforest(forest,random,foliage) {
  const maps={foliage};
  const ledges=[];
  function crown([x,y,z],size,hanging) {
    const phase=random()*6.28;
    const hue=random()*.54;
    const radius=Math.min(size,(Math.abs(x)-16.45)*.84);
    for (let i=0;i<7;i++) {
      const a=phase+i*2.4, c=Math.cos(a), s=Math.sin(a);
      const vine=hanging && i===0;
      const tile=vine ? 3 : i===1 ? 2 : 1;
      const span=radius*(vine ? .51 : .61+.46*random());
      const height=radius*(vine ? -.91-1.69*random() : .24+.5*random()+(i>3 ? .14 : 0));
      const width=radius*(vine ? .19+.24*random() : .46+.22*random());
      const twist=(random()-.5)*.68;
      const color=hue+.45*random()+i;
      const steps=vine ? 3 : i===1 ? 2 : 1;
      for (let j=0;j<=steps;j++) {
        const t=j/steps;
        const reach=span*t*(1.35-.35*t);
        for (const edge of [-1,1]) {
          const w=edge*width*(vine ? 1.25-.99*t : .78+.32*t-.18*t*t);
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
    const phase=random()*6.28;
    for (let j=0;j<=4;j++) {
      const t=j/4, r=h*(.035-.017*t);
      for (let i=0;i<5;i++) {
        const a=i*2*Math.PI/5;
        const k=forest.point([x+lean*t*(1.6-.6*t)+r*Math.cos(a),y+h*t-.24,z+r*Math.sin(a)],0,t,phase,-1);
        const next=k+(i===4 ? -4:1);
        if (j) forest.quad(k-5,k,next-5,next);
      }
    }
    for (let i=0;i<13;i++) {
      const rank=i/13;
      const a=phase+2.4*i+random()*.32, c=Math.cos(a), s=Math.sin(a);
      const tint=.34+.58*random();
      const span=Math.min(h*(.67+.18*random()-.27*rank**3),.94*(Math.abs(x+lean)-16.35));
      const roll=.58*Math.cos(a+phase);
      const lift=.48+.62*rank+.14*random();
      const droop=.96-.16*rank;
      for (let j=0;j<=4;j++) {
        const t=j/4, reach=span*t;
        const height=y+h*(1+t*(lift-droop*t))-.24;
        for (const edge of [-1,1]) {
          const w=span*.185*edge*(1.06-.24*t);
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
