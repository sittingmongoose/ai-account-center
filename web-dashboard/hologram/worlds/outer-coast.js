export const coastProfile=`
  uniform float capeTurn;
  vec3 seaMist() {
    vec3 fog=mix(vec3(.026,.072,.126),vec3(.474,.672,.792),daylight);
    return mix(fog,vec3(.6,.27,.293),.83*twilight);
  }
  float clearOf(float h) {
    return smoothstep(-.019,.078,h);
  }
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
  vec3 headlands(vec3 air,float bearing,float h,float pixel,vec2 lights) {
    float source=mix(lights.x,lights.y,max(daylight,twilight));
    float side=clamp(4.*(bearing-source),-1.,1.);
    vec3 fog=seaMist();
    air=mix(fog,air,clearOf(h));
    float blur=max(.0012,.61*pixel);
    float a=bearing+capeTurn;
    vec2 coast=vec2(sin(a),cos(a));
    vec3 gravel=clamp((texture2D(grain,.83*coast).rgb-vec3(.498,.492,.982))*18.,-.65,.65);
    float rise=10.*a+2.44;
    float bay=sin(rise);
    float stone=texture2D(moonRock,vec2(7.*.15915494*a,.35+2.2*h+.076*bay)).g-.70;
    float mass=.62*sin(4.*a+.1)+.41*bay+.24*cos(19.*a)+.068*sin(42.*a);
    float shoulder=sin(27.*a+1.74*bay);
    float spine=71.*a+2.37*shoulder;
    float crag=sin(spine);
    float peak=.018+.05*mass+.007*crag+.003*cos(177.*a+1.8*crag)+.009*gravel.g;
    float rear=1.-smoothstep(peak-blur,peak+blur,h);
    float saddle=.006+.031*mass+.014*cos(9.*a+.3)+.008*shoulder+.009*gravel.r+.003*cos(146.*a+2.*bay);
    float slope=.33*cos(rise)-.37*sin(19.*a)+.3*cos(spine);
    float face=.46+.51*side*slope+.65*stone;
    float mist=exp(-max(h+.014,0.)*38.);
    float crest=clamp(1.-32.*(peak-h)+stone,0.,1.);
    vec3 rock=mix(vec3(.002,.006,.017),vec3(.016,.056,.091),daylight);
    vec3 rimLight=mix(vec3(.014,.049,.089),vec3(.14,.181,.194),daylight);
    rimLight=mix(rimLight,vec3(.29,.109,.068),twilight);
    vec3 facet=mix(rock,fog,.205+.46*mist+.18*stone)+rimLight*face*(.22+.78*crest);
    vec3 spur=mix(rock,fog,.091+.29*mist+.16*stone)+rimLight*(.23*face);
    air=mix(mix(air,facet,rear),spur,1.-smoothstep(saddle-blur,saddle+blur,h));
    float ridge=bluff(a)+.009*gravel.r;
    float rim=1.-smoothstep(ridge-blur,ridge+blur,h);
    vec3 front=mix(rock,fog,.022+.126*mist+.09*stone)+rimLight*(.13*face);
    float tide=.0041+.0025*sin(a*67.+.5)+.0019*gravel.b;
    float lamps=village(a,h-tide,.29*gravel.r)*smoothstep(.002,.014,ridge);
    air=mix(mix(air,front,rim),fog,.5*exp(-70.*max(h,0.)));
    return air+vec3(1.34,.58,.223)*(rim*lamps*(1.-.92*daylight));
  }
`;
