const rim=50, capsule=51, highway=52, vehicle=53;
export const berthDeck={length:72,pitch:5,last:35,start:-15,run:40,divisions:20};
const tick=berthDeck.run/berthDeck.divisions;

export function channel(box,beam,amber,signal) {
  const ivory=0xffd294, navy=0x233c4a, teal=0x236473, steel=0xb3b7ab, gold=0xdf902d;
  const road=103;
  const warm=amber.clone().multiplyScalar(.14);
  for(const end of [-1,1]) {
    const z=31*end;
    box(road,.3,z,14.5,1.6,9.9,navy);
    box(road,1.14,z,14.14,.32,9.54,0xab8968);
    box(road,2.34,z,10.82,2.32,5.38,0x736050);
    for(const side of [-1,1]) {
      const x=road+side*4.36;
      beam([x,3,z],[road+side*.63,36,z],1.28,1.46,steel);
      beam([x+side*.64,3,z],[road+side*1.16,36,z],.41,.92,ivory);
      for(const dir of [-1,1]) for(let j=0;j<6;j++){
        const anchor=36-j*1.77;
        beam([road+side*(.64+.14*j),anchor,z],[x,11.3,z+dir*(29.8-j*4.51)],.14,.16,0xdaa860);
      }
      box(x,1.84,z-end*3.46,.27,1.47,.27,navy);
      box(x,2.68,z-end*3.46,.33,.35,.33,amber);
    }
    box(road,36.6,z,2.68,2.36,1.72,ivory);
    box(road,37.93,z,2.72,.24,1.76,signal);
    box(road,21.2,z,4.6,1.01,1.21,steel);
    box(road,9.5,z,9.17,1.39,2.65,steel);
    const gate=61*end;
    box(101,.15,gate,17.7,1.1,10.86,navy);
    box(101,.71,gate,17.44,.26,10.61,0x846d5e);
    box(road,5.56,gate,12.3,9.87,9.87,0x957860,0,0,0,4);
    for(const side of [-1,1]) box(road+side*5.05,12.9,gate,1.72,5.32,9.85,ivory);
    box(road,12.74,64.75*end,10,4.22,1,navy);
    box(road,15.95,gate,13.12,2.86,10.34,0x427b8e,0,0,0,3,.86);
    box(road,17.6,gate,13.33,.48,10.44,steel);
    box(road,14.78,55.78*end,13.11,.15,.34,warm);
    box(road,19.28,gate,7.6,3.03,6.51,navy,0,0,0,4);
    box(road,20.88,gate,8.4,.27,7.08,ivory);
  }
  for(let i=-1;i<=1;i++) {
    const z=i*42;
    box(road,10.59,z,8.63,.84,42.02,0x75838b,0,0,0,highway);
    for(const side of [-1,1]) {
      box(road+side*4.17,11.23,z,.35,.49,42.02,ivory);
      box(road+side*4.19,10.34,z,.32,.14,42,warm);
    }
  }
  for(let j=-5;j<=5;j++){
    const z=j*10;
    box(road,12.47,z,.088,3,.12,navy);
    box(road,14,z,1.44,.095,.23,amber);
  }
  for(let i=0;i<10;i++){
    const side=i%2?1:-1,t=-54+i*11.7;
    const traffic=(z,y,w,h,d,c)=>box(road+side*1.88,y,t+z,w,h,d,c,0,0,0,vehicle,t,side);
    traffic(0,11.68,1.38,1.29,i%3?2.56:4.35,[0xce623b,teal,ivory,0x8c3630][i%4]);
    traffic(1.44*side,11.49,1.44,.96,1.1,navy);
    traffic(1.99*side,11.36,1.26,.17,.09,amber);
  }
  for(const side of [-1,1]){
    const x=side*83;
    for(let j=0;j<5;j++){
      const z=j*15-17;
      const n=(j*13+side+2)%4;
      for(const edge of [-1,1]){
        box(x+edge*4.16,8.91,z,8.73,.28,14.88,[0x62999b,0x8e4932,0x9d8267,0x354d5b][n],-edge*.19,0,0,29);
      }
      box(x,8.87,z,16.8,1.67,14.73,0xb4a383,0,0,0,31);
      box(x,9.86,z-1,1.26,.31,11,navy);
      box(x,10.09,z-1,1.02,.15,10.7,steel);
      box(x-side*8.93,5.41,z,.91,.22,14.15,ivory);
      box(x-side*8.8,5.25,z,1.37,.16,13.93,amber);
    }
    for(const end of [-1,1]){
      const z=end<0?-42:57;
      box(x,1.02,z,18.21,.97,13.8,0x9b664a);
      box(x,6.94,z,13.9,10.83,9.71,0x225463,0,0,0,3,.86);
      box(x,12.3,z,14,.83,10.66,navy);
      box(x,12.76,z,14.1,.13,10.66,warm);
      box(x,15.47,z,10.52,5.78,7.56,0x426b84,0,0,0,3);
      box(x,18.42,z,11,.37,7.99,ivory);
      box(x,18.95,z,5.3,.73,3.63,navy);
      box(x,21.75,z,.28,6.54,.28,steel);
      box(x,25.12,z,.44,.36,.44,signal);
    }
    for(let j=-3;j<=3;j++) {
      const z=j*17+2;
      box(side*93.6,.65,z,.65,.26,16.83,0xb59373);
      box(side*94,.24,z,.44,1.25,.71,navy);
      box(side*94,.96,z,.33,.21,.55,amber);
    }
  }
  const x=-103, h=23, r=19.36;
  box(x,.19,0,19,1.4,49,0x3b4c51);
  box(x,1.01,0,18.77,.34,48.81,0x9d8167);
  box(x,1.99,0,13.71,1.66,22.44,0x1e3d48);
  for(const side of [-1,1]) {
    const a=x+side*4.37;
    box(a,3.09,0,2.46,1.73,20.1,teal);
    box(a,4,0,2.81,.12,20.23,warm);
    for(const dir of [-1,1]) beam([x+side*6.05,1.15,dir*11.7],[a,h,0],.98,1.01,ivory);
  }
  box(x,h,0,11.2,2.08,2.08,navy);
  for(let i=0;i<40;i++){
    const angle=i*Math.PI/20, y=Math.cos(angle), z=Math.sin(angle);
    const rail=(dx,rad,w,d,tint)=>box(x+dx,h+rad*y,rad*z,w,d,.1575*rad,tint,0,0,angle,rim);
    for(const side of [-1,1]) rail(1.18*side,r,.32,.38,side>0?ivory:i%2?warm:steel);
    if(i%2) continue;
    const spoke=(width,depth,offset)=>box(x+offset,h+9.68*y,9.68*z,width,r,depth,0xb1d4db,0,0,angle,rim);
    spoke(.18,.18,0);
    box(x,h+y*r,z*r,3.42,.4,.34,steel,0,0,angle,rim);
    const cabin=(dy,w,d,l,c)=>box(x,h+y*r+dy,z*r,w,d,l,c,0,0,0,capsule,dy);
    cabin(-1.51,3.24,1.67,2.74,i%4?teal:navy);
    cabin(-.59,3.4,.25,2.97,ivory);
    cabin(-2.42,3.33,.21,2.86,gold);
  }
}

