export const tractorPose = { x: 28.96, z: 7.27, yaw: .53 };

export const turnout = { halfLength: 1.3, radius: 2.8 };

export const farmGround = `
  vec2 tractorSpace(vec2 p) {
    vec2 a = p-vec2(${tractorPose.x},${tractorPose.z});
    const float c = cos(${tractorPose.yaw}), s = sin(${tractorPose.yaw});
    return mat2(c,s,-s,c)*a;
  }
  float contact(vec2 p) {
    vec2 local = tractorSpace(p);
    float tire = length(vec2(min(abs(local.x+1.487),abs(local.x-1.03)),abs(local.y)-.889));
    float chassis = length(max(abs(local-vec2(-.171,0.))-vec2(1.57,.66),vec2(0.)));
    float tractor = 1.-smoothstep(.05,.73,chassis);
    float building = min(length(max(abs(p-vec2(33.93,-10.))-vec2(5.94,2.97),vec2(0.))),length(p-vec2(42.,-7.1))-1.4);
    float house = 1.-smoothstep(.01,1.17,building);
    float posts = length(vec2(max(0.,abs(p.x-32.92)-6.92),p.y+5.92));
    float fence = 1.-smoothstep(.01,.33,posts);
    float shadow = length((local-vec2(1.07,1.59))/vec2(2.64,2.19));
    float shade = 1.-smoothstep(.68,1.13,shadow);
    vec2 roof = p-vec2(37.27,-8.03);
    float lee = length(max(abs(roof)-vec2(6.03,2.28),vec2(0.)));
    shade = max(shade,1.-smoothstep(.09,1.8,lee));
    float tree = min(length(p-vec2(37.58,-14.28)),min(length(p-vec2(41.01,-11.82)),length(p-vec2(28.27,-14.576))));
    float roots = 1.-smoothstep(.19,1.18,tree);
    vec4 b = baleAt(seconds);
    float bale = 1.-smoothstep(.45,1.2,min(length(p-vec2(43.58,-3.24)),length(p-b.xy)/max(.01,b.w)));
    return (1.-.56*roots)*(1.-.53*shade)*(1.-.48*max(house,tractor))*(1.-.61*(1.-smoothstep(.133,.47,tire)))*(1.-.31*fence)*(1.-.46*bale);
  }
  float tread(vec2 p,float grit) {
    float path = p.y-.051*pow(max(0.,p.x-1.),2.);
    float offset = abs(path)-.889;
    float depth = (1.-smoothstep(.139,.303,abs(offset)+grit*.063))
      *smoothstep(-2.32,-1.32,p.x)*(1.-smoothstep(2.,4.7,p.x));
    float phase = fract((p.x-.63*abs(offset)) * 3.18+grit*.16);
    float lug = 1.-smoothstep(.114,.268,abs(phase-.5));
    return depth*(.31+.43*lug-.24*smoothstep(.66,.84,phase));
  }
`;
