import * as THREE from 'three';

export function heightField(root,names) {
  const triangles=new Map(),offset=(x,z)=>Math.floor(x)+512*Math.floor(z);

  for(const mesh of root.children){
    if (!names.includes(mesh.name)) continue;
    const {attributes:{position},index}=mesh.geometry;
    const site=new THREE.Matrix4();
    const name=mesh.name;
    for(let j=0;j<(mesh.count??1);j++) {
      if (mesh.isInstancedMesh) mesh.getMatrixAt(j,site);
      const points=Array.from({length:position.count},(_,i)=>new THREE.Vector3().fromBufferAttribute(position,i).applyMatrix4(site));
      for(let i=0;i<index.count;i+=3) {
        const a=points[index.getX(i)],b=points[index.getX(i+1)],c=points[index.getX(i+2)];
        const u=b.x-a.x,v=b.z-a.z,s=c.x-a.x,t=c.z-a.z;
        const det=u*t-v*s;
        if(Math.abs(det)<1e-9) continue;
        const tri={name,a,u,v,s,t,det,by:b.y-a.y,cy:c.y-a.y};
        for(let z=Math.floor(Math.min(a.z,b.z,c.z));z<=Math.max(a.z,b.z,c.z);z++){
          for(let x=Math.floor(Math.min(a.x,b.x,c.x));x<=Math.max(a.x,b.x,c.x);x++){
            const at=offset(x,z);
            if(!triangles.has(at))triangles.set(at,[]);
            triangles.get(at).push(tri);
          }
        }
      }
    }
  }
  return (x,z,hit)=>{
    let top=-Infinity;
    for(const tri of triangles.get(offset(x,z))??[]){
      const {a,u,v,s,t,det,by,cy}=tri;
      const dx=x-a.x,dz=z-a.z,p=(dx*t-dz*s)/det,q=(u*dz-v*dx)/det;
      if(p<0||q<0||p+q>1) continue;
      const y=a.y+by*p+cy*q;
      if(y>top){
        top=y;
        if(hit)hit.tri=tri;
      }
    }
    return top;
  }
}
