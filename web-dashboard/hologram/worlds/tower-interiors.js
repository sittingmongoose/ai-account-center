export const interiors = `
  float rect(vec2 p,vec2 radius,vec2 aa) {
    vec2 coverage = 1.-smoothstep(radius-aa,radius+aa,abs(p));
    return coverage.x*coverage.y;
  }

  float pendant(vec2 p,float drop,vec2 aa) {
    float cord = strip(p.x,.005,aa.x)*smoothstep(drop-aa.y,drop+aa.y,p.y);
    float shade = rect(p-vec2(0.,drop),vec2(.083+.12*(drop-p.y),.044),aa);
    return shade*3.8+.43*exp(-18.*length(p-vec2(0.,drop)))-cord*.48;
  }

  vec3 roomLight(vec2 grid,vec2 ray,vec2 aa,bool lobby) {
    vec2 room = floor(grid);
    vec2 window = fract(grid);
    vec3 tenant = hash(room+3.82);
    vec3 suite = hash(vec2(floor((room.x+mod(room.y,2.))*.5),room.y+57.1));
    float level = hash(vec2(room.y,71.)).x;
    float activity = .52*tenant.x+.36*suite.x+.12*level;
    float power = lobby ? 1.08 : .069+.35*smoothstep(.16,.39,activity)+1.04*smoothstep(.35,.78,activity);
    float temp = mix(tenant.y,suite.y,.47);
    vec3 lamp = mix(vec3(1.,.276,.061),vec3(1.,.687,.358),smoothstep(.14,.84,temp));
    if (suite.y>.866 && !lobby) lamp = vec3(.62,.787,1.);
    if (lobby) lamp = vec3(1.,.549,.208);
    float far = smoothstep(.083,.25,max(aa.x,aa.y));
    if (far>.996) return lamp*power*.61;
    vec2 distanceToWall = abs(step(vec2(0.),ray)-window)/max(abs(ray),vec2(.0001));
    float side = min(distanceToWall.x,distanceToWall.y);
    float depth = min(1.,side);
    vec2 hit = window+ray*depth;
    float aim = .22+.56*tenant.z;
    float cone = exp(-abs(hit.x-aim)*(2.5+3.*hit.y));
    float pool = mix(.095,.48,depth)*(.64+.57*hit.y);
    float radiance = pool+cone*(.36+.93*hit.y);
    if (side<1.) {
      if (distanceToWall.y<distanceToWall.x) {
        float cove = strip(depth-.58,.065,aa.y)*strip(hit.x-.5,.32,aa.x);
        radiance = ray.y>0. ? .17+3.5*cove : .083+.41*cone*depth;
      } else {
        radiance = (.13+.47*depth)*(.51+hit.y);
        radiance *= 1.-.45*strip(depth-.54,.15,aa.x);
      }
    } else {
      float art = rect(hit-vec2(aim,.574),vec2(.184,.162),aa);
      radiance *= 1.-art*(.43+.24*sin(hit.x*19.+tenant.x*13.));
      radiance += .32*strip(hit.y-.9,.024,aa.y);
    }

    float plane = .21+.22*tenant.x;
    vec2 p = window+ray*plane;
    float center = .31+.38*tenant.y;
    if (depth>plane) {
      float silhouette = 0.;
      if (lobby) {
        float pillar = strip(p.x-.11,.057,aa.x);
        float reception = rect(p-vec2(.57,.097),vec2(.312,.096),aa);
        silhouette = pillar+reception;
        if (tenant.y>.54) {
          float walk = time*.32+tenant.x*12.;
          vec2 guest = p-vec2(mod(walk,4.)-1.,.37+.009*cos(walk*23.));
          silhouette += strip(length(guest*vec2(.66,1.)),.036,aa.y);
          silhouette += rect(guest+vec2(0.,.137),vec2(.094,.102),aa);
          silhouette += rect(vec2(abs(guest.x)-.085*abs(sin(walk*11.5)),guest.y+.297),vec2(.036,.092),aa);
        }
        radiance += pendant(p-vec2(.47,0.),.62,aa)+pendant(p-vec2(.72,0.),.72,aa);
        radiance += .82*strip(p.y-.168,.009,aa.y)*reception;
      } else if (suite.z<.31) {
        float desk = rect(p-vec2(center,.249),vec2(.314,.023),aa);
        float monitor = rect(p-vec2(center-.071,.371),vec2(.099,.071),aa);
        float seat = rect(p-vec2(center+.128,.245),vec2(.072,.156),aa);
        silhouette = desk+monitor+seat+strip(abs(p.x-center)-.27,.014,aa.x)*step(p.y,.25);
        silhouette += rect(p-vec2(center-.07,.278),vec2(.016,.071),aa);
        if (tenant.z>.48) {
          vec2 head = p-vec2(center+.108,.534);
          silhouette += strip(length(head*vec2(1.23,1.)),.058,aa.y);
          silhouette += rect(head+vec2(.016,.147),vec2(.087,.098),aa);
        }
      } else if (suite.z<.72) {
        float sofa = rect(p-vec2(center,.195),vec2(.241,.135),aa);
        float shade = center>.5 ? .124 : .86;
        silhouette = sofa+strip(p.x-shade,.012,aa.x)*step(p.y,.55);
        radiance += pendant(p-vec2(shade,0.),.56,aa);
      } else {
        float table = rect(p-vec2(.5,.272),vec2(.41,.027),aa);
        float chairs = strip(fract(p.x*3.+tenant.z)-.5,.185,aa.x*3.)*strip(p.y-.214,.161,aa.y);
        silhouette = max(table,chairs);
        radiance += pendant(p-vec2(center,0.),.676,aa);
      }
      radiance *= 1.-.93*clamp(silhouette,0.,1.);
    }
    if (!lobby) {
      vec3 shade = hash(vec2(floor(grid.x*3.),room.y+21.7));
      float travel = smoothstep(-.46,.46,sin(time*(.09+.08*shade.z)+shade.y*34.));
      float roller = step(.647,shade.x)*smoothstep(.21,.83,shade.y)*(.32+.68*travel);
      float blind = smoothstep(1.-roller-aa.y,1.-roller+aa.y,window.y);
      radiance = mix(radiance,.087+.045*shade.z+.022*sin(window.y*93.)*max(0.,1.-aa.y*28.),blind);
      radiance *= 1.-.71*strip(window.y+roller-1.,.021,aa.y);
      float curtain = strip(min(window.x,1.-window.x),tenant.z*.183,aa.x)*step(.61,suite.z);
      radiance *= 1.-.71*curtain;
    }
    return lamp*power*mix(max(.035,radiance),.61,far);
  }
`;
