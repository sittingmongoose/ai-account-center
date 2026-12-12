export const finishes = `
  uniform sampler2D aggregate, grain, city;
  vec3 stone(vec2 st,float scale,vec3 metal,vec3 weather) {
    float style=detail.y;
    float brick=step(3.5,style);
    vec2 tile=st*mix(vec2(.93,2.33),vec2(2.54,5.85),brick);
    tile.x+=mod(floor(tile.y),2.)*.5;
    vec3 slab=hash(floor(tile)+detail.z);
    vec2 line=abs(fract(tile)-.5);
    vec2 aa=scale*mix(vec2(.93,2.33),vec2(2.54,5.85),brick);
    float mortar=max(bar(line.x-.5,.025,aa.x),bar(line.y-.5,.054,aa.y));
    vec3 tint=vec3(.102,.121,.137);
    if (style==1.) tint=vec3(.159,.142,.109);
    if (style==2.) tint=vec3(.161,.091,.057);
    if (style==3.) tint=vec3(.074,.089,.113);
    if (style==4.) tint=vec3(.111,.051,.029);
    float patina=mix(.65+.52*slab.x,.91,smoothstep(.06,.24,scale));
    float seam=1.-mortar*(.51-.22*brick)*(1.-smoothstep(.06,.21,scale));
    float damp=1.-.45*exp(-1.6*site.y);
    return (tint*patina*seam*damp+metal*.29)*weather;
  }

  vec3 crest(vec2 uv,float pixel) {
    vec2 p=(uv-vec2(.5,.15))*vec2(2.62,1.);
    float radius=length(p);
    float disc=1.-smoothstep(.169-pixel,.169+pixel,radius);
    float rim=bar(radius-.593,.029,pixel);
    float ray=bar(sin(10.*atan(p.y,abs(p.x)+.00001)),.169,pixel*14.);
    float fan=ray*smoothstep(.218,.285,radius)*(1.-smoothstep(.529,.56,radius));
    float border=bar(uv.y-.12,.025,pixel)+bar(uv.y-.906,.026,pixel);
    float gilding=max(disc,max(fan,rim))*step(.145,uv.y);
    return vec3(.012,.049,.043)+vec3(2.22,1.084,.27)*(gilding+.53*border);
  }

  vec3 detailFinish(vec3 metal,vec3 masonry,vec3 glass,vec3 weather,vec2 aa,float key) {
    float kind=detail.x;
    float seed=detail.z;
    vec2 f=fract(panel);
    float folded=bar(f.x-.5,.42,aa.x);
    vec3 brass=vec3(.76,.41,.135);
    vec3 color=metal;
    if (kind==LOUVER) {
      float fins=bar(fract(panel.y*7.)-.5,.16,aa.y*7.);
      color=metal*(.29+.74*fins)*(.51+.49*folded);
    } else if (kind==CORNICE) {
      vec3 lamp=detail.y==1. ? vec3(.21,.49,.62) : vec3(.897,.398,.103);
      float rim=bar(panel.y-.31,.097,aa.y)+.41*bar(panel.y-.87,.039,aa.y);
      color=metal*.58+lamp*rim*(.36+.57*fract(seed));
    } else if (kind==BEACON) {
      color=vec3(3.2,.082,.025)*pulse(seed);
    } else if (kind==ROOF) {
      float seam=min(abs(fract(site.x*1.13)-.5),abs(fract(site.z*.58)-.5));
      float edge=max(abs(panel.x),abs(panel.y));
      float rim=bar(edge-.463,.019,max(aa.x,aa.y));
      float sheen=smoothstep(.14,.48,edge)*(.76-panel.x+.41*panel.y);
      color=(metal*.51+glass)*weather*(.64+.36*smoothstep(.003,.052,seam))*(.42+sheen);
      color+=vec3(.115,.181,.24)*rim*(.28+sheen);
    } else if (kind==PIER) {
      float edge=bar(abs(panel.x-.5)-.39,.066,aa.x);
      float fluting=.86+.14*cos(panel.x*41.)*(1.-smoothstep(.05,.16,aa.x));
      color=masonry*fluting+brass*.165*edge;
      float glow=exp(-5.2*abs(site.y-2.12))*exp(-1.3*abs(panel.x-.5));
      color+=vec3(1.16,.582,.22)*glow;
    } else if (kind==CANVAS || kind==VALANCE) {
      vec3 dye=detail.y==2. ? vec3(.012,.106,.092) : vec3(.225,.028,.018);
      float stripe=bar(f.x-.5,.083,aa.x);
      float braid=kind==VALANCE ? bar(panel.y-.213,.09,aa.y) : .0;
      color=(mix(dye,vec3(.43,.31,.166),stripe)*weather+brass*braid)*(.56+.69*key);
    } else if (kind==BRASS) {
      color=brass*(.177+.425*key)*weather+glass*1.3;
    } else if (kind==HEDGE) {
      float leaf=hash(floor(site.xz*24.)+floor(site.y*34.)).y;
      color=mix(vec3(.009,.039,.018),vec3(.126,.21,.042),leaf)*(.33+.87*key);
      color+=glass*.69;
    } else if (kind==LANTERN) {
      float cage=bar(abs(panel.y-.5)-.339,.054,aa.y);
      color=vec3(3.85,1.89,.48)*(1.-.88*cage);
    } else if (kind==COPPER) {
      float batten=bar(fract(panel.x*3.)-.5,.054,aa.x*3.);
      color=mix(vec3(.034,.091,.095),vec3(.103,.054,.03),fract(seed*.29))*weather*(.23+key)+brass*.132*batten+glass;
    } else if (kind==TANK) {
      float timber=.41+.59*hash(vec2(floor(panel.x*5.)+seed,0.)).x;
      float band=bar(fract(panel.y*4.)-.5,.054,aa.y*4.);
      color=mix(vec3(.126,.053,.025)*timber,metal,band);
    } else if (kind==FANLIGHT) {
      color=crest(panel,max(aa.x,aa.y));
    } else if (kind==PLANTER) {
      color=masonry*.53;
    }
    return color;
  }
`;
