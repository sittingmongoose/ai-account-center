import { fieldDepth, fieldLight, fieldNoise, fieldPerspective } from './farm-light.js';
import { prairieWind } from './farm-wind.js';

const varyings = `
  varying vec4 profile;
  varying vec4 form;
  varying vec3 field;
  varying vec3 relative;
  varying vec3 sight;
  varying vec4 shift;
  varying float beam;
`;

export const vertexShader = prairieWind+fieldLight+fieldPerspective+varyings+`
  attribute vec4 detail;
  attribute vec4 shape;
  attribute vec3 root;
  vec3 sway(vec3 p) {
    vec3 gust=windAt(root.xz,seconds-.25);
    p.xz+=gust.xy*gust.z*max(0.,p.y-root.y)*.122;
    return p;
  }
  void main() {
    profile=detail;
    form=shape;
    relative=vec3(0.);
    sight=vec3(0.);
    field=position;
    shift=distanceShift(shape.w==0. && detail.z<.5 ? position.xz : root.xz);
    if (shape.w>0.) {
      vec3 eye=inverse(modelViewMatrix)[3].xyz*(1.+shift.w)-shift.xyz;
      vec3 center=sway(position-vec3(detail.x*shape.x,(2.*detail.y-1.)*shape.y,0.));
      vec3 delta=(center-eye)/shape.xyz;
      vec3 axis=normalize(delta);
      vec3 side=normalize(cross(axis,abs(axis.y)<.99 ? vec3(0,1,0) : vec3(1,0,0)));
      vec3 up=cross(side,axis);
      float pad=1.09*inversesqrt(max(.1,1.-1.18/dot(delta,delta)));
      relative=pad*(side*detail.x+up*(2.*detail.y-1.));
      sight=delta+relative;
      field=center+shape.xyz*relative;
    } else if (shape.w<0.) {
      vec3 eye=inverse(modelViewMatrix)[3].xyz*(1.+shift.w)-shift.xyz;
      vec3 axis=normalize(shape.xyz);
      vec3 joint=position+vec3(detail.x*shape.w,0.,0.);
      vec3 side=cross(axis,eye-joint);
      field=sway(joint)-side*detail.x*shape.w*(1.-.57*detail.y)/max(length(side),.001);
    } else if (detail.z<.5) {
      form.xyz=normal;
    } else if (detail.z==3. && detail.y<0. && recession.w>0.) {
      field.y-=4.*root.y;
      profile.y-=4.;
    }
    vec2 ground=field.xz+field.y*vec2(2.02,1.01);
    beam=sunbreak(ground,seconds)*(.76+.24*(1.-smoothstep(-48.,91.,ground.x)));
    gl_Position=projectionMatrix*modelViewMatrix*(vec4(field,1.)+shift);
  }
`;

