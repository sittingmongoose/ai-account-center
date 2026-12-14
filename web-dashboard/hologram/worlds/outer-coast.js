export const coastProfile=`
  uniform float capeTurn;
  float bluff(float a) {
    float ridge=.012+.025*sin(a*7.+1.77)+.013*cos(17.*a+1.1)+.0037*sin(109.*a);
    return mix(-.006,ridge,smoothstep(.1,.42,abs(sin(a+.064))));
  }
  float village(float a,float h,float noise) {
    float town=smoothstep(.28,.83,.59*cos(18.*a-.25)+.48*cos(41.*a)+noise);
    float road=fract(a*.15915494)*1080.;
    float block=floor(road);
    float random=fract((block*.137+17.)*fract(block*.164));
    float dots=smoothstep(.46,.74,random)*(1.-smoothstep(.035,.267,abs(fract(road)-.5)));
    return town*(.008+1.85*dots)*exp(-abs(h-.005*random)*730.);
  }
`;

export const breakersSky=`
  ${coastProfile}
  vec3 headlands(vec3 air,float bearing,float h) {
    vec3 fog=mix(vec3(.026,.072,.126),vec3(.474,.672,.792),daylight);
    fog=mix(fog,vec3(.6,.27,.293),.83*twilight);
    air=mix(fog,air,smoothstep(-.019,.078,h));
    float blur=max(.0012,.61*fwidth(h));
    float a=bearing+capeTurn;
    vec2 coast=vec2(sin(a),cos(a));
    vec3 gravel=clamp((texture2D(grain,.83*coast).rgb-vec3(.498,.492,.982))*18.,-.65,.65);
    vec2 vein=clamp((texture2D(grain,coast*vec2(1.75,2.17)+h*vec2(-1.4,2.08)).rg-vec2(.498,.492))*16.,-.68,.68);
    float mass=.62*sin(4.*a+.1)+.41*sin(10.*a+2.44)+.24*cos(19.*a)+.068*sin(42.*a);
    float spine=77.*a+1.91*sin(27.*a)+.74*gravel.g;
    float peak=.018+.052*mass+.006*sin(spine)+.003*cos(177.*a)+.011*gravel.g;
    float rear=1.-smoothstep(peak-blur,peak+blur,h);
    vec3 rock=mix(vec3(.002,.006,.017),vec3(.016,.056,.091),daylight);
    float relief=smoothstep(.004,.067,h);
    float ribs=spine-41.*h+.82*vein.r;
    float fold=clamp(.41+.25*sin(ribs)+.22*cos(143.*a+86.*h+vein.r)+.41*gravel.r+.58*vein.y,0.,1.);
    vec3 facet=mix(rock,fog,.086+.22*exp(-max(h,0.)*36.)+.06*relief*fold);
    vec3 sunlit=mix(vec3(.013,.044,.091),vec3(.162,.189,.218),daylight);
    sunlit=mix(sunlit,vec3(.311,.124,.089),twilight);
    float height=h/max(.012,peak);
    facet+=sunlit*smoothstep(.51,.86,fold)*smoothstep(.1,.81,height+.4*vein.r);
    float saddle=.004+.034*mass+.013*cos(9.*a+.3)+.006*sin(a*27.+gravel.g)+.012*gravel.r+.003*cos(146.*a);
    vec3 spur=mix(rock,facet,.22+.26*fold+.21*exp(-37.*max(h,0.))+.14*vein.r);
    air=mix(mix(air,facet,rear),spur,1.-smoothstep(saddle-blur,saddle+blur,h));
    float ridge=bluff(a)+.009*gravel.r;
    float rim=1.-smoothstep(ridge-blur,ridge+blur,h);
    vec3 front=mix(rock,fog,.049+.117*smoothstep(.0,.034,h)+.067*(vein.x+gravel.g));
    front+=sunlit*.19*smoothstep(.22,.81,vein.r+gravel.g+.31*fold)*smoothstep(.001,.018,h);
    float tide=.0041+.0025*sin(a*67.+.5)+.0019*gravel.b;
    float lamps=village(a,h-tide,.29*gravel.r)*smoothstep(.002,.014,ridge);
    front+=vec3(1.34,.58,.223)*lamps*(1.-.92*daylight);
    return mix(air,front,rim);
  }
`;
