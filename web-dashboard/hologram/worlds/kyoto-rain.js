import * as THREE from 'three';
import { lighting } from './kyoto-light.js';

const downpour=`
  vec3 noiseAt(vec2 p){
    vec3 a=fract(p.xyx*vec3(.1031,.103,.0973));
    a+=dot(a,a.yzx+33.33);
    return fract((a.xxy+a.yzz)*a.zyx);
  }
  vec3 drizzle(vec2 cell,float time,float upcoming){
    vec3 seed=noiseAt(cell+.67);
    float phase=time*(.81+seed.z*.36)+seed.x;
    vec2 site=noiseAt(cell+(floor(phase)+upcoming)*3.42).xy*.72+.14;
    return vec3(site,fract(phase));
  }
`;

function flagstones(kit,{add,uniforms,depth,finish,perspective,bend},lights) {
  const mirror=kit.mirror={planar:{value:null},projector:{value:new THREE.Matrix4()}};
  const surface=new THREE.ShaderMaterial({
    transparent:true,
    uniforms:{...uniforms,...mirror,lights:{value:lights},count:{value:kit.exhibit.items.length},
      glow:{value:new THREE.Color(kit.style==='holographic' ? 0x47daff : 0xffa04d)},
      stone:{value:kit.textures?.acquire('asphalt') ?? null}},
    vertexShader:perspective+`
      varying vec2 road;
      varying vec4 projected;
      uniform mat4 projector;
      void main(){
        road=mat2(-vista.y,vista.x,-vista.x,-vista.y)*position.xz;
        vec4 p=modelMatrix*street(vec3(road.x,0.,road.y));
        projected=projector*p;
        gl_Position=projectionMatrix*viewMatrix*p;
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec2 road;
      varying vec4 projected;
      uniform vec3 viewer,lights[5],glow;
      uniform int count;
      uniform sampler2D planar,grain,stone;
      uniform float clock;
      ${downpour}
      ${lighting}
      void main(){
        vec2 p=road;
        float range=length(p);
        vec2 pixel=fwidth(p);
        float aa=clamp(.36*length(pixel),.014,.43);
        vec2 grit=clamp((texture2D(grain,p*.046).rg-vec2(.502,.498))*23.,-.52,.52);
        vec4 swale=fleck(p*.091)-.5;
        vec4 chips=fleck(p*1.14+.43*swale.rg)-.5;
        vec4 sand=fleck(p*5.13)-.5;
        vec2 block=p+.14*chips.xy+.093*sand.zw+.26*swale.rg+.064*grit;
        float row=block.y/3.17;
        float shift=noiseAt(vec2(floor(row),1.96)).y-.5;
        float next=noiseAt(vec2(floor(row)+1.,1.96)).y-.5;
        row+=mix(shift,next,fract(row))*.38;
        vec3 course=noiseAt(vec2(floor(row),.61));
        vec2 size=vec2(4.19+course.x*4.67,3.17);
        vec2 blocks=vec2(block.x/size.x+course.y,row);
        vec3 tile=noiseAt(floor(blocks));
        vec2 local=(fract(blocks)-.5)*size;
        vec2 edge=.5*size-abs(local);
        float corner=.17+.26*tile.x+.19*chips.w;
        vec2 outside=max(vec2(corner)-edge,0.);
        float joint=min(min(edge.x,edge.y),corner-length(outside));
        float slab=smoothstep(.014,.078+aa,joint);
        float bevel=1.-smoothstep(.047,.24+aa,joint);
        vec2 slope=sign(local)*smoothstep(vec2(-.19),vec2(.19),edge.yx-edge);
        float seam=1.-slab;
        vec3 aggregate=texture2D(stone,p*.031+tile.xy*.28).rgb;
        float channel=abs(abs(p.x)-38.1);
        float gutter=(1.-smoothstep(.56,.88,channel))*smoothstep(-15.,-4.,p.y)*(1.-smoothstep(21.,30.,p.y));
        vec2 flow=fleck(vec2(p.x*1.14,p.y*.41-clock*1.25)+.31*chips.xy).rg-.5;
        float depression=swale.x+.43*swale.y+.28*chips.z+.16*sand.x+.083*grit.x;
        float level=depression+.27*(tile.y-.5)+dot(local,tile.xz-.5)*.053+.21*bevel+.72*gutter;
        float water=smoothstep(.022-aa*.22,.114+aa*.21,level);
        float meniscus=4.*water*(1.-water);
        vec2 cell=p*.46;
        vec3 drop=drizzle(floor(cell),clock,0.);
        vec2 gap=fract(cell)-drop.xy;
        float radial=length(gap);
        float age=drop.z;
        float front=radial-.62*age;
        float fade=1.-smoothstep(.025,.39,age);
        float ring=exp(-abs(front)*61.)-.74*exp(-abs(front+.042)*57.);
        float wave=ring*fade/(1.+2.7*aa);
        vec2 motion=flow*(.052*gutter+.004*water);
        vec2 rough=.13*grit+.042*sand.rg+.038*chips.xy+.048*(tile.xz-.5);
        vec2 normal=mix(rough,.004*grit+.009*chips.yz+.011*swale.xy,water)+motion;
        normal+=.126*wave*gap/max(.01,radial)+.047*meniscus*chips.xy;
        normal+=bevel*slope*(.068-.062*water)*slab;
        vec2 q=projected.xy/max(.001,projected.w)*.5+.5;
        q+=normal*vec2(.55,1.29);
        float valid=smoothstep(.001,.057,.5-max(abs(q.x-.5),abs(q.y-.5)))*step(.01,projected.w);
        vec2 blur=vec2(.0036,.014)*(1.32-1.18*water);
        vec4 image=texture2D(planar,q)*.5+.25*(texture2D(planar,q+blur)+texture2D(planar,q-blur));
        vec3 point=vec3(p.x,0.,p.y);
        float grazing=abs(normalize(viewer-point).y);
        float sky=exposure(point);
        vec3 twilight=vec3(.046,.079,.144)*(.84+.54*swale.y+.23*chips.z)*(.39+.61*sky);
        vec3 reflected=twilight*(1.-image.a*valid)+image.rgb*valid;
        float shine=.078+.51*water+.19*pow(1.-grazing,3.);
        float variation=.67+.66*tile.z+.53*chips.x+.32*grit.y+.43*sand.w;
        vec3 granite=mix(vec3(.024,.033,.052),vec3(.082,.071,.068),tile.x*tile.x);
        vec3 base=(granite+aggregate*vec3(.29,.39,.52))*variation*(.38+.62*sky);
        base*=1.-.72*seam;
        base+=vec3(.11,.145,.21)*bevel*slab*max(0.,dot(slope,vec2(-.71,.69)))*(.56+chips.r);
        vec3 c=mix(base,reflected,shine);
        for(int i=0;i<5;i++){
          if(i>=count) break;
          vec3 l=lights[i];
          vec2 d=p-l.xy;
          vec2 reflection=d+(p-viewer.xz)*(18.9/max(1.,viewer.y));
          reflection+=normal*vec2(92.,142.);
          float pool=exp(-dot(d,d)*.0071);
          float column=exp(-abs(reflection.x)*.29-abs(reflection.y)*.044);
          float core=exp(-abs(reflection.x)*.78-abs(reflection.y)*.086);
          c+=glow*l.z*(.17*pool*(.54+.49*variation)+(.16+.8*water)*(column*.5+core*1.1));
        }
        c+=vec3(.71,.222,.047)*exp(-channel*.35)*(.076+.41*water)*(.55+.43*cos(.64*p.y+flow.x*2.));
        c*=1.-seam*(.58-.47*water);
        c+=vec3(.13,.174,.25)*(.36*meniscus*(.5+chips.w)+max(wave,0.)*(.38+water));
        c+=vec3(.42,.53,.68)*gutter*pow(max(0.,flow.r+.5),8.);
        vec3 fog=mix(vec3(.119,.158,.264),vec3(.184,.206,.302),.5+.32*swale.y);
        c=mix(c,fog,smoothstep(49.,182.,range));
        gl_FragColor=vec4(c,1.-smoothstep(440.,860.,range));
        ${finish}
      }
    `,
  });
  const plane=new THREE.PlaneGeometry(3200,3200,1,2).rotateX(-Math.PI/2);
  plane.attributes.position.setZ(2,-bend).setZ(3,-bend);
  const street=add('Rain polished flagstones',new THREE.Mesh(plane,surface));
  street.renderOrder=-10;
}