export const transferMotion=54;

export const channelMotion=`
  if(kind==${rim}. || kind==${capsule}.){
    float a=clock*.043;
    mat2 turn=mat2(cos(a),sin(a),-sin(a),cos(a));
    vec2 pivot=vec2(23.+(kind==${capsule}.?section.y:0.),0.);
    placement[3].yz=pivot+turn*(placement[3].yz-pivot);
    if(kind==${rim}.) {
      placement[1].yz=turn*placement[1].yz;
      placement[2].yz=turn*placement[2].yz;
    }
  } else if(kind==66.) {
    float a=clock*2.62;
    mat2 antenna=mat2(cos(a),sin(a),-sin(a),cos(a));
    placement[0].xz=antenna*placement[0].xz;
    placement[2].xz=antenna*placement[2].xz;
  } else if(kind==${transferMotion}. || kind==${transferMotion+2}.) {
    kind-=${transferMotion}.;
    placement[3].x+=section.y*(placement[3].z> -29.94?transfer.x:transfer.y);
  } else if(kind==${vehicle}.) {
    placement[3].z+=mod(section.y+clock*section.z*7.7+61.,122.)-61.-section.y;
  }
`;

export const shuttleLight=`
  vec2 dx=site.x-transfer;
  vec2 dz=site.y+vec2(28.89,30.99);
  vec2 reach=max(abs(dx-.52)-3.21,abs(dz-.42)-1.21);
  shade*=.22+.78*smoothstep(-.19,.28,min(reach.x,reach.y));
  vec2 ahead=dx*vec2(1.,-1.)-3.;
  vec2 light=smoothstep(vec2(-.2),vec2(.3),ahead)/(1.+ahead*ahead+5.*dz*dz);
  glow+=amber*.68*(light.x+light.y);
`;

