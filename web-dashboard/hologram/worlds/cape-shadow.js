export const moonward='vec3(-.77,.72,.33)';

export const capeShadow=`
  uniform highp vec4 castAxis,castShape;
  uniform highp vec2 castShift;
  highp float towerShadow(highp vec3 p){
    if(castAxis.w<=0.||castShape.w<.06) return 0.;
    vec2 d=p.xz+vec2(5.,9.)-(p.y-castShape.x)*castShift;
    float along=dot(d,castAxis.xy);
    float across=abs(dot(d,vec2(castAxis.y,-castAxis.x)));
    float r=castShape.w;
    float pen=.14+.018*clamp(along,0.,110.);
    if(across>1.19*r+pen||along< -1.19*r-pen) return 0.;
    vec3 tip=(castShape.xyz-p.y)*castAxis.z;
    float h=clamp((along-tip.x)/max(.01,tip.y-tip.x),0.,1.);
    float width=mix(1.14,.81,h)+.24*smoothstep(.84,.96,h);
    float body=length(vec2(along-clamp(along,tip.x,tip.y),across))-r*width;
    float crown=length(vec2(along-clamp(along,tip.y,tip.z),across))-.745*r;
    return castAxis.w*(1.-smoothstep(-pen,pen,min(body,crown)));
  }
`;
