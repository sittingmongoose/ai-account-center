const { sin, cos, PI } = Math;

function foldedLeaf(mesh,steps,section) {
  for (let j=0; j<=steps; j++) {
    const k=section(j/steps,-1);
    section(j/steps,0);
    section(j/steps,1);
    if (j) {
      mesh.bridge(k-3,k-2,k,k+1);
      mesh.bridge(k-2,k-1,k+1,k+2);
    }
  }
}

function bananas(mesh,side,random,x,y,z,size,count) {
  for (let i=0; i<count; i++) {
    const a=i*2.4+.34*random();
    const erect=i%3===1;
    const phase=random()*6.28;
    const length=size*(erect ? 2.1 : 4.75)*(.83+.29*random());
    const apex=size*(erect ? 8.6 : 6.3)*(.83+random()*.34);
    const droop=apex*(erect ? .29 : .71+.4*random());
    const bank=.84*sin(phase)+.22;
    const tint=1.06+.74*random();
    foldedLeaf(mesh,size>.8 ? 6:4,(t,edge)=>{
      const fan=sin(PI*t)**.68*(1-.12*t);
      const scallop=.94+.074*sin(phase+26*t+edge);
      const width=size*(.024+fan*(1.02+.2*t)*scallop);
      const roll=bank+.38*sin(phase+t*3.6);
      const s=width*edge*cos(roll)+size*.6*sin(phase)*t*t;
      const h=width*(edge*sin(roll)-.39*Math.abs(edge));
      const reach=length*t*(.64+.36*t);
      const p=[side*(x-cos(a)*reach+sin(a)*s),y+t*(apex-t*droop)+h,
        z+sin(a)*reach+cos(a)*s];
      return mesh.point(p,size*t*.54,size*t*(.34+.26*Math.abs(edge)),phase,tint,t,edge);
    });
  }
}

function heliconia(mesh,side,random,x,y,z,size,slope) {
  const phase=random()*6.28;
  function stem(t) {
    return [side*(x-slope*t*(1.52-.52*t)),y+size*8.5*t,z+size*.66*t];
  }
  mesh.ring(5,7,(a,j)=>{
    const t=j/6, p=stem(t), r=size*(.128-.082*t);
    mesh.point([p[0]+r*cos(a),p[1],p[2]+r*sin(a)],size*t*.26,0,phase,.85);
  });
  for (let i=0; i<9; i++) {
    const at=.39+.076*i, dir=i%2 ? -1:1;
    const [cx,cy,cz]=stem(at);
    const span=size*(2.24-.19*i)*(.92+.13*random());
    const tilt=.42+at*.76+.13*sin(i+phase);
    const depth=.22+.44*sin(i*2.1+phase);
    foldedLeaf(mesh,4,(t,edge)=>{
      const w=span*(.012+sin(PI*t)**1.12*(.29-.11*t));
      const reach=span*t*(1.17-.17*t);
      const lift=span*t*(tilt-.35*sin(t*PI));
      const p=[cx+side*dir*(reach-w*edge*.64),cy+lift+w*edge,
        cz+depth*reach+w*(1.12-.89*Math.abs(edge))];
      return mesh.point(p,size*at*.26,size*t*.24,phase,2.1+at*.65,t,edge);
    });
  }
}

export function understory(mesh,side,random) {
  const left=side<0;
  bananas(mesh,side,random,34.1,3.9,4.86,left ? 1.18 : .97,14);
  bananas(mesh,side,random,32.6,1.83,8.26,left ? .93 : .65,10);
  bananas(mesh,side,random,32.7,3.66,-4.2,.79,10);
  bananas(mesh,side,random,43.6,4.36,8.18,left ? 1.57 : 1.49,14);
  bananas(mesh,side,random,38.3,2.08,8.28,left ? 1.35 : 1.16,12);
  bananas(mesh,side,random,45.7,2.0,10.2,1.3,8);
  bananas(mesh,side,random,31.4,1.95,1.51,.57,8);
  bananas(mesh,side,random,48.2,4.49,5.2,left ? 1.49 : 1.18,10);
  bananas(mesh,side,random,51.1,left ? 3.02 : 2.36,1.6,left ? 1.16 : 1.39,8);
  bananas(mesh,side,random,52.6,1.74,7.5,.71,8);
  bananas(mesh,side,random,55.4,left ? 2.77 : 2.03,2.1,.74,7);
  heliconia(mesh,side,random,40.8,3.28,9.12,left ? 1.68 : 1.21,left ? 1.06 : -.38);
  heliconia(mesh,side,random,34.1,1.98,8.42,left ? .84 : .61,left ? 1.72 : 1.12);
  heliconia(mesh,side,random,33.9,4.17,-.62,.53,1.2);
  heliconia(mesh,side,random,49.8,2.86,6.34,left ? .91 : 1.04,-1.7);
}