const transportFinish=`
  if(kind>=60.) {
    vec2 q=vec2(local.z*abs(n.x)+local.x*abs(n.z),local.y);
    vec2 blur=vec2(dot(abs(n.xz),localAA.zx),localAA.y);
    float side=1.-abs(n.y);
    float corner=band(abs(q.x)-.46,.038,blur.x);
    float patina=smoothstep(.31,.98,stain.x*.62+chips.r*.48);
    float end=abs(n.x);
    shade=.53+.47*smoothstep(-.5,-.29,local.y);
    wear*=.32;
    if(kind==61. || kind==60.) {
      float cells=kind==61.?mix(5.,9.,end):mix(4.,6.,end);
      float u=q.x*cells;
      float bay=fract(u)-.5;
      float jamb=band(abs(bay)-.5,.055,blur.x*cells);
      float seal=band(q.y-.032,.334,blur.y);
      float port=mix(band(abs(bay),.268,blur.x*cells)*band(q.y,.158,blur.y),seal*(1.-jamb),step(60.5,kind));
      if(kind==60. && dims.x>4.*dims.y) port*=end;
      port*=side;
      float room=fract((floor(u)+2.)*.63+origin.y*.67);
      float curtain=band(q.y+.15,.042,blur.y)*step(room,.36);
      float reflection=smoothstep(-.19,.17,ray.y-.52+.6*q.y+.18*bay+.06*room);
      float pilotX=q.x+.115-.012*sin(.84*clock)-.058*dot(ray.xz,vec2(face.z,-face.x));
      float cap=band(length(vec2(7.7*pilotX,q.y-.145)),.073,blur.y);
      float coat=band(pilotX,.026-.034*q.y,blur.x)*band(q.y+.115,.17,blur.y);
      float pilot=max(cap,coat)*max(0.,n.x)*step(60.5,kind);
      float light=mix(.025,.82,smoothstep(.31,.81,room));
      vec3 panes=mix(vec3(.012,.052,.083),vec3(.062,.229,.328),reflection);
      panes+=vec3(.18,.093,.045)*band(bay+.48*q.y-.22,.068,blur.x*cells);
      float rib=band(abs(q.y)-.34,.03,blur.y);
      float trim=band(q.y+.41,.049,blur.y);
      pigment*=1.-side*(.25*corner+.21*rib+.41*trim);
      pigment=mix(pigment,panes*(1.-.72*pilot),port);
      float pilaster=band(abs(bay)-.31,.045,blur.x*cells);
      glow=amber*light*port*(.72-.58*reflection+.49*curtain)*(1.-.77*pilaster)*(1.-.96*pilot);
      glow+=vec3(.004,.028,.042)*port*reflection;
      float eave=smoothstep(.18,.43,q.y);
      glow+=amber*side*(.61*band(q.y-.38,.025,blur.y))*(.6+.4*chips.g);
      shade*=1.-.57*eave*side;
      polish=.096+.43*port;
    } else if(kind==62. || kind==65.) {
      float arc=smoothstep(.18,.51,abs(q.x));
      float duct=band(abs(q.x)-.33,.036,blur.x);
      float flange=band(abs(fract((q.y+.5)*4.)-.5)-.46,.035,blur.y*4.);
      float belt=band(q.y-.079,.129,blur.y);
      float roundel=length((q-vec2(0.,.079))*vec2(1.,3.22));
      float insignia=band(roundel-.182,.034,blur.x)*abs(n.z);
      insignia+=end*band(q.y-.102+.15*abs(q.x),.018,blur.y)*band(q.x,.27,blur.x);
      float rail=band(q.x+.32,.067,blur.x)*band(abs(fract(q.y*19.)-.5),.127,blur.y*19.);
      if(kind==62.) {
        pigment=mix(pigment,vec3(.047,.134,.178),belt);
        pigment=mix(pigment,vec3(.91,.77,.53),max(insignia,.58*max(rail,duct)));
        pigment*=1.-.19*flange-.22*smoothstep(.17,.32,q.y);
        glow=amber*.52*insignia;
      } else {
        float vent=band(fract(q.y*6.)-.5,.184,blur.y*6.)*band(q.x,.36,blur.x);
        pigment+=vec3(.09,.128,.153)*vent;
        pigment+=vec3(.41,.33,.19)*band(abs(q.y)-.39,.036,blur.y);
      }
      pigment*=.93-.48*arc+.19*patina;
      glow+=vec3(.26,.14,.043)*corner*(.27+.73*radiance);
    } else if(kind==63.) {
      float rim=band(edge,.108,aa);
      float seam=band(fract(local.z*11.)-.5,.036,11.*localAA.z);
      vec2 d=abs(local.xz-vec2(-.162,.276));
      float grate=band(d.x,.14,localAA.x)*band(d.y,.074,localAA.z);
      float foot=length((local.xz-vec2(.18,.019))*vec2(1.,1.74));
      vec2 m=local.xz-vec2(.19,.02);
      float pole=band(m.x-m.y*1.96,.023,localAA.x+2.*localAA.z)*band(m.y-.118,.12,localAA.z);
      pigment*=mix(vec3(.65,.72,.71),vec3(.91,.85,.72),patina);
      pigment*=1.-.29*rim-.17*seam;
      pigment*=1.-.56*max(pole,1.-smoothstep(.082,.17,foot));
      pigment=mix(pigment,vec3(.092,.136,.134)+.19*band(fract(local.x*26.)-.5,.18,26.*localAA.x),grate);
      shade*=.76+.24*smoothstep(.03,.24,edge);
    } else if(kind==64.) {
      float sling=band(abs(local.x)-.31,.043,localAA.x);
      pigment*=.42+.72*smoothstep(-.44,.04,local.y);
      pigment=mix(pigment,vec3(.104,.097,.078),sling);
      pigment+=vec3(.45,.37,.22)*band(abs(local.x)-.21,.036,localAA.x);
    }
  } else if(kind==57.) {
    float gold = step(.84,paint.r);
    float rail = step(${berthDeck.length/2}.,dims.x);
    if(rail>.5 && gold>.5){
      float reflector = band(mod(p.x+2.5,5.)-2.5,.19,aa);
      float rim=step(.12,dims.y);
      float enamel=1.-.31*rim;
      glow=paint*enamel*(.84+.38*reflector);
      pigment=paint*(.23+.28*rim);
    } else {
      float strip = mix(.35,1.,max(abs(n.y),band(local.y,.18,localAA.y)));
      if(rail>.5) {
        pigment=paint*(.59+.41*strip);
      } else {
        float post = step(.78,dims.y);
        float high = mix(v.z,v.y,post);
        float trim = band(high,post>.5?.065:.8,aa);
        float key = band(high,.041,aa);
        float shoe = smoothstep(.24,.47,-local.y)*post;
        float stripe = 2.74*(high+v.x+post*v.z);
        float pitch = 2.74*(filterSize.x*dims.x+filterSize.z*dims.z+post*filterSize.y*dims.y);
        float tape = paintLines(stripe,.49,pitch);
        float beacon = mix(.13+.87*tape,1.,key);
        pigment = mix(paint,vec3(.019,.032,.042),max(shoe,trim*(1.-tape)*.81));
        pigment = mix(pigment,vec3(.92,.84,.56),.78*key);
        glow = paint*mix(.32,.84,gold)*(strip*(.40+.60*beacon)*(1.-shoe));
      }
    }
    polish=mix(.33,.18,rail);
    wear*=.16;
  } else if(kind==55.) {
    float banding=band(local.y,.161,localAA.y);
    pigment=mix(pigment,p.x>0.?vec3(.89,.065,.016):vec3(.012,.339,.151),banding);
    pigment*=1.-.49*smoothstep(.22,.5,local.y);
    glow=amber*band(abs(local.y)-.31,.019,localAA.y)*.71;
  } else if(kind==${capsule}. || kind==${vehicle}.) {
    float aperture=band(local.y-.08,.21,localAA.y)*(1.-abs(face.y));
    float upright=band(fract((v.x+v.z)*.92)-.5,.045,aa);
    float glass=aperture*(1.-upright);
    glow+=mix(vec3(.052,.216,.35),vec3(.97,.566,.182),step(.17,stain.y))*glass;
    pigment*=1.-.71*glass;
    polish=.5;
  } else if(kind==${highway}.) {
    float line=max(band(abs(v.x)-3.64,.081,aa),band(v.x,.06,aa));
    float dash=smoothstep(.25,.29,abs(fract(p.z*.2)-.5));
    line=max(line,band(abs(v.x)-1.92,.04,aa)*dash);
    pigment=mix(pigment,vec3(.95,.78,.52),line*abs(face.y));
    glow=.072*abs(face.y)*vec3(.61,.76,.91);
  }
`;

