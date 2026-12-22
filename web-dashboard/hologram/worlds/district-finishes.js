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
    if (style==2.) tint=vec3(.119,.082,.051);
    if (style==3.) tint=vec3(.074,.089,.113);
    float kiln=.5+.5*sin(detail.z*2.38);
    if (style==4.) tint=mix(vec3(.061,.038,.053),vec3(.19,.075,.039),kiln);
    if (style==0.) tint=mix(vec3(.049,.113,.134),tint,kiln);
    float patina=mix(.65+.52*slab.x,.91,smoothstep(.06,.24,scale));
    float seam=1.-mortar*(.51-.22*brick)*(1.-smoothstep(.06,.21,scale));
    float damp=1.-.45*exp(-1.6*max(0.,site.y));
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
      vec3 lamp=detail.y==1. ? vec3(.93,.53,.184) : vec3(.897,.398,.103);
      float rim=bar(panel.y-.31,.097,aa.y)+.41*bar(panel.y-.87,.039,aa.y);
      color=metal*.84+lamp*rim*(.21+.61*fract(seed));
    } else if (kind==BEACON) {
      color=vec3(3.2,.082,.025)*pulse(seed);
    } else if (kind==ROOF) {
      vec2 seam=abs(fract(site.xz*vec2(1.43,.59))-.5);
      float joint=bar(seam.x,.043,aa.x*8.)+.46*bar(seam.y,.032,aa.y*5.);
      vec2 p=abs(panel);
      float eave=smoothstep(.27,.5,max(p.x,p.y));
      vec3 deck=mix(vec3(.024,.032,.037),vec3(.058,.034,.021),fract(seed));
      color=(deck*key+glass*.47)*weather*(.34+.86*eave+.32*joint);
      if (detail.y==4. && detail.w==COPPER) {
        float rooflight=bar(panel.y,.18+.17*fract(seed*.31),aa.y)*bar(panel.x,.283,aa.x);
        float rafter=bar(fract(panel.y*8.)-.5,.065,8.*aa.y);
        float lamps=.08+.92*smoothstep(.39,.64,fract(seed*.83));
        vec3 enamel=mix(vec3(.019,.058,.074),vec3(.233,.109,.034),lamps);
        color+=enamel*rooflight*(1.-rafter);
      } else if(detail.w==ZINC) {
        float bay=3.+floor(fract(seed)*4.);
        float fin=bar(fract((panel.x+.5)*bay)-.5,.039,aa.x*bay);
        float vent=bar(p.x,.33,aa.x)*bar(p.y,.326,aa.y);
        float transom=bar(fract(panel.y*4.)-.5,.038,aa.y*4.);
        vec3 slate=mix(vec3(.021,.069,.091),vec3(.139,.093,.052),fract(seed*.37));
        color=slate*weather*(.23+.64*key+.86*fin)+glass;
        color+=vent*(1.-fin)*(1.-transom)*mix(vec3(.073,.11,.159),vec3(.268,.123,.047),step(.71,fract(seed*.48)));
        color+=brass*bar(p.y-.474,.009,aa.y)*(.21+fin);
      }
    } else if (kind==ZINC) {
      float flute=bar(fract(panel.x*3.)-.5,.093,aa.x*3.);
      float fold=bar(f.x-.5,.415,aa.x);
      float strip=bar(f.x-.047,.026,aa.x);
      float rise=smoothstep(.18,.98,panel.y);
      color=(glass*1.24+metal*(.4+.9*fold+.65*flute))*weather;
      float reveal=bar(panel.y-.24,.074,aa.y)*bar(f.x-.5,.393,aa.x);
      vec3 suite=hash(vec2(floor(panel.x),seed));
      color=mix(color,glass+brass*.49*step(.64,suite.x),reveal);
      color+=vec3(.114,.193,.21)*(rise+.07)*strip+vec3(.64,.39,.17)*bar(panel.y-.065,.018,aa.y);
    } else if (kind==ENAMEL) {
      float glyph=floor(5.*panel.y);
      vec2 p=vec2(panel.x,fract(5.*panel.y))-.5;
      float pixel=max(aa.x,5.*aa.y);
      float side=bar((glyph<2. ? -p.x : abs(p.x))-.27,.052,pixel);
      float stem=glyph==2. ? bar(p.x,.052,pixel) : side;
      float stroke=bar(p.y,.049,pixel);
      float top=bar(p.y-.34,.049,pixel);
      float foot=bar(p.y+.34,.049,pixel);
      float arm=glyph==0. ? foot : glyph==1. ? max(stroke,max(top,foot)) :
        glyph==2. ? top : glyph==3. ? max(top,foot) : stroke;
      float letter=max(stem*bar(p.y,.37,pixel),arm*bar(p.x,.31,pixel));
      color=vec3(.077,.011,.009)+vec3(1.64,.354,.103)*letter;
    } else if (kind==GILT) {
      float column=bar(f.x-.5,.118,aa.x);
      float line=bar(f.y-.82,.036,aa.y);
      float shine=.09+.54*pow(f.y,3.)+.43*line;
      color=metal*weather+brass*(.083+.24*key+shine*column);
    } else if (kind==GROVE) {
      vec3 leaf=hash(floor(site.xz*8.)+floor(site.y*6.));
      color=mix(vec3(.009,.028,.014),vec3(.076,.164,.046),leaf.y)*(.46+key);
      color+=vec3(.53,.27,.063)*step(.972,leaf.x);
    } else if (kind==ATRIUM) {
      float frame=max(bar(f.x-.5,.046,aa.x),bar(abs(f.y-.5)-.49,.046,aa.y));
      float lamp=bar(f.x-.24,.069,aa.x)*bar(f.y-.75,.088,aa.y);
      float light=.11+.19*hash(vec2(floor(panel.x),seed)).x;
      vec3 room=mix(vec3(.028,.088,.049),vec3(1.,.54,.176)*light,smoothstep(.0,.71,f.y));
      color=mix(room+glass+brass*lamp,metal,frame);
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
