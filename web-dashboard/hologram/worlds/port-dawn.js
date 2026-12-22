export const dawn = `
  uniform vec4 portAxis;
  uniform vec2 swing;
  uniform vec3 skySlope;
  const vec2 eastLight=vec2(-.09262337,-.99570122);
  const float wharfTop=6.6;
  vec3 skyLine(vec3 ray){
    float run=dot(ray.xz,portAxis.xy);
    float stretch=(portAxis.z*(1.-.635*portAxis.w)-dot(eye.xz,portAxis.xy))/max(.000001,run);
    vec3 meet=eye+ray*stretch;
    meet-=skySlope*meet.y;
    float distanceToSky=max(.01,length(meet.xz));
    return vec3(meet.xz/distanceToSky,atan(meet.y,distanceToSky)*129.);
  }
  float sunArc(vec2 bearing){
    return dot(bearing,vec2(-eastLight.y,eastLight.x));
  }
  vec3 parcel(float lot){
    vec3 p=fract(lot*vec3(.1031,.103,.0973));
    p+=dot(p,p.yzx+33.33);
    return fract((p.xxy+p.yzz)*p.zyx);
  }
  float inlet(vec2 bearing){
    return 1.-smoothstep(.982,.999,dot(bearing,eastLight));
  }
  vec3 wharf(float roll,float y,float aa){
    float district=roll*(76./6.28318530718)+.5+.24*sin(roll*8.);
    vec3 zone=parcel(mod(floor(district),76.)+11.);
    float frontage=fract(district);
    float lot=frontage*13.;
    vec3 seed=parcel(mod(floor(district)*13.+floor(lot),988.)+91.);
    float x=fract(lot)-.5;
    float span=abs(x+.13*(seed.z-.5));
    float town=smoothstep(.3,.84,zone.y+.33*(seed.z-.5)-.35*abs(frontage-.5));
    float crown=.42+town*(.75+seed.x*seed.x*(1.68+2.1*zone.z));
    float shoulder=span-.18-.23*seed.z;
    float roof=crown*(1.-.58*smoothstep(-.074,.074,shoulder))-.23*span;
    roof+=step(.76,seed.y)*(1.-smoothstep(.038,.16,span))*town*.73;
    float shed=.12+seed.z*.38+.18*zone.x;
    float skyline=max(shed,roof);
    float cover=1.-smoothstep(skyline-aa,skyline+aa,y);
    float quay=1.-smoothstep(shed-aa,shed+aa,y);
    float face=mix(.12+.27*seed.y+.27*smoothstep(.02,.19,x),.26*seed.x,quay);
    float glimmer=smoothstep(.69,.97,seed.y)*(1.-smoothstep(.03,.29,span));
    float lamp=glimmer*(1.-smoothstep(.0,.24,abs(y-shed+.062)));
    lamp+=glimmer*.36*town*(1.-smoothstep(.0,.21,abs(y-roof+.14)));
    if(zone.y<.42){
      float size=.77+.46*zone.z;
      vec2 crane=vec2((frontage-.5)*10.665,y)/size;
      float reach=mix(-1.,1.,step(.5,zone.x))*crane.x+zone.y*4.-.39;
      float deck=1.94+1.18*zone.x;
      float level=crane.y-deck;
      float rake=.035+.36*zone.y;
      float legs=max(abs(abs(reach)-.66+.098*crane.y)-.106,level);
      float boom=max(abs(level-max(0.,reach)*rake)-.086,abs(reach-.83)-2.38);
      float cabin=max(abs(reach+.39)-.51,abs(level-.14)-.245);
      float mast=max(abs(reach+.31*level)-.073,abs(level-.66)-.78);
      float cable=max(abs(level-1.39+(reach+.43)*(.46-.86*rake))-.043,abs(reach-1.09)-1.52);
      float steel=min(min(legs,boom),min(cabin,min(mast,cable)));
      float frame=1.-smoothstep(-aa,aa,steel*size);
      cover=max(cover,frame);
      face=mix(face,.09+.28*step(.0,level),frame);
      lamp+=.69*(1.-smoothstep(.0,.24,length(vec2(reach+.43,level-1.39))));
    }
    return vec3(cover,face,lamp);
  }
  vec3 cloudBearing(float roll){
    float lee=smoothstep(.52,1.28,abs(roll));
    float drift=.019*sin(clock*.0247);
    float back=roll-sign(roll)*3.141592654;
    return vec3(photoLongitude(.605+drift+roll*.352),.441+drift+back*.149,lee);
  }
  vec3 estuary(vec3 ray){
    vec3 view=skyLine(ray);
    float altitude=max(0.,view.z);
    float warmth=pow(max(0.,dot(view.xy,eastLight)),4.);
    float roll=atan(view.x,-view.y);
    vec3 bearing=cloudBearing(roll);
    float lee=bearing.z;
    float cloudHeight=altitude*(.0126+.0031*lee);
    float vertical=.057+.904*cloudHeight/sqrt(.82+cloudHeight*cloudHeight);
    vertical+=lee*.105*(1.-vertical);
    vec3 hazeColor=mix(vec3(.912,.685,.626),vec3(1.93,.932,.402),warmth);
    vec3 plate=photoSample(sunrise,bearing,vertical);
    vec3 sky=(exp2(plate*8.)-1.)*.0625;
    sky*=mix(vec3(.32,.535,.91),vec3(.795,.675,.596),warmth);
    sky=sky/(1.+.16*max(sky.r,max(sky.g,sky.b)));
    if(lee>0.) {
      float cloud=smoothstep(-.117,.086,plate.r-plate.b);
      vec3 morning=mix(vec3(.495,.427,.608),vec3(.076,.205,.416),smoothstep(6.,36.,altitude));
      float silver=smoothstep(.17,.42,plate.r);
      morning+=vec3(.82,.361,.19)*cloud*(.17+.69*silver);
      vec3 veilLight=vec3(.21,.385,.67)*sky;
      sky=mix(sky,morning*.74+veilLight*.71,lee);
    }
    sky=mix(sky,hazeColor,.7*exp(-.103*altitude));
    if(warmth>0.) {
      float foreshorten=portAxis.w>0.?max(.38,length(ray.xz)/length(ray)):1.;
      float solar=129.*length(vec2(sunArc(view.xy),foreshorten*(altitude/129.-.04648)));
      sky+=warmth*vec3(1.,.54,.182)*(1.19*exp(-solar*.054)+7.*(1.-smoothstep(3.88,4.32,solar)));
    }
    vec3 forest=texture2D(sea,view.xy*.89).rgb-.5;
    float aa=clamp(.62*fwidth(view.z),.105,.37);
    float channel=inlet(view.xy);
    if(altitude>14. || channel==0.) return sky;
    float swell=.39*sin(roll*9.+.2)+.24*cos(roll*23.)+.087*sin(roll*51.+1.9)+.027*sin(roll*143.);
    float height=(7.9+6.8*swell+forest.g*.91+forest.b*.37)*channel;
    float mountain=1.-smoothstep(height-aa,height+aa,altitude);
    vec3 summit=mix(vec3(.161,.204,.354),vec3(.736,.378,.198),warmth);
    float veil=exp(-altitude*.18);
    sky=mix(sky,mix(summit,hazeColor,.14+.44*veil),mountain*.81);
    if(altitude>=9.3) return sky;
    float spur=(4.83+2.17*sin(roll*14.+.1)+1.09*cos(roll*34.)+.39*sin(roll*113.)+.84*forest.r)*channel;
    float bluff=1.-smoothstep(spur-aa,spur+aa,altitude);
    sky=mix(sky,mix(summit*.74,hazeColor,.09+.37*veil),bluff*.83);
    if(altitude>=wharfTop) return sky;
    float ridge=(2.97+1.23*cos(roll*11.+.46)+.63*sin(roll*37.)+.43*sin(roll*82.+.4)+forest.b*1.47)*channel;
    float nearSide=1.-smoothstep(ridge-aa,ridge+aa,altitude);
    vec3 coast=mix(vec3(.046,.118,.164),vec3(.401,.189,.105),warmth);
    float mist=exp(-altitude*.61);
    sky=mix(sky,mix(coast,hazeColor,.081+.18*mist+.037*forest.r),nearSide);
    vec3 quay=wharf(roll,altitude,aa);
    vec3 wall=mix(coast*.49,hazeColor,.032+.154*quay.y+.025*altitude);
    wall+=vec3(.138,.073,.031)*quay.y*quay.y;
    sky=mix(sky,wall,channel*quay.x);
    sky+=vec3(1.56,.68,.19)*quay.z*channel;
    return sky;
  }
`;