export const channelFinish=`
  } else if(kind==1. || (kind>=6. && kind<15.)) {
    vec3 pavement = texture2D(asphalt,uv*.094).rgb;
    float patches = stain.b*.6+chips.g*.4;
    pigment = (pavement*.69+vec3(.006,.011,.018))*(.37+patches);
    polish = .21*smoothstep(.46,.81,patches);
    if(kind==1.) {
      vec2 site = terminal(p.xz);
      vec2 mark = vec2(abs(site.x)-39.68,site.y+29.9);
      float road = min(abs(mark.x),abs(mark.y));
      float along = abs(mark.x)<abs(mark.y)?site.y:site.x;
      vec2 span = abs(mark.x)<abs(mark.y)?footprint.zx:footprint.xz;
      float stripe = band(road,.074,aa)*paintLines(along*.28,.5,span.x*.28);
      stripe += band(road-2.,.08,aa);
      float apron = band(road-1.63,.27,aa)*paintLines(along*.95+road,.5,span.x*.95+span.y);
      pigment *= 1.-.32*band(road-1.,.24,aa);
      pigment += (stripe*vec3(.42,.38,.27)+apron*vec3(.62,.32,.048))*(1.-wear);
      shade = 1.-.86*max(yardShade(site),craneShade(vec2(p.x,p.z+setback.y)));
      if(abs(mark.y)<4.2 && abs(site.x)<16.) {
        ${shuttleLight}
      }
      float post=abs(mark.x)<abs(mark.y)?length(vec2(mark.x-2.55,mod(site.y+20.525,16.25)-8.125)):
        length(vec2(min(abs(abs(site.x+.5)-36.5),abs(abs(site.x+1.5)-12.5)),mark.y+2.27));
      glow+=amber*(.016+.29*patches)*max(0.,1.-post*.18)*max(0.,1.-post*.18)*shade;
    } else {
      float across = abs(v.z);
      float joint = abs(mod(p.x+1.,4.)-2.);
      float rail = band(across-.91,.06,aa);
      float drain = band(across-1.155,.112,aa);
      float grooves = .5+(.5-paintLines(p.x*3.,.47,footprint.x*3.))*band(aa,.101,.066);
      float ruler = p.x/berthScale;
      float blur = aa/berthScale;
      float measure = abs(mod(ruler+${tick/2-berthDeck.start}.,${tick}.)-${tick/2}.);
      float rule = band(measure,.022,blur)*band(ruler-${berthDeck.start+berthDeck.run/2}.,${berthDeck.run/2+.05},blur)*band(across,1.225,aa);
      float pores=dot(chips.rb,vec2(.23,.17))-.2;
      float crack=band(joint-.12-.04*chips.g,.017,aa);
      float concrete=clamp(.57+.4*(patches-.5)+pores,.21,.9);
      float damp=smoothstep(.46,.73,.7*stain.r+.3*patches+.06*pores-.13*across);
      float tyre=band(across-.72-.025*sin(v.x*1.52),.128,aa+.09);
      float scuff=band(across-.69,.063,aa)*smoothstep(.32,.73,patches);
      pigment = mix(pigment,vec3(.134,.136,.143)*concrete,.56);
      pigment *= 1.-.24*tyre-.22*crack-.19*damp;
      pigment += vec3(.036,.031,.018)*scuff;
      pigment = mix(pigment,vec3(.018,.027,.044),rule);
      pigment += vec3(.14,.11,.08)*band(measure-.045,.015,blur)*rule;
      pigment *= 1.-.64*max(band(joint,.058,aa),drain*(.52+.48*grooves));
      pigment = mix(pigment,vec3(.174,.14,.108),rail*.54);
      float lane = band(across-1.386,.084,aa);
      float hatch = paintLines(v.z*.66+p.x*.82,.48,footprint.z*.66+footprint.x*.82)*band(${berthDeck.length/2}.-min(p.x+${berthDeck.length/2}.,reaches[int(kind-6.+.5)]-p.x)-34.96,.98,aa);
      float socket = band(joint,.16,aa)*band(across-.71,.105,aa);
      pigment += mix(vec3(.78,.37,.052),vec3(.84,.71,.49),step(14.,-p.x))
        *max(max(lane,hatch),socket)*(.49+.5*chips.z)*(1.-wear);
      float start = ${berthDeck.start}.*berthScale, end = ends[int(kind-6.+.5)];
      vec2 toward = vec2(p.x,v.z)-clamp((v.z+.95)/shadowDirection.y,0.,1.46)*shadowDirection;
      float shadow = max(max(start-toward.x,toward.x-end),abs(toward.y)-.95);
      float activeRow = step(${berthDeck.start+.00001}*berthScale,end);
      shade = mix(1.,.12+.88*smoothstep(-.05,.29,shadow),activeRow);
      float lamp = length(vec2(mod(p.x+2.5,5.)-2.5,across-1.34));
      float post=length(vec2(mod(p.x+2.31,5.)-2.5,abs(v.z-.18)-1.31));
      float contact=max(abs(v.z)-.95,max(start-p.x,p.x-end));
      float dry=activeRow*(1.-smoothstep(-.12,.23,contact+.029*chips.r));
      float pillar=1.-smoothstep(.12,.39,post);
      shade*=1.-.74*max(dry,pillar);
      pigment*=1.-.39*max(dry,pillar);
      float glint=band(mod(p.x+2.5,5.)-2.5,.073,aa+.04);
      float streak=band(across-1.,.54,aa+.27)*glint;
      polish+=.54*damp;
      glow = amber*(.16*max(0.,1.-lamp*1.24)+.14*streak*(.24+damp))*(1.-wear);
      glow += vec3(.025,.045,.085)*damp*pow(1.-min(1.,abs(ray.y)),2.)*shade;
    }
    if(kind==1.) shade*=hoistShade(p.xz,p.y);
  } else if(kind==2.) {
    float pitch=11.;
    float rib=fract((local.x+.5)*pitch);
    float blur=pitch*filterSize.x;
    float resolve=1.-smoothstep(.26,.94,blur);
    float flank=smoothstep(.054,.13,edge)*(1.-abs(n.x))*resolve;
    float cove=band(rib-.5,.207,.086+.32*blur);
    float ridge=band(abs(rib-.5)-.215,.059,.067+.4*blur);
    float fall=sign(rib-.5)*ridge*flank;
    float side=abs(n.z);
    float rim=band(edge-.09,.023,aa);
    vec3 slopeNormal=normalize(face+vec3(fall,0.,0.)*.82);
    float highlight=max(0.,dot(halfRay,slopeNormal));
    radiance=max(0.,dot(sun,slopeNormal));
    float sheen=highlight*highlight;
    sheen*=sheen;
    sheen*=sheen;
    glow+=vec3(1.,.68,.37)*(.22*sheen*sheen+.083*max(0.,fall))*(.45+.63*chips.g)*flank;
    pigment*=.92+flank*(.18-.49*cove);
    pigment*=.66+.34*smoothstep(.025,.16,edge)+.17*rim;
    float doors = step(.45,abs(n.x));
    float endGrain = abs(local.z);
    float rustDrip = smoothstep(.67,.87,texture2D(grit,vec2(v.x+v.z,.092*v.y)*.089+paint.rg*.19).r);
    float decal=0., corner=0.;
    if(side>0.) {
      vec2 plate = abs(v.xy-vec2(.5*dims.x-.53,.26));
      float stencil=band(plate.x,.31,aa)*band(plate.y,.117,aa)*side;
      float serial=band(plate.y,.017,aa)+.67*band(plate.y-.057,.011,aa);
      decal=stencil*(1.-.55*serial);
      float stripe=band(v.y+.54,.037,aa)*band(abs(v.x)-.31*dims.x,.28,aa)*side;
      float vent=band(v.x+.37*dims.x,.135,aa)*band(v.y-.47,.074,aa)*side;
      pigment=mix(pigment,vec3(.057,.062,.071),vent);
      pigment+=vec3(.96,.46,.084)*stripe;
    }
    if(abs(n.y)>0.) {
      float tab=band(local.x+.34,.066,filterSize.x)*band(local.z+.27,.086,filterSize.z)*abs(n.y);
      corner=band(abs(local.x)-.478,.025,filterSize.x)*band(endGrain-.448,.064,filterSize.z)*abs(n.y);
      decal=max(tab,decal);
    }
    float lock=0., hinge=0.;
    if(doors>0.) {
      lock=max(band(endGrain-.34,.019,localAA.z),band(endGrain-.104,.018,localAA.z));
      hinge=band(endGrain-.467,.043,localAA.z)*band(abs(local.y)-.31,.036,localAA.y);
      pigment*=1.-.79*band(v.z,.029,aa);
      pigment*=1.-.28*band(abs(endGrain-.215),.126,localAA.z)*band(local.y,.418,localAA.y);
    }
    pigment+=vec3(.067,.102,.169)*(1.-cove)*flank*.22;
    pigment = mix(pigment,vec3(.64,.58,.46),.82*max(lock,hinge));
    pigment = mix(pigment,vec3(.84,.76,.58),.86*decal);
    pigment = mix(pigment,vec3(.16,.124,.081),corner);
    float faded = max(0.,face.y)*smoothstep(.34,.83,stain.r);
    pigment = mix(pigment,vec3(.58,.51,.39),.093*faded);
    wear += (.27*rustDrip+.17*chips.r)*(1.-abs(face.y))*(1.-smoothstep(.04,.41,edge));
    shade = .29+.71*smoothstep(-.53,-.27,local.y);
    polish = .102+.24*lock;
  } else if(kind>=${capsule}.) {
    ${transportFinish}
`;
