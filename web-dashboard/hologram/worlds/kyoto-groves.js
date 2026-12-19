export function trees(){
  const s=512,{cos,sin,abs,min,max,PI}=Math,d=new Uint8Array(s*s*4);
  let seed=8352;
  const rnd=()=>(seed=seed*16807%2147483647)/2147483647;
  function put(k,r,g,b,a){
    const o=d[k+3]/255,na=a/255,q=o*(1-na),w=na+q;
    if(w<1e-4) return;
    d[k]=min(255,(r*na+d[k]*q)/w+.5);
    d[k+1]=min(255,(g*na+d[k+1]*q)/w+.5);
    d[k+2]=min(255,(b*na+d[k+2]*q)/w+.5);
    d[k+3]=max(d[k+3],a);
  }
  for(let t=0;t<2;t++){
    const lx=t*256;
    function ov(x,y,w,h,a,sh,g){
      const c=cos(a),sn=sin(a),R=Math.ceil(max(w,h))+1;
      for(let j=max(1,Math.floor(y-R));j<=min(253,y+R);j++) for(let i=max(2,Math.floor(x-R));i<=min(253,x+R);i++){
        const dx=i-x,dy=j-y,k=((dx*c+dy*sn)/w)**2+((dx*sn-dy*c)/h)**2;
        if(k<1) put((j*s+i+lx)*4,min(255,sh*(1-.46*k)),g,j,min(255,(1-k)*860));
      }
    }
    const br=(x,y,ex,ey,sz)=>ov((ex+x)*.5,(ey+y)*.5,Math.hypot(ex-x,ey-y)*.54,sz,Math.atan2(ey-y,ex-x),86,0);
    const stem=y=>128+y*(t?-.024:.032)+sin(y*.041+t)*1.7;
    for(let j=0;j<=10;j++) br(stem(j*20),j*20-1,stem(j*20+20),j*20+21,4.5-.33*j);
    for(let j=0;j<82;j++){
      const f=(j+rnd())/82,y=28+f*208,cx=stem(y),sg=j%2?1:-1;
      const x=cx+sg*(78*(1-f)**.88+3)*(.36+.76*rnd()),top=y+4+rnd()*11,mid=cx+.46*(x-cx);
      br(cx,y,mid,top-7,1.55);br(mid,top-7,x,top,.95);
      for(let k=0;k<7;k++){
        const p=rnd()*.82+.18,bx=cx+(x-cx)*p,by=top-8*rnd()+10*p,sz=8.5+rnd()*9.5;
        for(let m=0;m<13;m++){
          const ag=6.283*rnd(),r=sz*Math.sqrt(rnd()),px=bx+r*sin(ag),py=by+r*cos(ag)*.48;
          ov(px,py,2.1+rnd()*4.2,1.1+rnd()*2.3,-sg*.48,236*(.38+.42*f+.28*rnd()+.24*(py-by)/sz),96+159*rnd());
        }
      }
    }
  }
  for(const lx of [0,256]){
    function lobe(x,y,a,l,w,lt,th,hu){
      const c=cos(a),sn=sin(a),R=Math.ceil(l+w)+1;
      for(let v=max(4,Math.floor(y-R));v<=min(251,y+R);v++) for(let u=max(4,Math.floor(x-R));u<=min(251,x+R);u++){
        const p=((u-x)*c+(v-y)*sn)/l;
        if(p<0||p>1) continue;
        const q=((v-y)*c-(u-x)*sn)/w,b=th?sin(p**.76*PI):1-.42*p;
        const e=(b*(th?1+.09*sin(p*26)*sin(p*PI):1)-abs(q))*w;
        if(e<=0) continue;
        put(4*(lx+u+s*(v+256)),min(255,lt*(th?(abs(q)<.09?1.18:q<0?1.04:.82)*(.8+.24*p):1)),th?min(255,th*(.44+.56*p+.18*abs(q)/max(.06,b))):0,min(255,hu),min(255,e*320));
      }
    }
    const fl=lx?-1:1;
    for(let ps=0;ps<4;ps++){
      seed=162+lx*13+ps*409;
      for(let i=0;i<9;i++){
        const f=(i-4)/4,ang=PI*.5+f*1.32*fl+(rnd()-.5)*.14,rc=(188-abs(f)*18)*(.92+.14*rnd());
        const ax=128+f*30*fl,ay=20+abs(f)*10,ex=ax+cos(ang)*rc,ey=ay+sin(ang)*rc;
        if(!ps){ lobe(ax,ay,ang,rc*.62,1.45-.2*abs(f),48,0,22); continue; }
        const n=ps===1?8:ps===2?10:8;
        for(let j=0;j<n;j++){
          const t=.03+(j+.35*rnd())/n*.97,bx=ax+(ex-ax)*t+(rnd()-.5)*30,by=ay+(ey-ay)*t+(rnd()-.5)*26;
          const l=(ps===1?27+rnd()*10:ps===2?26+rnd()*10:22+rnd()*9)*(1-.07*abs(t-.45));
          const lt=ps===1?76+rnd()*46:ps===2?136+rnd()*58:196+rnd()*59;
          const hu=ps===1?138+rnd()*98:ps===2?80+rnd()*146:42+rnd()*165,fn=ang+(rnd()-.5)*1.28;
          for(let m=-3;m<=3;m++){
            const ln=l*(1-.15*abs(m))*(.93+.1*rnd());
            lobe(bx,by,fn+.46*m,ln,ln*.255,lt,lt,hu+8*abs(m));
          }
        }
      }
    }
  }
  const cp=new Uint8Array(d.length);
  for(let st=0;st<2;st++){
    cp.set(d);
    for(let qy=0;qy<512;qy+=256) for(let qx=0;qx<512;qx+=256) for(let y=0;y<256;y++) for(let x=0;x<256;x++){
      const k=4*(qx+x+s*(qy+y));
      if(cp[k+3]) continue;
      let r=0,g=0,b=0,n=0;
      for(const [dx,dy] of [[-1,0],[1,0],[0,-1],[0,1]]){
        const nx=x+dx,ny=y+dy;
        if(nx<0||nx>255||ny<0||ny>255) continue;
        const nk=4*(qx+nx+s*(qy+ny));
        if(cp[nk+3]>24||cp[nk]||cp[nk+1]||cp[nk+2]){ r+=cp[nk]; g+=cp[nk+1]; b+=cp[nk+2]; n++; }
      }
      if(n){ d[k]=r/n; d[k+1]=g/n; d[k+2]=b/n; }
    }
  }
  return d;
}