export const fragmentShader = fieldNoise+fieldDepth+varyings+`
  uniform mat4 modelViewMatrix;
  uniform mat4 projectionMatrix;
  uniform float seconds;
  const vec3 sun=vec3(-.818,.404,-.41);

  float hash(vec3 p) {
    vec3 q=fract(p*.1031);
    q+=dot(q,q.yzx+33.33);
    return fract((q.x+q.y)*q.z);
  }
  vec3 atmosphere(vec3 color,vec3 p) {
    float fog=smoothstep(51.,235.,length(p.xz));
    float flash=mod(seconds+2.1,17.9);
    float lightning=exp(-14.*abs(flash-6.))+.4*exp(-11.*abs(flash-6.29));
    return haze(color,p.xz)+lightning*vec3(.081,.126,.219)*(.4+fog);
  }
  vec3 canopy(inout vec3 p,float footprint) {
    vec3 ray=normalize(sight);
    vec3 nearest=relative-ray*dot(relative,ray);
    float d2=dot(nearest,nearest);
    if (d2>1.13) discard;
    float seed=profile.w;
    vec3 shell=nearest-ray*sqrt(max(.0,1.-d2));
    vec2 uv=vec2(shell.x+.43*shell.z,shell.y-.67*shell.z);
    float lod=log2(max(.01,footprint*4.6));
    float cluster=textureLod(grainMap,(uv*3.71+seed*79.+.5)/256.,lod).r;
    vec2 spray=vec2(shell.y+.61*shell.x,shell.z-.78*shell.x);
    float leaflet=textureLod(grainMap,(spray*9.41+seed*91.+.5)/256.,lod+1.).r;
    float tuft=.69*cluster+.31*leaflet;
    float leaf=mix(hash(floor(shell*form.xyz*5.3+seed*113.)),.5,smoothstep(.064,.235,footprint));
    float radius=.611+.409*tuft+.194*leaf;
    if (profile.z>1.5) {
      float tiers=sin(13.*shell.y+4.*cluster+seed*9.);
      radius*=.9-.183*shell.y+.066*tiers;
    }
    if (d2>radius*radius || (tuft<.23 && leaf<.21)) discard;
    vec3 hit=nearest-ray*sqrt(radius*radius-d2);
    p+=(hit-relative)*form.xyz;
    vec4 clip=projectionMatrix*modelViewMatrix*(vec4(p,1.)+shift);
    gl_FragDepth=.5+.5*clip.z/clip.w;
    vec3 n=normalize(hit/form.xyz+vec3(cluster-.5,leaflet-.5,.5-tuft)*.63);
    float speckle=mix(hash(floor(hit*form.xyz*11.+seed*157.)),.5,smoothstep(.047,.156,footprint));
    float fleck=.45*tuft+.24*leaf+.14*speckle+.17*leaflet;
    float facing=dot(n,sun);
    float light=smoothstep(-.3,.54,facing+1.43*(fleck-.53));
    float rim=smoothstep(.42,.98,d2/(radius*radius))*smoothstep(-.14,.73,facing+.21);
    float high=smoothstep(-.78,.83,hit.y);
    vec3 pine=vec3(.029,.062,.049);
    vec3 elm=mix(vec3(.046,.083,.027),vec3(.184,.135,.027),seed);
    vec3 base=profile.z>1.5 ? pine : elm;
    float open=.26+.64*high+.24*speckle;
    vec3 sky=base*open*vec3(.42,.57,.79);
    vec3 ochre=mix(vec3(.275,.287,.062),vec3(.802,.463,.057),seed);
    if (profile.z>1.5) ochre*=vec3(.49,.71,.79);
    vec3 gold=ochre*light*(.21+.9*fleck)*(.39+high*.65);
    gold+=vec3(.83,.51,.11)*smoothstep(.68,.88,fleck)*smoothstep(-.41,.48,facing);
    float underside=.41+.59*smoothstep(-.78,.18,hit.y+.34*tuft);
    return (sky+beam*(gold+vec3(.89,.51,.12)*rim*(.08+.52*speckle)))*underside;
  }
  vec3 bark(vec3 p) {
    float groove=noise(vec2(profile.x*3.1+.38*p.y,2.7*p.y));
    float facing=.5-.5*profile.x;
    float edge=smoothstep(.73,1.,facing);
    float bough=smoothstep(.01,.29,profile.y)*(1.-.61*smoothstep(.52,.92,profile.y));
    vec3 wood=mix(vec3(.021,.012,.008),vec3(.148,.063,.018),groove);
    return wood*(.28+.68*bough)+beam*bough*(wood*facing+vec3(.206,.097,.032)*edge);
  }
  vec3 farm(vec3 p,vec3 normal) {
    vec2 uv=profile.xy;
    float seed=profile.w;
    float sunlit=.42+.94*max(0.,dot(normal,sun))*beam;
    vec2 footprint=fwidth(uv);
    if (profile.z>3.5) {
      vec3 slate=mix(vec3(.063,.079,.094),vec3(.292,.073,.033),seed);
      vec2 tile=uv*vec2(14.,6.);
      tile.x+=.5*floor(tile.y);
      float seam=smoothstep(.81,.98,fract(tile.y));
      float tiles=1.-smoothstep(.28,.99,max(footprint.x*14.,footprint.y*6.));
      vec3 glint=vec3(.84,.525,.23)*smoothstep(.91,.99,uv.y);
      float pattern=.82+.34*hash(vec3(floor(tile),seed))-.25*seam;
      return (slate*mix(.96,pattern,tiles)+glint)*sunlit;
    }
    if (form.x<0.) return vec3(.24,.091,.038)*sunlit;
    vec3 boards=mix(vec3(.78,.524,.283),vec3(.39,.089,.043),seed);
    float edge=abs(uv.x);
    float course=mix(fract(uv.y*12.),.5,smoothstep(.32,.94,footprint.y*12.));
    boards*=.83+.23*course;
    if (uv.y<.093) boards=vec3(.139,.091,.057);
    if (edge>.938 || abs(uv.y-.94)<.034) boards=vec3(.94,.762,.493);
    vec2 pane=abs(vec2(edge-.594,uv.y-.483));
    if (pane.x<.148 && pane.y<.211) {
      boards=vec3(.93,.731,.424);
      if (pane.x<.104 && pane.y<.163)
        boards=seed<.5 && uv.x<0. ? vec3(2.14,1.13,.374) : vec3(.041,.061,.076);
    }
    if (edge<.239 && uv.y>.0 && uv.y<.747) {
      boards=edge>.196 || uv.y>.669 ? vec3(.782,.593,.362) : vec3(.103,.042,.017);
    }
    if (uv.y>1. && edge<.118 && abs(uv.y-1.185)<.105) boards=vec3(.036,.038,.039);
    float footing=.46+.54*smoothstep(-.07,.34,uv.y);
    return boards*sunlit*(1.-.42*smoothstep(.67,1.,uv.y))*footing;
  }
  vec3 downs(vec3 p,vec3 normal) {
    float drift=noise(p.xz*.074);
    float contour=p.y*.83+1.4*sin(p.x*.039+p.z*.027)+.67*drift;
    float field=dot(p.xz,vec2(.058,-.073))+contour*.11;
    float phase=contour*5.48+field*1.23;
    float furrow=.5+.5*sin(phase)*(1.-smoothstep(.58,3.14,fwidth(phase)));
    float meadow=smoothstep(.27,.64,noise(p.xz*.031)+.082*furrow);
    vec3 straw=mix(vec3(.103,.136,.068),vec3(.537,.291,.061),meadow);
    float lane=abs(contour-7.31+.37*sin(field));
    float track=1.-smoothstep(.023,.106,abs(lane-.152)+.042*drift);
    straw=mix(straw,vec3(.439,.244,.087)+track*vec3(.25,.18,.109),1.-smoothstep(.16,.34,lane));
    float bank=1.-smoothstep(.027,.126,abs(fract(field*.43)-.5));
    straw*=1.-bank*(.57-.32*drift);
    float light=.24+.48*drift+.09*furrow+beam*max(0.,dot(normal,sun));
    float shade=texture2D(groveShade,shadeUV(p.xz)).r;
    return straw*light*(1.-.84*shade);
  }
  void main() {
    vec3 p=field;
    vec3 dx=dFdx(p), dy=dFdy(p);
    vec3 normal=normalize(cross(dx,dy));
    gl_FragDepth=gl_FragCoord.z;
    vec3 color;
    if (form.w>0.) color=canopy(p,max(length(dx),length(dy)));
    else if (form.w<0.) color=bark(p);
    else if (profile.z<.5) color=downs(p,normalize(form.xyz));
    else color=farm(p,normal);
    gl_FragColor=vec4(atmosphere(color,p),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;
