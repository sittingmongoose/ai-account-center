import { scenery } from './scenery.js';
import * as THREE from 'three';

let stone;

function goldInclusions(pixels) {
  const rows=new Uint16Array(256*256);
  for (let y=0;y<256;y++) for (let x=0;x<256;x++) {
    const start=y*1024+3;
    rows[y*256+x]=pixels[start+4*((x+255)&255)]+2*pixels[start+4*x]+pixels[start+4*((x+1)&255)];
  }
  const contrast=.81, weightNorm=6;
  for (let y=0;y<256;y++) for (let x=0;x<256;x++) {
    const i=y*256+x;
    const sum=rows[(i-256)&65535]+2*rows[i]+rows[(i+256)&65535];
    pixels[i*4+3]=Math.round(Math.max(0,Math.min(255,127.5+(sum-16*127.5)*(contrast/weightNorm))));
  }
}

function veins() {
  const pixels=new Uint8Array(256*256*4);
  let seed=9973;
  const rand=()=>((seed=Math.imul(seed,1664525)+1013904223>>>0)/4294967296);
  const sites=Array.from({length:256},()=>[rand(),rand(),rand(),rand()]);
  for (let y=0;y<256;y++) for (let x=0;x<256;x++) {
    const u=x/16,v=y/16;
    let near=12, second=12, mineral=0, orientation=0;
    for (let i=(u|0)-1;i<=(u|0)+1;i++) for (let j=(v|0)-1;j<=(v|0)+1;j++) {
      const point=sites[(i&15)+16*(j&15)];
      const d=(u-i-point[0])**2+(v-j-point[1])**2;
      if (d<near) {second=near;near=d;mineral=point[2];orientation=point[3];}
      else if (d<second) second=d;
    }
    const k=(y*256+x)*4;
    pixels[k]=Math.min(255,360*(Math.sqrt(second)-Math.sqrt(near)));
    pixels[k+1]=mineral*255;
    pixels[k+2]=orientation*255;
    pixels[k+3]=rand()*255;
  }
  goldInclusions(pixels);
  return pixels;
}

