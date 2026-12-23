const waterShader={
  declarations:'uniform sampler2D waves;',
  motion:`
    float arc=mark.y*(1.-mark.y);
    float churn=sin(seconds*3.4+mark.z*18.-mark.y*13.);
    p.z+=.29*churn*arc;
    p.x+=.17*sin(mark.z*14.+seconds*2.1)*arc;
  `,
  shade:`
    float t=mark.y;
    float u=mark.x;
    float clock=seconds*(.78+.35*mark.z)+mark.z;
    vec2 flow=vec2((u-.5)*mark.w*.18+mark.z,(t-clock)*.093);
    vec2 surf=p.xz*.28+vec2(.03,-.22)*seconds;
    vec2 uv=mark.w>0. ? flow : surf;
    vec3 ripple=texture2D(waves,uv).rgb-.5;
    vec2 lace=texture2D(waves,uv*vec2(1.82,1.37)+vec2(.017,.12)*seconds).rg-.5;
    vec3 color;
    float alpha;
    if(mark.w>0.){
      float bend=.055*sin(5.*t+8.*mark.z+seconds)+.19*ripple.b;
      float axis=u+bend;
      float edge=min(axis,1.-axis);
      float rim=smoothstep(-.02,.24,edge+.14*lace.x);
      float strand=axis*mark.w*12.+16.*mark.z+.71*sin(8.*axis+mark.z)+2.*ripple.x;
      float veil=.5+.5*cos(strand);
      float thread=pow(veil,4.)*(1.-smoothstep(1.4,4.8,fwidth(strand)));
      float silk=smoothstep(.14,.94,.31+.34*veil+1.42*ripple.g+.62*lace.y);
      float crash=smoothstep(.79,1.,t)*(.59+lace.x)+.43*(1.-smoothstep(.0,.16,t));
      float glint=thread*smoothstep(-.04,.3,ripple.b+.62*lace.y);
      float jet=min(1.,.21+.49*silk+.19*thread+.44*crash);
      color=mix(vec3(.038,.146,.187),vec3(.74,.97,1.08),jet);
      color+=vec3(.54,.48,.33)*glint+fire*.092*veil;
      alpha=rim*(.17+.34*silk+.27*thread+.18*crash+.13*glint);
    } else {
      float ring=.5+.5*cos(t*18.-seconds*4.+ripple.r*6.);
      float foam=smoothstep(.14,.84,ripple.g+lace.x+.33*ring+.46*(1.-t));
      color=mix(vec3(.029,.19,.214),vec3(.85,1.1,1.16),foam);
      alpha=(1.-smoothstep(.13,.96,t+.22*ripple.r))*(.14+.56*foam);
    }
    gl_FragColor=vec4(color+vec3(.32,.42,.49)*flash,alpha*reveal);
  `,
};

const mistShader={
  declarations:'',
  motion:`
    float age=fract(seconds*mark.w+mark.z);
    float vapor=step(.61,mark.y);
    p.x+=age*mark.x;
    p.z+=age*(.39+mark.y);
    p.y+=mix(4.*age*(1.-age),age,vapor)*(.34+mark.y*2.3);
    gl_PointSize=(1.7+vapor*(6.+age*19.))*clamp(93./length(eye-p),.5,1.65);
    mark.x=sin(age*3.14159);
    mark.y=vapor;
  `,
  shade:`
    vec2 delta=gl_PointCoord-.5;
    float alpha=pow(max(0.,1.-4.*dot(delta,delta)),2.)*mark.x;
    vec3 color=vec3(.68,.92,1.04)+fire*.084+flash*.43;
    gl_FragColor=vec4(color,alpha*mix(.72,.081,mark.y)*reveal);
  `,
};

export function cascades(water,mist,random,shelf) {
  function chute(center,width,tier,drift,throwDepth,braid=false) {
    const phase=random();
    const columns=Math.ceil(2+width*3);
    const fan=.8+.67*random();
    const twist=.24*Math.sin(phase*15);
    water.grid(columns,tier===1 ? 7 : 9,(u,t)=>{
      const x=center+width*(u-.5);
      const [,top,lip]=shelf(x,tier);
      const end=center+drift+(u-.5)*width*fan;
      const [,base,toe]=shelf(end,tier-1);
      const arc=t*(1-t);
      const pleat=Math.sin(u*9+phase*14);
      const h=top+.28-(top-base+.16)*t*t+arc*(.52*pleat-.84*u);
      const z=lip-.4+(toe-lip+.54)*t+arc*(throwDepth+.69*pleat);
      return water.point([x+(end-x)*t+arc*(twist+pleat*.23),h,z],u,t,phase,width);
    });
    if (braid) return;
    const cx=center+drift;
    const sea=tier===1;
    const spread=.24+width*.63;
    water.disc(10,2,(u,t)=>{
      const a=u*2*Math.PI;
      const r=t*(.89+.16*Math.cos(5*a+phase));
      const x=cx+Math.cos(a)*r*spread;
      const [,y,z]=shelf(x,tier-1);
      const depth=sea ? 1.37+width*.69 : .78;
      return water.point([x,y+.14+.19*(1-t),z+.24+Math.sin(a)*r*depth],u,t,phase,-1);
    });
    for (let i=0;i<(sea ? 61:24);i++) {
      const x=cx+(random()-.5)*width*fan;
      const [,y,z]=shelf(x,tier-1);
      mist.point([x,y+.17,z+.17+random()*.55],random()*3-1.8,random(),random(),.41+random()*.78);
    }
  }
  for (const stream of [
    [21.44,.53,3,-.31,.9],[23.72,1.98,3,-.68,1.53],[24.93,.29,3,-.21,2.7],
    [26.63,1.13,3,-.24,.78],[28.56,1.48,3,.35,1.4],[30.4,.34,3,.14,2.2],
    [21.13,.36,2,.22,1.3],[22.52,.83,2,-.47,1.67],[23.56,1.1,2,-.1,2.35],
    [25.94,1.44,2,.54,2.18],[26.95,.49,2,.44,1.23],[28.97,1.09,2,.21,.46],
    [30.54,.26,2,.12,1.2],[21.56,.78,1,-.51,.65],[22.37,.64,1,-.1,2.04],
    [23.61,1.32,1,.36,1.3],[25.88,.61,1,-.34,1.6],[26.75,1.34,1,.28,.84],
    [28.81,.78,1,-.53,1.33],[29.51,.39,1,-.03,.7],[30.64,.51,1,.32,2.34],
  ]) chute(...stream);
  for (const [x,width,tier,drift,depth] of [
    [23.67,.48,3,-.94,4.12],[28.39,.37,3,.63,3.5],[23.51,.31,2,-.52,4.31],
    [26.19,.43,2,.29,4.62],[28.98,.32,2,.53,3.03],[26.55,.39,1,.71,3.9],
  ]) chute(x,width,tier,drift,depth,true);
  return {water:waterShader,mist:mistShader};
}
