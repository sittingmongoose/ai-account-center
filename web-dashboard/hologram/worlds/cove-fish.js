export function populateSchools(mesh,random) {
  const routes=[];
  const {point,band,cap,indices}=mesh;
  for(const side of [-1,1]) {
    for(let school=0;school<3;school++) {
      const species=(school+(side<0?1:0))%3;
      const arc=[.337,.824,1.293][school]*side;
      const speed=(.345+school*.031+random()*.036)*(side<0?-1:1);
      const phase=random()*Math.PI*2;
      for(let i=0;i<5;i++) {
        const offset=phase-(i*.78+random()*.16)*Math.sign(speed);
        const size=(i===0?2.12:1.46+random()*.39)*(species===2?.96:1);
        const height=[.148,.254,.231][species];
        function vertex(x,y,z,fin=0) {
          routes.push(arc,speed,offset,(i%2?-.45:.45)+i*.022);
          return point(x*size,y*size,z*size*1.21,species,x,y/height,fin);
        }
        let last;
        const nose=vertex(.49,-.033,0);
        for(const [x,r,w,lift] of [[.435,.36,.36,-.02],[.33,.76,.74,0],[.19,.98,.97,.012],
          [.04,1,1,.015],[-.135,.82,.82,.009],[-.27,.44,.42,0],[-.365,.16,.23,0]]) {
          let start;
          for(let j=0;j<8;j++) {
            const a=j*Math.PI/4;
            const k=vertex(x,lift+height*r*Math.cos(a),.098*w*Math.sin(a));
            if(!j) start=k;
          }
          if(last===undefined) {
            for(let k=0;k<8;k++) indices.push(nose,start+k,start+(k+1)%8);
          }
          else band(last,start,8);
          last=start;
        }
        cap(last,vertex(-.39,0,0),8);
        function sail(origin,edge,type) {
          const hub=vertex(...origin,type);
          let prev;
          for(const pt of edge) {
            const k=vertex(...pt,type);
            if(prev!==undefined) indices.push(hub,prev,k);
            prev=k;
          }
        }
        const tail=species===0?.163:.201;
        sail([-.336,0,0],[[-.345,.027,0],[-.585,tail,0],[-.526,tail*.53,0],[-.434,0,0],
          [-.526,-tail*.53,0],[-.585,-tail,0],[-.345,-.027,0]],1);
        for(const s of [-1,1]) {
          const h=height*s;
          sail([-.05,h*.59,0],[[.24,h*.75,0],[.094,h*1.22,0],[-.092,h*1.27,0],
            [-.25,h*.99,0],[-.298,h*.56,0],[-.217,h*.31,0]],2);
          sail([.172,0,s*.088],[[.148,.04,s*.09],[-.01,.026,s*.192],
            [-.06,-.026,s*.225],[.024,-.093,s*.189],[.142,-.059,s*.082]],3);
          sail([.304,.009,s*.078],[[.222,height*.65,s*.067],[.154,height*.41,s*.101],
            [.137,-.016,s*.107],[.17,-height*.52,s*.084],[.246,-height*.62,s*.056]],4);
        }
      }
    }
  }
  return routes;
}

