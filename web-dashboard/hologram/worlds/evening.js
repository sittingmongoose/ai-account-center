export const evening=`
  float eveningVapor(vec2 p){
    vec2 f=fract(p);
    return texture2D(panorama,(floor(p)+f*f*(3.-2.*f)+.5)/128.).r;
  }
  vec3 twilight(vec3 ray,vec4 center,float heading,float time) {
    vec3 origin=cameraPosition-center.xyz;
    float baseline=atan(origin.y,origin.z+96.*center.w);
    vec2 plane=vec2(asin(clamp(ray.x,-1.,1.)),atan(ray.y,-ray.z));
    float spin=sin(heading);
    plane.y+=baseline;
    plane.x+=atan(origin.x,origin.z+113.*center.w);
    vec2 p=plane*(outlook>.6 ? 3.35 : 1.42);
    p.x+=.39*spin+.14*(cos(heading)-1.);
    float height=p.y;
    vec2 layer=p*vec2(5.6,25.5)+vec2(-time*.069,.47*sin(3.2*p.x))+.583;
    float coarse=eveningVapor(layer);
    float cloud=eveningVapor(layer*2.51+vec2(time*.071,coarse));
    float middle=eveningVapor(layer*6.31+2.3*vec2(cloud,coarse));
    float detail=eveningVapor(layer*15.3+vec2(1.9*middle,time*.043));
    float mist=.47*coarse+.28*cloud+.17*middle+.08*detail;
    float moisture=smoothstep(.291,.746,mist);
    float rim=exp(-34.*abs(mist-.438));
    float gap=exp(-1.8*abs(p.x+.32)-6.7*abs(height-.018));
    float skyline=smoothstep(-.058,.374,height);
    vec3 haze=mix(vec3(.152,.131,.245),vec3(.315,.20,.241),gap);
    vec3 sky=mix(haze,vec3(.009,.026,.098),skyline);
    vec3 wet=mix(vec3(.092,.103,.19),vec3(.019,.041,.109),skyline);
    sky=mix(sky,wet,moisture*(.42+.39*skyline));
    sky+=vec3(.44,.177,.081)*gap*(.46+.27*rim+.21*detail)*(1.-.57*moisture);
    vec2 satellite=p-vec2(.275,.196);
    float d=length(satellite);
    float moon=1.-smoothstep(.0115,.0133,d);
    float shade=smoothstep(.0117,.0137,length(satellite-vec2(.0054,.0036)));
    vec3 silver=vec3(.72,.81,1.);
    float ice=moon*(.078+shade*2.7)+.285*exp(-43.*d)+.126*exp(-11.*d);
    sky+=silver*ice*(1.-.919*moisture);
    float under=smoothstep(-.12,.051,height);
    return mix(vec3(.102,.122,.206),sky,under);
  }
`;
