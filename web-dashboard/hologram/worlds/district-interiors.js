export const interiors = `
  vec3 backbar(vec2 p,vec2 aa,float seed,float restaurant) {
    vec2 grid=p*vec2(8.,5.);
    vec2 local=fract(grid);
    vec3 item=hash(floor(grid)+seed);
    float shelf=bar(local.y-.08,.074,aa.y*5.);
    float light=exp(-4.*(1.-local.y));
    float bottle=bar(local.x-.5,.31-.19*restaurant*step(.57,local.y),aa.x*8.)
      *bar(local.y-.413,.17+.135*item.z,aa.y*5.)*step(.12,item.y);
    vec3 tint=mix(vec3(.122,.036,.012),vec3(.034,.125,.094),item.x);
    tint+=vec3(.71,.35,.099)*bar(local.y-.36,.093,aa.y*5.)*item.y;
    vec3 timber=vec3(.296,.084,.025)*(.48+1.5*light);
    return mix(mix(timber,tint,bottle),vec3(.073,.029,.015),shelf)
      +vec3(1.34,.65,.191)*light*(.21+.79*restaurant);
  }

  vec3 diningRoom(vec3 backdrop,vec2 panelRay,vec2 aa,float depth) {
    vec2 table=panel+panelRay*.32;
    float x=fract(table.x)-.5;
    float y=table.y;
    float w=max(aa.x,aa.y);
    float top=bar(x,.275,aa.x)*bar(y-.334,.023,aa.y);
    float leg=bar(x,.033,aa.x)*step(y,.334);
    float chair=bar(abs(x)-.351,.083,aa.x)*bar(y-.225,.115,aa.y);
    chair+=bar(abs(x)-.41,.022,aa.x)*bar(y-.321,.144,aa.y);
    float stem=bar(x,.015,aa.x)*bar(y-.39,.049,aa.y);
    float candle=bar(length(vec2(x*.83,y-.443)),.033,w);
    float lantern=exp(-24.*length(vec2(x*.83,y-.443)));
    vec3 color=mix(backdrop,vec3(.046,.012,.01),clamp(chair+leg+stem,0.,1.));
    color=mix(color,vec3(.79,.319,.105),top);
    color+=vec3(3.7,1.59,.37)*(candle+.28*lantern);
    color=mix(backdrop,color,step(.32,depth));
    vec2 bulb=panel+panelRay*.235;
    float drop=.556+.071*hash(vec2(floor(bulb.x),detail.z)).x;
    vec2 offset=vec2((fract(bulb.x)-.5)*.79,bulb.y-drop);
    float shade=bar(length(offset),.089,w)*smoothstep(-w,w,offset.y+.019);
    float wire=bar(offset.x,.009,w)*step(.05,offset.y);
    vec3 enamel=mix(vec3(.238,.062,.012),vec3(1.17,.48,.084),smoothstep(.0,.073,offset.y));
    color=mix(color,vec3(.027,.014,.009),wire*step(.235,depth));
    color=mix(color,enamel,shade*step(.235,depth));
    float lamp=bar(offset.x,.074,w)*bar(offset.y+.019,.018,w);
    float cone=exp(-9.*length(offset*vec2(1.14,.79)));
    color+=vec3(4.7,1.91,.455)*(lamp+.24*cone)*step(.235,depth);
    return color;
  }

  vec3 shop(vec2 ray,vec3 glass,vec3 casing,vec2 aa) {
    bool entry=detail.x==DOOR;
    float bays=floor(detail.w*.25);
    float tenant=mod(detail.w,4.);
    bool open=tenant>.5;
    bool restaurant=tenant==1.;
    vec2 f=fract(panel);
    vec2 nearEdge=min(f,1.-f);
    float size=max(aa.x,aa.y);
    vec3 bulb=tenant==3. ? vec3(.47,.762,1.) : vec3(1.,.479,.173);
    vec3 room=bulb*(open ? (restaurant ? .48 : .27) : .014);
    if (open && size<.12) {
      vec2 travel=ray*vec2(entry ? 1.26 : 1.08,.814);
      vec2 edge=abs(step(vec2(0.),travel)*vec2(bays,1.)-panel)/max(abs(travel),vec2(.0001));
      float depth=min(1.,min(edge.x,edge.y));
      vec2 hit=panel+travel*depth;
      float across=edge.x<min(1.,edge.y) ? depth : hit.x;
      float side=fract(across)-.5;
      float wash=exp(-3.4*abs(side))*(.39+hit.y);
      vec3 wall=bulb*(.087+.72*wash)*(.64+.36*depth);
      if (edge.y<min(1.,edge.x)) {
        float spot=bar(side,.104,aa.x)*bar(depth-.44,.064,aa.y);
        wall=travel.y>0. ? bulb*(.174+spot*2.88) : bulb*(.079+.122*depth);
      } else if (tenant<=2.) {
        vec3 display=backbar(vec2(across,hit.y),aa,detail.z,restaurant ? 1. : 0.);
        float shelving=bar(side,.428,aa.x)*bar(hit.y-.508,.307,aa.y);
        wall=mix(wall,display,shelving);
      } else {
        float frame=bar(side,.32,aa.x)*bar(hit.y-.55,.223,aa.y);
        float canvas=bar(side,.287,aa.x)*bar(hit.y-.55,.198,aa.y);
        wall=mix(wall,vec3(.035,.021,.028),frame);
        wall=mix(wall,mix(vec3(.923,.345,.069),vec3(.046,.238,.294),step(hit.y,.5+side*.25)),canvas);
      }
      vec2 counter=panel+travel*.62;
      float cornice=bar(counter.y-.387,.018,aa.y);
      float rail=bar(fract(counter.x*5.)-.5,.28,aa.x*5.);
      vec3 barWood=vec3(.136,.043,.016)*(.64+.36*rail)+bulb*cornice*1.34;
      wall=mix(wall,barWood,step(.62,depth)*step(counter.y,.405));
      if (restaurant) wall=diningRoom(wall,travel,aa,depth);
      room=mix(wall,room,smoothstep(.051,.12,size));
    }
    if (!open) {
      float shutter=bar(fract(panel.y*21.)-.38,.14,aa.y*21.);
      room=vec3(.017,.031,.041)*(.6+shutter)+vec3(.023,.012,.005)*exp(-8.*f.y);
    }
    float post=bar(nearEdge.x,.049,aa.x);
    float jamb=entry ? bar(f.x-.5,.023,aa.x) : 0.;
    float transom=bar(f.y-.727,.018,aa.y);
    float skirt=1.-smoothstep(.102-aa.y,.102+aa.y,f.y);
    float frame=max(max(post,jamb),max(transom,skirt));
    vec3 wood=vec3(.031,.018,.013)+.48*casing;
    float rail=bar(f.y-.116,.009,aa.y)+bar(nearEdge.x-.047,.009,aa.x);
    vec3 color=mix(room+glass,wood,frame);
    color+=vec3(.32,.155,.041)*rail*(1.-smoothstep(.023,.14,size));
    if (entry) {
      float handle=bar(abs(f.x-.5)-.068,.012,aa.x)*bar(f.y-.36,.095,aa.y);
      color+=vec3(.94,.511,.102)*handle;
      color*=.6+.4*smoothstep(.0,.13,nearEdge.x);
    }
    return color*(.42+.58*smoothstep(.0,.19,f.y))*(1.-.59*smoothstep(.7,1.,f.y));
  }

  vec3 offices(vec2 ray,vec3 masonry,vec3 glass,vec2 aa) {
    float style=detail.y;
    float seed=detail.z;
    vec2 cell=floor(panel);
    vec2 f=fract(panel);
    vec3 suite=hash(vec2(floor(cell.x*.37)+seed,cell.y));
    vec3 room=hash(cell+seed);
    float tenancy=hash(vec2(seed,cell.y)).y;
    float shutter=smoothstep(.55,.88,sin(seconds*.43+tenancy*131.))*step(.72,tenancy);
    float shut=.471+.234*fract(seed*.67)+.048*distanceFade-.24*shutter;
    float occupied=smoothstep(shut-.055,shut+.026,suite.x*.69+room.x*.31);
    vec3 bulb=mix(vec3(1.,.352,.096),vec3(1.,.756,.472),suite.y);
    if (suite.z>.872 || (style==0. && suite.z>.36)) bulb=vec3(.41,.639,.86);
    else if (style==3. && suite.z>.59) bulb=vec3(.46,.915,.82);
    float curtain=smoothstep(.31,.58,.49+.39*sin(.52*seconds+23.*room.z));
    if (style==1.) bulb*=1.-.29*curtain*step(.76,room.x);
    vec2 seam=min(f,1.-f);
    float jamb=style==0. || style==3. ? .044 : style==2. ? .17 : .093;
    float sill=style==0. || style==3. ? .083 : style==4. ? .135 : .153;
    float arch=0.;
    if (style==4. || style==1.) {
      float span=(f.x-.5)/(.5-jamb);
      arch=(style==4. ? .362 : .24)*(1.-sqrt(max(0.,1.-span*span)));
    }
    float edge=min(seam.x-jamb,min(f.y-sill,1.-sill-f.y-arch));
    float pixel=max(aa.x,aa.y);
    float window=smoothstep(-pixel,pixel,edge);
    float frame=bar(f.x-.5,.015,aa.x);
    if (style==2.) frame=bar(abs(f.x-.5)-.126,.012,aa.x);
    float transom=bar(f.y-(style==3. ? .48 : .643),.015,aa.y);
    if (style==4.) frame=max(frame,bar(abs(f.x-.5)-.206,.012,aa.x));
    float interior=.427;
    if (occupied>0. && pixel<.19) {
      vec2 travel=ray*vec2(.78,.66);
      vec2 wall=abs(step(vec2(0.),travel)-f)/max(abs(travel),vec2(.0001));
      float depth=min(1.,min(wall.x,wall.y));
      vec2 inside=f+travel*depth;
      float lamp=bar(inside.x-.5,.34,aa.x)*bar(depth-.41,.081,aa.y);
      float light=(.22+.76*inside.y)*(.42+.58*depth);
      light*=.56+.59*exp(-4.*abs(inside.x-.24-.49*room.y));
      if (wall.y<min(1.,wall.x)) light=travel.y>0. ? .21+lamp*1.87 : .115+.23*depth;
      vec2 desk=f+travel*.26;
      float screen=bar(desk.x-.62,.182,aa.x)*bar(desk.y-.423,.106,aa.y);
      float table=bar(desk.y-.283,.033,aa.y)*bar(desk.x-.56,.365,aa.x);
      float seat=bar(desk.x-.24,.092,aa.x)*bar(desk.y-.255,.182,aa.y);
      if (style==1. || style==4.) {
        float shade=bar(desk.x-.29,.086,aa.x)*bar(desk.y-.544,.067,aa.y);
        float cord=bar(desk.x-.29,.012,aa.x)*step(.54,desk.y);
        float pool=exp(-6.*length(desk-vec2(.29,.413)));
        light+=step(.26,depth)*(.96*shade+.41*pool-.06*cord);
        light*=1.-.77*bar(seam.x,.092+.11*room.y,aa.x);
      } else {
        light*=1.-.91*max(max(screen,table),seat)*step(.26,depth);
      }
      float blind=step(.67,room.y)*smoothstep(.83-room.z*.38-aa.y,.83-room.z*.38+aa.y,f.y);
      light*=1.-(.67+.12*cos(f.y*72.))*blind;
      interior=mix(light,interior,smoothstep(.063,.19,pixel));
    }
    float pane=window*(1.-.83*frame)*(1.-.76*transom);
    pane=mix(pane,(1.-2.*jamb)*(1.-2.*sill)*.92,smoothstep(.14,.48,pixel));
    float light=occupied*(.63+.64*suite.z)*interior;
    light*=.78+.52*smoothstep(-pixel,.23+pixel,edge);
    light+=.013*room.y;
    light=mix(light,.037,smoothstep(.21,.55,pixel));
    float reveal=bar(edge+.021,.033,pixel);
    vec3 color=mix(masonry*(1.-reveal*.52),glass+bulb*light,pane);
    float ledge=bar(f.y-sill+.039,.021,aa.y)*bar(f.x-.5,.47-jamb*.5,aa.x);
    float bevel=bar(f.x-jamb+.029,.015,aa.x)*window;
    color+=(vec3(.092,.098,.105)*ledge+vec3(.178,.123,.063)*bevel)*(1.-smoothstep(.045,.17,pixel));
    if (style==1. || style==2.) {
      float rib=bar(seam.x,.043,aa.x);
      float gold=.014+.37*pow(clamp(panel.y/detail.w,0.,1.),4.);
      color+=vec3(1.,.527,.168)*(rib*gold+.092*bar(edge+.038,.012,pixel));
    } else if (style==4.) {
      float voussoir=bar(edge+.047,.023,pixel)*step(.513,f.y);
      color+=vec3(.248,.106,.04)*voussoir;
    } else if (style==3.) {
      color+=vec3(.082,.141,.13)*bar(f.y-.055,.034,aa.y);
    }
    float crown=bar(panel.y-detail.w+.093,.026,aa.y);
    color+=crown*vec3(.23,.145,.059)*step(.57,fract(seed*.67));
    return color;
  }
`;