export const swim=`
  attribute vec4 route;
  void pose() {
    detail=mark;
    float t=seconds*route.y+route.z;
    float a=t+.107*sin(2.*t+.7)+.038*sin(3.*t);
    float front=step(1.,abs(route.x));
    float side=1.-step(.6,abs(route.x));
    float wide=step(.3,horizon);
    float lane=.151+.033*front-.047*side+.026*route.w;
    float theta=abs(route.x)+wide*side*.234+lane*sin(a);
    float reach=1.56+.87*route.w+wide*.91;
    float orbit=28.72-1.47*side+.64*front+wide*(16.4-2.35*side+5.6*front);
    float radius=orbit+reach*cos(a)+.122*sin(3.*a);
    vec2 radial=vec2(sign(route.x)*cos(theta),sin(theta));
    vec2 tangent=vec2(-sign(route.x)*sin(theta),cos(theta));
    vec2 velocity=radial*(-reach*sin(a)+.366*cos(3.*a))+tangent*(lane*radius*cos(a));
    float dive=2.*a+route.z;
    float depth=-1.036+.115*sin(dive)+.138*route.w;
    vec3 forward=sign(route.y)*normalize(vec3(velocity.x,.23*cos(dive),velocity.y));
    vec3 flank=normalize(cross(forward,vec3(0.,1.,0.)));
    vec3 up=cross(flank,forward);
    float roll=.23*sin(a+route.z)+.14*cos(2.*t);
    mat3 frame=mat3(forward,up*cos(roll)+flank*sin(roll),flank*cos(roll)-up*sin(roll));
    vec3 body=position;
    body.xz*=1.+.31*wide;
    float beat=seconds*(8.8+abs(route.y)*6.)+route.z*8.+.57*sin(3.*a);
    float flex=beat+mark.y*6.;
    float bend=1.-smoothstep(-.64,.19,mark.y);
    body.z+=(.225+.07*wide)*bend*bend*sin(flex);
    body.x+=.059*bend*bend*abs(sin(flex));
    if(mark.w==3.) {
      float reach=max(.17-mark.y,0.);
      body.y+=reach*.33*sin(beat*.57+sign(position.z)*.71);
      body.z+=sign(position.z)*reach*.29*cos(beat*.57);
    }
    if(mark.w==4.) body.z+=sign(position.z)*(.31-mark.y)*.044*(1.+sin(beat*.63));
    if(mark.w==2.) body.z+=.017*sin(flex)*smoothstep(.8,1.2,abs(mark.z));
    p=vec3(radial.x*radius,depth,radial.y*radius)+frame*body;
    n=frame*vec3(normal.x-.65*bend*sin(flex)*normal.z,normal.y*(1.+.31*wide),normal.z);
  }
`;

export const fishEye=.054;

export const scales=`
  vec3 albedo() {
    float x=detail.y,y=detail.z,fin=floor(detail.w+.5);
    vec3 ink=vec3(.006,.012,.046), gold=vec3(1.94,1.15,.038);
    vec3 pearl=vec3(1.17,1.43,1.27);
    vec3 c;
    if(detail.x<.5) {
      float line=y+.18*sin(8.*x);
      c=mix(vec3(.012,1.38,.88),vec3(.026,.087,.54),smoothstep(.04,.17,abs(line-.1)));
      c=mix(c,vec3(1.93,.23,.08),smoothstep(.53,.68,abs(line)));
      c+=vec3(.08,.58,.28)*smoothstep(.65,.97,sin(28.*line+8.*x));
    } else if(detail.x<1.5) {
      c=mix(vec3(.015,.52,1.97),vec3(.048,.058,1.35),smoothstep(-.77,.62,y));
      float saddle=abs(y-.41+.42*sin(7.*x+.83));
      c=mix(ink,c,smoothstep(.14,.24,saddle));
      if(x<-.29||fin==1.) c=gold;
    } else {
      c=mix(pearl,gold,smoothstep(.03,.7,y));
      float bar=cos(25.*(x+.036*y*y)-.35*y);
      c=mix(c,ink,smoothstep(.13,.47,bar));
      if(fin==1.) c=gold;
    }
    if(fin>0.&&fin<4.) {
      c=mix(c,gold,fin==3.?.61:.16);
      c*=.81+.16*cos(47.*x+12.*y);
      if(fin==2.) c=mix(c,ink,smoothstep(1.07,1.24,abs(y)));
    } else {
      float row=35.*x+2.*sin(y*14.);
      float glint=smoothstep(.43,.97,cos(row))*(1.-smoothstep(1.,3.2,fwidth(row)));
      c+=vec3(.11,.24,.27)*glint;
    }
    if(fin==4.) c*=mix(.38,1.,smoothstep(.143,.19,x));
    float d=length(vec2(x-.318,(y-.224)*(detail.x<.5?.155:.237)));
    if(d<${fishEye}) {
      c=mix(c,gold,1.-smoothstep(.041,${fishEye},d));
      c=mix(c,ink,1.-smoothstep(.026,.036,d));
      c+=vec3(1.8)*max(0.,1.-length(vec2(x-.329,(y-.27)*.22))*89.);
    }
    return c;
  }
`;