export const rollingLight = `
  vec3 landingLight(vec3 water,vec2 site,vec2 drift,vec2 slope,float crest) {
    vec2 quay=vec2(abs(site.x),site.y);
    vec2 light=quay+vec2(sign(site.x),1.)*(drift*5.32+2.3*slope)-vec2(39.71,62.4);
    float wall=max(37.-quay.x,quay.y-65.);
    vec3 signal=site.x>0.?vec3(2.31,.14,.034):vec3(.062,1.67,.75);
    float contact=exp(-abs(wall-.53+1.32*slope.y)*2.25);
    float glow=max(0.,1.-length(light*vec2(.31,.23)));
    float falloff=smoothstep(21.,32.,quay.x)*(1.-smoothstep(81.,88.,quay.x));
    falloff*=1.-smoothstep(9.,13.,abs(quay.y-65.));
    return water+falloff*((vec3(.174,.21,.24)*crest-.48*water)*contact+
      signal*glow*glow*smoothstep(.12,.69,crest));
  }
  vec3 straitLights(vec3 water,vec2 site,vec2 drift,vec2 slope,float crest) {
    float grain=smoothstep(.23,.67,crest);
    float d=abs(site.x)-94.;
    float bank=max(d,abs(site.y-2.5)-62.5);
    vec2 glint=site+drift*2.+slope*.7;
    float lamp=abs(fract((glint.y-2.)/17.+.5)-.5)*17.;
    float baffle=exp(-.39*max(0.,bank));
    water*=1.-.61*baffle;
    water+=vec3(.72,.33,.13)*exp(-.93*lamp)*grain*baffle;
    if(site.x>0.){
      vec2 road=site+drift*10.8;
      float girder=abs(road.x-103.);
      float span=1.-smoothstep(61.,64.,abs(road.y));
      float shadow=abs(site.x-111.+slope.y*1.39);
      water*=1.-.39*span*(1.-smoothstep(2.7,5.9,shadow));
      water=mix(water,vec3(.013,.059,.091),span*.65*(1.-smoothstep(3.5,5.,girder)));
      water+=amber*grain*span*exp(-abs(girder-4.15)*1.7)*.41;
      vec2 distance=abs(vec2(site.x-103.,abs(site.y)-31.))-vec2(7.4,4.9);
      float wall=max(distance.x,distance.y);
      water*=.32+.68*smoothstep(.0,2.3,wall+.43*slope.y);
      water+=vec3(.21,.29,.32)*exp(-abs(wall-.69+slope.y)*1.9)*grain;
    }else{
      vec2 pane=site+drift*11.;
      float halo=abs(length(vec2(pane.x+103.,pane.y)*vec2(1.65,1.))-18.89);
      water+=amber*grain*.23*exp(-.69*halo);
    }
    return water;
  }

  vec3 openWater(float depth,vec3 n,vec3 ray,vec3 reflected,float crest,float foam,float pixel){
    vec3 view=skyLine(-ray);
    float leeway=dot(view.xy,eastLight);
    float hot=pow(max(0.,leeway),8.);
    float field=smoothstep(.18,.94,depth);
    float angle=atan(max(.000001,abs(reflected.x)),-reflected.z);
    vec3 bearing=cloudBearing(reflected.x<0.?-angle:angle);
    float vertical=clamp(.06+.84*reflected.y,.02,.97);
    vec3 dawn=photoSample(sunrise,bearing,vertical+bearing.z*.105*(1.-vertical));
    dawn=(exp2(dawn*8.)-1.)*.0625;
    dawn/=1.+.85*max(dawn.r,max(dawn.g,dawn.b));
    float grazing=1.-clamp(dot(n,ray),0.,1.);
    float fresnel=.055+.94*grazing*grazing*grazing*grazing*grazing;
    float facet=.18*foam-dot(n.xz,view.xy);
    float swell=clamp(.31+.28*crest+2.23*facet,.0,1.);
    vec3 deep=mix(vec3(.003,.028,.043),vec3(.007,.139,.157),crest);
    vec3 air=vec3(.026,.191,.263)+field*vec3(.033,.085,.097);
    air+=dawn*vec3(.049,.11,.136);
    vec3 water=mix(deep,air,min(.84,fresnel*.83+.16*swell+field*(.055+.28*swell)));
    float mist=smoothstep(-18.+facet*9.,0.,view.z);
    vec3 light=mix(vec3(.161,.338,.448),vec3(.36,.408,.369),hot);
    water=mix(water,light*(.39+.31*swell),mist*.68);
    float flash=smoothstep(.117,.276,facet);
    water+=mix(vec3(.49,.79,1.),vec3(1.,.74,.51),hot)*flash*flash*(.086+.33*field);
    float inv=inversesqrt(1.+min(3.6,pixel*pixel*6.));
    if(hot>0.) {
      float glint=abs(sunArc(view.xy)+sunArc(n.xz)*(.79-.27*field)+.042*foam);
      glint*=inv;
      vec3 gleam=vec3(1.,.56,.218)*hot*inv*exp(-glint*17.4);
      float shine=smoothstep(.028,.157,.14*foam-dot(n.xz,eastLight));
      float slit=1.-smoothstep(.014,.051,glint);
      water+=gleam*(.015+.037*field+shine*(.84+slit*1.28))*(.46+.93*field-.65*mist);
    }
    float satin=clamp(dot(reflected,vec3(eastLight.x*.7924,.61,eastLight.y*.7924)),0.,1.);
    float broken=clamp(.21+.8*crest-1.73*facet,.03,1.);
    water+=vec3(1.,.655,.323)*broken*(.093*pow(satin,38.)+.71*inv*inv*pow(satin,431.*inv*inv));
    if(view.z> -9.){
      float stretch=-view.z;
      float y=stretch*clamp(.72+facet*1.84+.49*foam,.09,1.43);
      float reflection=smoothstep(-9.,0.,view.z)*inlet(view.xy);
      if(y<wharfTop && reflection>0.) {
        float ripples=sunArc(n.xz)*.009+foam*.004;
        float roll=atan(view.x,-view.y)+ripples*(.19+.43*stretch);
        vec3 quay=wharf(roll,y,.18+.05*stretch);
        water=mix(water,light*(.11+.26*quay.y),reflection*quay.x*.69);
        water+=vec3(1.,.47,.16)*quay.z*(.77+.85*flash)*reflection;
      }
    }
    return water;
  }
`;
