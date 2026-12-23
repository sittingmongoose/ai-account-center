export const marinaFragment=`
  } else if(kind==16. || kind==18.) {
    float u=mod(p.x-26.,8.)-4.;
    vec3 wall=abs(n.z)>.5?normalize(vec3((.46-.24*local.y)*u,.17,1.)):face;
    vec3 R=reflect(-ray,wall);
    vec2 grid=vec2(abs(n.z)>.5?p.x-27.3:p.z+setback.y,p.y-2.7)*vec2(1./.6,1.536);
    vec2 q=fract(grid)-.5;
    vec3 room=texture2D(grit,(floor(grid)+floor((p.x-26.)/8.)*13.+.5)/256.).rgb;
    float pane=band(q.x,.42,aa*1.6)*band(q.y,.39,aa*1.54);
    vec2 slope=vec2(ray.z*wall.x-ray.x*wall.z,-ray.y)/max(.21,dot(ray,wall));
    vec2 stop=(.5-sign(slope)*q)/max(abs(slope),.01);
    vec2 recess=q+slope*min(.36,min(stop.x,stop.y));
    float blind=smoothstep(room.b-.16,room.b,recess.y+.5);
    float drape=band(abs(recess.x)-.44,.04+.14*room.r,.09);
    float lamp=band(recess.x+.19,.114,.12)*band(recess.y+.08,.16,.11);
    float sky=smoothstep(-.54,.07,R.y+.17*stain.g);
    float sunlit=band(R.x+.53,.043,.26)*(.44+.72*stain.r);
    float level=mod(p.y-6.86,5.86);
    float shadeLine=smoothstep(0.,1.47,5.86-level);
    float cover=mix(shadeLine,1.,smoothstep(1.49,2.21,abs(u)));
    pigment*=.28;
    glow=mix(vec3(.009,.034,.047),vec3(.24,.39,.51),sky)*(.53+.51*room.r);
    glow+=amber*.54*sunlit;
    glow*=.32+.68*cover*smoothstep(0.,1.83,23.3-p.y);
    vec3 warmth=mix(vec3(1.,.47,.144),vec3(.87,.74,.58),room.r);
    glow+=warmth*smoothstep(.59,.89,room.g)*(.48+.75*lamp-.25*drape-.16*blind);
    glow*=.27+.73*pane;
    glow+=vec3(.22,.16,.104)*band(q.y+.435,.041,.09);
    wear=bevel=0.;
  } else if(kind==42. || kind==19.) {
    vec2 deck=p.xz+vec2(-38.,94.+setback.y);
    float joint=band(fract((p.x+deck.y)*.75)-.5,.021,aa);
    float brush=texture2D(grit,vec2(p.x+deck.y,p.y*9.)*.012).g;
    float lip=band(local.y-.465,.026,localAA.y)*(1.-abs(n.y));
    pigment*=.73+.42*brush-.28*joint;
    glow=vec3(.136,.118,.086)*(.46+.87*brush)+amber*.23*lip;
    shade=.33+.62*smoothstep(-.46,.4,local.y);
    if(kind==42.) {
      float flute=band(local.x,.21,localAA.x)*abs(n.z);
      pigment*=1.-.8*flute;
      glow*=1.-.79*flute;
      glow+=amber*.17*band(local.x,.043,localAA.x)*abs(n.z);
      if(p.y<3.) {
        float entry=mod(p.x-26.,8.)-4.;
        shade*=.25+.75*smoothstep(.79,2.65,abs(entry-.48));
        glow*=.25;
      }
    } else if(p.y>24.29 && n.y>0.) {
      vec2 projected=deck-1.26*shadowDirection;
      float shelters=min(abs(abs(projected.x+.45)-1.2),abs(abs(projected.x+.5)-5.55));
      float shadow=length(vec2(shelters,projected.y+1.61));
      float bed=min(abs(abs(deck.x+.35)-3.15),abs(abs(deck.x-.15)-8.75)*.63);
      shade=.12+.88*smoothstep(.68,1.33,min(shadow,length(vec2(bed,deck.y+1.63))));
      pigment*=.74+.26*shade-.19*band(fract(deck.y*3.)-.5,.042,aa*3.);
      glow*=.26*shade;
    } else {
      float lounge=band(p.y-24.16,.095,aa);
      glow*=.45+.55*shade;
      glow+=amber*lounge*(.17+.54*band(fract(p.x)-.5,.27,aa));
    }
    wear=0.;
  } else if(kind==22. || kind==23. || kind==43.) {
    float gust=sin(1.86*clock+.79*p.x+.51*origin.y);
    float x=v.x+gust*(.5-local.y)*.11;
    vec3 leaves=texture2D(grit,vec2(x*9.,p.y*7.)/256.+origin.xy*.17).rgb;
    if(kind==43.) {
      float tail=.19*sin(x*8.+origin.y)+.12*sin(x*21.)+.21*(leaves.g-.5);
      if(local.y<tail+.04) discard;
    }
    if(kind==22. && abs(local.z+.087*gust*(local.x+.5))>.42+.14*sin(local.x*39.)) discard;
    glow=mix(vec3(.006,.027,.019),vec3(.23,.357,.071),smoothstep(.21,1.24,leaves.g+.65*local.y+.16*gust));
    glow+=vec3(.17,.11,.014)*smoothstep(.54,1.12,leaves.r-local.x*.41+local.y*.37);
    bevel=wear=0.;
  } else if(kind==21.) {
    glow=amber*(dims.x>1. ? .52 : .96);
  } else if(kind==44.) {
    shade=.28;
    pigment*=.74+.23*band(fract(local.z*4.)-.5,.11,localAA.z);
    wear=0.;
  } else if(kind==41.) {
    float fold=abs(local.x+local.z);
    pigment*=.61+.39*smoothstep(.0,.35,fold);
    glow=vec3(.45,.275,.132)*(.57+.43*n.z);
    glow+=amber*.25*band(local.y+.43,.055,.082);
    wear=0.;
  } else if(kind==20.) {
    vec2 basin=p.xz+vec2(-38.,92.7+setback.y);
    vec2 st=basin*vec2(.009,.032);
    vec2 ripple=texture2D(grit,st+clock*vec2(.003,.006)).rg+texture2D(grit,st*1.84-clock*.005).gr-1.;
    float swell=sin(1.84*basin.x+5.2*basin.y+2.1*clock+ripple.x);
    float rim=abs(basin.y)/1.86-pow(max(0.,1.-basin.x*basin.x/92.16),.36);
    vec2 slope=.21*ripple+vec2(.04,.115)*swell;
    vec3 reflection=reflect(-ray,normalize(vec3(slope.x,1.,slope.y)));
    float glint=band(basin.x-4.*reflection.x+2.7*ripple.x,.29,2.64);
    vec2 palms=basin+vec2(0.,3.)-2.3*shadowDirection;
    float canopy=min(abs(abs(palms.x)-3.15),abs(abs(palms.x-.45)-8.75)*.63);
    float shadow=smoothstep(.45,1.38,length(vec2(canopy,palms.y))+.29*ripple.x);
    float light=smoothstep(-.19,.79,ripple.y+.44*swell);
    glow=mix(vec3(.002,.106,.147),vec3(.044,.536,.531),smoothstep(-.88,.04,rim+.19*swell));
    glow+=vec3(.16,.33,.34)*light+vec3(1.,.76,.44)*glint*light;
    glow*=.46+.54*shadow;
    glow+=vec3(.29,.42,.42)*smoothstep(-.12,.0,rim);
    glow+=vec3(.39,.36,.28)*pow(max(0.,dot(reflection,sun)),32.);
    glow+=vec3(.05,.14,.11)*band(sin(4.1*basin.x+2.7*ripple.x+swell),.21,.28);
    pigment=vec3(0.);
    bevel=wear=polish=0.;
`;