function drizzle({add,instances,uniforms,depth,finish,perspective}){
  const drops=instances('kyoto-rain',new THREE.PlaneGeometry(),new THREE.ShaderMaterial({
    uniforms,side:THREE.DoubleSide,transparent:true,depthWrite:false,forceSinglePass:true,
    vertexShader:perspective+`
      uniform float clock;
      varying vec2 film;
      varying float opacity,impact;
      varying vec3 tint;
      ${downpour}
      void main(){
        vec2 cell=instanceMatrix[3].xz;
        vec3 seed=noiseAt(cell+.67);
        vec3 drop=drizzle(cell,clock,0.);
        impact=drop.z/.139;
        film=uv;
        vec4 v;
        float scale=length(modelViewMatrix[0].xyz);
        if(impact<1.){
          vec2 target=(cell+drop.xy)/.46;
          v=modelViewMatrix*street(vec3(target.x,.017,target.y));
          v.xy+=vec2(position.x*.91,uv.y*.57)*scale;
          opacity=.63*(1.-impact*impact);
          tint=mix(vec3(.5,.69,.94),vec3(1.,.57,.21),exp(-abs(abs(target.x)-38.)*.41));
        }else{
          vec2 target=(cell+drizzle(cell,clock,1.).xy)/.46;
          float height=(1.-drop.z)*86.;
          vec3 p=vec3(target.x,0.,target.y);
          vec3 slant=vec3(.18+.037*sin(.14*p.z+clock)+.05*seed.y,1.,.045);
          p+=slant*(height+uv.y*(.58+1.24*seed.x));
          v=modelViewMatrix*street(p);
          v.x+=position.x*.098*scale;
          float backlight=exp(-.094*abs(height-15.))*smoothstep(22.,41.,abs(target.x));
          opacity=(.084+.22*seed.z)*smoothstep(0.,.63,height)+.28*backlight;
          tint=mix(vec3(.52,.64,.84),vec3(1.,.54,.21),backlight);
        }
        gl_Position=projectionMatrix*v;
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec2 film;
      varying float opacity,impact;
      varying vec3 tint;
      void main(){
        float trail=(1.-abs(film.x*2.-1.))*(1.-film.y);
        if(impact<1.){
          float x=film.x-.5;
          float radius=impact*.41;
          float crown=4.*impact*(1.-impact);
          vec2 spray=vec2(abs(x)-radius,film.y-crown*(x<0. ? .44 : .68));
          vec2 bead=vec2(x+.07*impact,film.y-.85*crown);
          float rim=abs(abs(x)-radius*.75);
          trail=exp(-dot(spray,spray)*124.)+.71*exp(-dot(bead,bead)*109.)+exp(-rim*14.-film.y*9.);
        }
        gl_FragColor=vec4(tint,trail*opacity);
        ${finish}
      }
    `,
  }),46*53,rain=>{
    const placement=new THREE.Matrix4();
    for(let i=0;i<rain.count;i++) rain.setMatrixAt(i,placement.makeTranslation(i%46-23,0,Math.floor(i/46)-25));
  });
  drops.frustumCulled=false;
  drops.renderOrder=4;
  add('Rain across Gion',drops);
}

