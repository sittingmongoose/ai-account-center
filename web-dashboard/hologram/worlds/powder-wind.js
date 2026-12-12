export const powderWind = `
  float windPulse(float t) {
    float distanceToFront = abs(mod(t+4.3,8.6)-4.3);
    return 1.-smoothstep(.05,1.68,distanceToFront);
  }
  float gust(float time, vec2 xz) {
    return windPulse(time-.13*dot(xz,vec2(1.,-.21)));
  }
`;

export const boughMotion = powderWind+`
  float shedAge(float time, vec4 flex) {
    return mod(time-flex.x+.6,8.6)-.6;
  }
  float shedFraction(float time, vec4 flex) {
    float age = shedAge(time,flex);
    return flex.w*smoothstep(.0,.42,age)*(1.-smoothstep(.74,7.6,age))
      *smoothstep(0.,2.,time-age);
  }
  vec3 bent(vec3 point, float depth, vec4 flex, float time, float buildup, float shed) {
    float front = windPulse(time-flex.x);
    float pressure = front*(1.+.16*sin(8.*time-flex.x))+.15*sin(3.4*time-flex.x);
    float load = (.49+.51*buildup)*(1.-.91*shed);
    float recoil = shed*max(0.,1.-shedAge(time,flex))*sin(14.*shedAge(time,flex));
    float sweep = flex.z*pressure*(1.-.32*load);
    point.xz += vec2(1.,-.21)*sweep;
    point.y += depth*buildup*(1.-shed)-flex.y*(load+.18*pressure+.32*recoil);
    return point;
  }
`;
