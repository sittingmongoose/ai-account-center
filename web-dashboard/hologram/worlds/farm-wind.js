export const prairieWind = `
  uniform float seconds;
  vec3 windAt(vec2 p,float time){
    vec2 fault=vec2(24.,-32.)-p;
    float r=length(fault);
    vec2 inward=fault/max(.01,r);
    vec2 tangent=vec2(inward.y,-inward.x);
    float wave=.466*r+3.45*time;
    float lane=dot(inward,vec2(54.,-37.))+.061*r+.47*time;
    float filament=sin(lane+.72*sin(.37*lane-.26*time));
    float front=wave+.92*sin(dot(p,vec2(.153,.094))+.87*time)+.35*filament;
    float crest=.5+.5*sin(front);
    float ripple=sin(2.26*wave+.34*p.x-.23*p.y);
    float pulse=.52+.48*sin(.184*r+1.293*time+.099*p.y);
    float stream=smoothstep(-.61,.93,filament);
    float force=.11+(.58*crest*crest+.22*stream)*(.55+.45*pulse)+.14*pulse+.051*ripple;
    float turn=.39+.29*sin(front-1.18)+.113*ripple;
    return vec3((inward+tangent*turn)*inversesqrt(1.+turn*turn),force);
  }
`;