function halos({add,instances,tint,glows,uniforms,depth,finish,perspective}){
  const material=new THREE.ShaderMaterial({
    uniforms,transparent:true,depthWrite:false,blending:THREE.AdditiveBlending,
    vertexShader:perspective+`
      varying vec2 q;
      varying vec3 tint;
      uniform vec3 viewer;
      void main(){
        vec3 p=instanceMatrix[3].xyz;
        q=position.xy*2.;
        tint=instanceColor*(1.-smoothstep(20.,32.,dot(p.xz,normalize(viewer.xz))));
        vec4 v=modelViewMatrix*street(p);
        v.xy+=q*vec2(5.4,6.2)*length(modelViewMatrix[0].xyz);
        v.z+=1.2*length(modelViewMatrix[0].xyz);
        gl_Position=projectionMatrix*v;
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec2 q;
      varying vec3 tint;
      void main(){
        float d=length(q);
        gl_FragColor=vec4(tint,.54*exp(-d*3.94)*(1.-smoothstep(.68,1.,d)));
        ${finish}
      }
    `,
  });
  const mesh=instances('kyoto-halos/'+tint,new THREE.PlaneGeometry(),material,glows.length,halos=>{
    glows.forEach(([x,y,z,c],i)=>{
      halos.setMatrixAt(i,new THREE.Matrix4().makeTranslation(x,y,z));
      halos.setColorAt(i,new THREE.Color(...c));
    });
  });
  mesh.frustumCulled=false;
  add('Chochin haloes',mesh);
}

export function weather(kit,env,lights){
  flagstones(kit,env,lights);
  drizzle(env);
  halos(env);
}
