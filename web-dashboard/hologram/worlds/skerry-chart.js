export const outcrops=[
  [-25.1,26.8,6.1,4.1,-.38,9.7],
  [-19.9,32.8,6.1,4.2,-.61,4.9],
  [-13.3,35.7,4.1,2.5,-.38,1.8],
  [-10.2,40.1,2.13,1.5,-.29,1.18],
  [29.2,23.9,3.41,3.7,.78,2.4],
  [24.9,29.6,5.81,3.1,.71,5.6],
  [17.0,33.69,4.68,3.91,.32,7.56],
  [14.8,37.58,2.24,2.12,.62,3.9],
];

const surfZone=outcrops.concat([
  [5.764,39.226,2.717,2.172,.997],
  [14.798,36.943,3.09,2.182,.98],
]);

function decimal(n){return n.toFixed(5);}

export const puffinPerches=[
  {ledge:0,dx:.61,dz:.23,yaw:.834,size:1.75},
  {ledge:1,dx:.13,dz:-.15,yaw:-.66,size:1.29},
  {ledge:6,dx:.61,dz:.23,yaw:-1.03,size:1.81},
];

export const mooring=40;

export const islandFrame=`
  uniform float skerryScale;
  const float mooring=${decimal(mooring)};
`;

export const islandShelf=`
  ${islandFrame}
  float skerryLip(vec2 atSea){
    vec2 p=vec2(atSea.x,atSea.y-mooring)/skerryScale+vec2(0.,mooring);
    if(p.y<12.||p.y>56.||abs(p.x)>42.)return 30.;
    float d=30.;
    vec2 q;
    ${surfZone.map(([x,z,r,s,angle],i)=>{
      const a=Math.cos(angle),b=Math.sin(angle);
      return `${i===0?'if(p.x<0.){':x>0 && surfZone[i-1][0]<0?'}else{':''}
      q=(p-vec2(${decimal(x)},${decimal(z)}))*mat2(${[a/r,-b/r,b/s,a/s].map(decimal)});
      d=min(d,(length(q)-1.)*${decimal(s)});`;
    }).join('')}
    }
    return d*skerryScale;
  }
`;