export function geology(kit,arcs,light) {
  function sampled(bytes,width,height) {
    const texture=new THREE.DataTexture(bytes,width,height);
    texture.magFilter=THREE.LinearFilter;
    texture.minFilter=THREE.LinearMipmapLinearFilter;
    texture.wrapS=texture.wrapT=THREE.RepeatWrapping;
    texture.needsUpdate=texture.generateMipmaps=true;
    kit.release(()=>texture.dispose());
    return {value:texture};
  }
  const rim=new Uint8Array(4096*4);
  const packed = new Uint32Array(rim.buffer);
  const rgba = new Uint8Array(4);
  const encoded = new Uint32Array(rgba.buffer);
  function writeRim(id) {
    for (const arc of arcs) {
      const a=Math.round(arc.start*4096/(2*Math.PI));
      const b=Math.round((arc.start+arc.width)*4096/(2*Math.PI));
      rgba[0]=arc.color.r*255;
      rgba[1]=arc.color.g*255;
      rgba[2]=arc.color.b*255;
      rgba[3]=arc.item.id===id?255:155;
      packed.fill(encoded[0],a,b);
    }
  }
  writeRim(kit.selected);
  kit.onSelection?.(id=>{
    writeRim(id);
    uniforms.shore.value.needsUpdate=true;
  });
  const uniforms={
    ...light,
    sweep:{value:Math.PI*2},
    span:{value:arcs.length?arcs[0].outer-arcs[0].inner:1},
    grain:sampled(scenery('agate',()=>stone??=veins()),256,256),
    shore:sampled(rim,4096,1),
    mineral:{value:kit.textures?.acquire?.('northsea') ?? null},
    caustic:{value:kit.textures?.acquire?.('caustic') ?? null},
    opalSky:{value:kit.textures?.acquire?.('violet') ?? null},
  };
  kit.animate(t=>uniforms.sweep.value=Math.PI*2*Math.min(1,t/.62));
  return new THREE.ShaderMaterial({
    uniforms,side:THREE.DoubleSide,
    vertexShader:`
      attribute vec4 surface;
      attribute vec3 edges,dye;
      varying vec4 stone;
      varying vec3 p,bounds,ink,gaze;
      void main(){
        p=position;
        bounds=edges;
        ink=dye;
        stone=surface;
        gaze=-(modelViewMatrix*vec4(p,1.)).xyz*mat3(modelViewMatrix);
        gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
      }`,
    fragmentShader:`
      varying vec4 stone;
      varying vec3 p,bounds,ink,gaze;
      uniform sampler2D grain,mineral,caustic,opalSky;
      uniform float seconds,flare,flash,span;
      const float shine=${kit.style==='mechanical'?1:kit.style==='holographic'?2:kit.style==='sculpted'?3:0}.0;
      vec4 crystal(vec2 q) {
        return texture2D(grain,q,-.45);
      }
      float facetLine(float d) {
        return 1.-smoothstep(.012,.078+.27*min(fwidth(d),.38),d);
      }
      void main() {
        float r=length(p.xz);
        float reach=r*min(bounds.x,bounds.y);
        float seam=max(0.,reach);
        float separator=min(.103,r*(bounds.x+bounds.y)*.062);
        vec3 n=normalize(cross(dFdx(p),dFdy(p)));
        vec3 v=normalize(gaze);
        vec2 outward=p.xz/r;
        float crown=smoothstep(.65,.98,abs(n.y));
        vec2 sideUV=vec2(bounds.z*.47746483,p.y*.041);
        vec2 faceUV=mix(sideUV,p.xz*.029,crown);
        vec3 polish=texture2D(mineral,faceUV).rgb-.502;
        vec3 N=normalize(n+polish*.018);
        vec3 ray=refract(-v,N,.625);
        vec3 R=reflect(-v,N);
        float F=.053+.947*pow(1.-clamp(dot(N,v),0.,1.),5.);
        float travel=min(6.8,max(.0,p.y)/max(.08,-ray.y));
        vec3 base=p+travel*ray;
        float across=stone.x+dot(base.xz-p.xz,outward)/span;
        float bounce=smoothstep(.46,.56,abs(across-.5));
        float folded=1.-abs(mod(across,2.)-1.);
        base.xz+=outward*((folded-across)*span);
        vec2 drift=vec2(.006,-.003)*seconds;
        vec3 tide=texture2D(mineral,base.xz*.047+drift*1.91).rgb-.502;
        vec3 rays=texture2D(caustic,base.xz*.032+drift+tide.rg*.031,-.42).rgb;
        vec3 weights=max(vec3(.0),.5+.5*cos(vec3(.0,-2.094395,2.094395)+1.13*seconds));
        weights*=weights*weights;
        float focus=dot(rays*rays,weights)/dot(weights,vec3(1.));
        float pool=.78*smoothstep(.156,.69,focus)+.27*max(.0,focus-.12);
        vec4 back=crystal(base.xz*.031+.024*tide.rg);
        vec2 parallax=mix(vec2(dot(ray.xz,vec2(-outward.y,outward.x)),ray.y),ray.xz,crown);
        vec4 core=crystal(faceUV*.58+parallax*.041+polish.xy*.023);
        vec4 fleck=crystal(faceUV*1.41+parallax*.014+polish.gb*.017);
        float luminous=smoothstep(.22,.95,.38*core.g+.29*back.g+.27*fleck.g+.32*polish.z);
        float opal=smoothstep(.4,.86,.41*fleck.b+.59*core.b+.43*tide.z);
        float depth=travel*.145;
        float edgeDepth=min(stone.x,1.-stone.x);
        float lens=smoothstep(.0,.32,edgeDepth)*crown;
        float lightWell=1.-smoothstep(.0,.33,abs(across-.58));
        vec3 dye=ink/max(.08,max(ink.r,max(ink.g,ink.b)));
        vec3 body=pow(max(dye,vec3(.0001)),vec3(1.15+.42*depth));
        float fire=luminous*luminous;
        float activeArc=stone.w;
        float gleam=1.+activeArc*(.36+.084*cos(seconds*2.+bounds.z*4.));
        float interior=.047+.48*fire+.048*core.g+.21*pool+.054*lens+.094*lightWell;
        interior*=mix(.61,1.,crown)*mix(1.,.65,bounce)*gleam;
        vec3 color=body*interior;
        color+=dye*pool*(.27+1.43*back.g);
        vec3 play=mix(dye,dye.gbr,.29*opal);
        play=mix(play,vec3(1.,.53,.02),max(.0,dye.r-dye.b)*dye.g);
        color+=play*opal*(.12+.71*fire)*(.48+activeArc*.46);
        color+=mix(dye,vec3(.0,.88,.82),.24)*smoothstep(.12,.54,pool)*(.98+opal);
        float vein=facetLine(core.r);
        float foil=facetLine(fleck.r)*smoothstep(.61,.91,fleck.g+.5*polish.x);
        float sparks=smoothstep(.68,.92,fleck.a)*smoothstep(.45,.88,fleck.g);
        float inclusion=smoothstep(.63,.91,core.a)*smoothstep(.42,.84,back.b+polish.z);
        float ember=1.-smoothstep(-17.,0.,p.z);
        vec3 gold=vec3(1.,.56,.082);
        color+=gold*(foil*.85+vein*core.b*core.b*(.46+ember*flare)+sparks*2.4+inclusion*.49);
        color+=mix(dye,vec3(.82,1.,1.),.19)*vein*fire*1.3;
        vec2 skyUV=vec2(.5+atan(R.x,-R.z)*.34,clamp(.09+.94*R.y,.016,.98));
        vec3 sky=texture2D(opalSky,skyUV).rgb;
        color=mix(color,sky*.56,min(.41,F));
        float reflection=exp(-abs(R.x+.057)*18.)*smoothstep(.14,.8,-R.z);
        color+=vec3(1.,.31,.035)*ember*(.021+.21*flare)*(core.g+.94*reflection);
        color+=mix(sky,dye,.32)*(.043+.16*F)*crown*smoothstep(.76,.98,-R.z+.21*polish.r);
        float ridge=min(abs(stone.x-.039),abs(stone.x-.956));
        float bevel=crown*(1.-smoothstep(.001,.007+.86*fwidth(ridge),ridge));
        float lip=1.-smoothstep(.0,.079+.58*fwidth(reach),abs(seam-separator));
        float glint=pow(max(0.,dot(R,normalize(vec3(-.52,.54,-.79)))),136.);
        float sparkle=pow(max(.0,1.-abs(dot(R.xz,outward)-.61)),18.);
        vec3 rim=mix(dye,vec3(1.,.94,.78),.6);
        color+=rim*(bevel+lip)*(.62+.81*core.g+2.97*sparkle+.56*activeArc);
        float corner=exp(-18.*ridge-3.5*seam)*crown;
        color+=mix(rim,vec3(1.,.85,.57),.6)*corner*(.66+12.*core.b);
        float facet=pow(max(.0,1.-abs(dot(R.xz,outward)-.36)),76.);
        color+=vec3(2.6,1.67,.88)*(glint*(.46+flare)+facet*(bevel+lip)*3.2);
        color+=rim*(1.-crown)*(.12+4.2*facet)*exp(-12.*abs(p.y-4.02));
        color+=dye*.31*(1.-crown)*exp(-3.3*abs(p.y-3.92));
        color+=dye*(.09+3.4*pool+.69*fire)*exp(-1.36*max(.0,p.y-.09));
        color+=rim*exp(-10.*abs(p.y-.165-.16*tide.x))*(.31+1.8*pool);
        if(shine==1.) color+=step(.931,fract(bounds.z*26.74))*crown*vec3(.42,.28,.07);
        if(shine==2.) color+=.53*ink*pow(.5+.5*cos(p.y*13.-seconds*3.),6.);
        if(shine==3.) color=mix(color,mix(body*.38,ink*.99,stone.y),.45);
        color+=(.35*dye+vec3(.067,.094,.151)+vec3(.33,.51,.83)*min(1.,bevel+lip+corner))*flash*max(0.,R.y);
        color*=mix(.083,1.,smoothstep(.0,separator,seam));
        gl_FragColor=vec4(color,1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }`,
  });
}
