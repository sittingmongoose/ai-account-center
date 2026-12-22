const shared = `
  uniform float seconds, flare, flash, reveal;
  uniform vec3 eye;
  varying vec3 p, n;
  varying vec4 mark;
`;

function finish(motion, shade, declarations = '', varyings = '', shadows = true) {
  if (shadows) varyings+='varying float sunlit;';
  return {
    vertexShader: shared+varyings+`
      attribute vec4 traits;
      ${shadows ? 'attribute float sunlight;' : ''}
      void main() {
        p=position;
        n=normal;
        mark=traits;
        ${shadows ? 'sunlit=sunlight;' : ''}
        ${motion}
        gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
      }
    `,
    fragmentShader: shared+varyings+declarations+`
      void main() {
        vec3 view=normalize(eye-p);
        vec3 sun=normalize(vec3(-.51,.43,-.74));
        vec3 bounce=normalize(vec3(-2.,7.,-41.)-p);
        vec3 fire=vec3(1.,.224,.039)*(.88+flare*.79);
        ${shade}
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  };
}

export const cliff = finish('',`
  vec3 flatN=normalize(cross(dFdx(p),dFdy(p)));
  vec3 smoothN=normalize(n)*sign(dot(n,flatN));
  vec3 N=normalize(mix(flatN,smoothN,.42));
  vec3 w=N*N;
  w*=w;
  w/=w.x+w.y+w.z;
  vec3 q=p*.264+mark.z;
  vec3 rock=texture2D(basalt,q.zy).rgb*w.x+texture2D(basalt,q.xz).rgb*w.y+texture2D(basalt,q.xy).rgb*w.z;
  vec2 a=texture2D(relief,q.zy).rg-.5;
  vec2 b=texture2D(relief,q.xz).rg-.5;
  vec2 c=texture2D(relief,q.xy).rg-.5;
  vec3 grain=vec3(0.,a.y,a.x)*w.x+vec3(b.x,0.,b.y)*w.y+vec3(c,0.)*w.z;
  N=normalize(N+grain*1.68);
  float wet=0.;
  if(p.y<2.84) wet=1.-smoothstep(.25,2.51,p.y+.32*sin(seconds*2.+p.z)+rock.g);
  float sky=.24+.76*max(N.y,0.);
  float glint=max(dot(N,normalize(view+sun)),0.);
  float rim=pow(1.-clamp(dot(view,N),0.,1.),2.);
  float light=max(dot(N,sun),0.);
  float scatter=.27+smoothstep(.175,.292,rock.r);
  float slope=max(dot(N,bounce)*.81+.19,0.);
  float gap=smoothstep(.08,.89,sunlit);
  float pool=.12+.88*gap;
  float exposure=(.31+.69*mark.w)*scatter;
  vec3 color=mix(vec3(.019,.014,.024),vec3(.077,.061,.072),sky)*exposure;
  color*=(.82-.45*wet)*(.71+.55*gap);
  color+=fire*scatter*slope*slope*(.09+.15*wet+.24*rim)*(.32+.68*gap);
  color+=vec3(1.,.484,.115)*scatter*light*(.21+.66*rim)*pool;
  color+=vec3(1.,.62,.22)*(pow(glint,20.)*.21+pow(glint,81.)*(.87+3.2*wet))*pool;
  if(wet!=0.) color+=vec3(.041,.115,.146)*wet*(rim+sky*.17)*scatter;
  color+=vec3(.004,.094,.083)*exp(-2.*abs(p.y-.23))*(.35+rock.r);
  if(flash!=0.) color+=vec3(.19,.28,.47)*flash*(sky*.36+rim)*scatter*(.23+.77*gap);
  if(mark.y>.37&&p.y>.29&&mark.w<.84) {
    float seam=mark.y+.16*rock.r+.045*sin(p.y*8.+p.z*4.);
    float vent=smoothstep(.58,.98,seam)*smoothstep(.29,1.,p.y)*(1.-smoothstep(.47,.83,mark.w));
    color+=fire*vent*(.13+1.34*smoothstep(.93,1.03,seam))*(.82+.18*sin(mark.z+seconds*3.));
  }
  gl_FragColor=vec4(color*mark.x*reveal,1.);
`, 'uniform sampler2D basalt, relief;');

export const canopy = finish(`
  blade=uv;
  float windTime=seconds*.68;
  float gust=.25*sin(windTime*1.57+p.z*.29)+.17*sin(seconds*.81+p.x*.35);
  float flick=traits.y*sin(traits.z+windTime*4.21+p.x*.55);
  p.x+=traits.x*gust+flick*.056;
  p.z+=traits.x*.19*cos(windTime*1.7+p.z*.41)+flick*.094;
  p.y+=traits.x*.075*sin(windTime*2.+p.x*.69)+flick*.127;
`,`
  vec3 normalDir=normalize(n);
  float incidence=dot(view,normalDir);
  float transition=clamp(.42*fwidth(incidence),.023,.36);
  float front=smoothstep(-transition,transition,incidence);
  vec3 N=normalDir*(2.*front-1.);
  float grazing=1.-abs(incidence);
  float thin=clamp(fwidth(blade.y)*.55,0.,1.);
  float gap=smoothstep(.07,.9,sunlit);
  float beam=.12+.88*gap;
  float facing=dot(N,sun);
  float rim=grazing*grazing;
  float sky=.23+.77*max(N.y,0.);
  float sideLight=max(dot(N,normalize(vec3(sun.xy,.065))),0.);
  float lava=max(dot(N,bounce),0.);
  float vein=6.283*(blade.x*16.-abs(blade.y)*1.87);
  float blur=fwidth(vein);
  vec3 honey=vec3(1.26,.704,.063)*(.94+.34*flare);
  vec3 color;
  if (mark.w<0.) {
    float ring=fract(-mark.w*1.71+.078*sin(p.x*9.+p.z*7.));
    float rib=smoothstep(.53,.81,ring)*(1.-smoothstep(.83,.97,ring));
    float fiber=.88+.12*sin(p.z*51.+p.x*24.+3.*sin(p.y*3.));
    float husk=step(-.8,mark.w);
    vec3 bark=mix(vec3(.125,.072,.051),vec3(.231,.139,.009),husk);
    color=bark*(.14+.37*sideLight+.16*sky+.38*rib*(1.-husk))*fiber*(.59+.66*gap);
    color+=honey*(.14*sideLight+max(facing,0.)*(.74+1.63*rim))*(.6+.53*rib)*beam;
    color+=vec3(.032,.046,.08)*rim;
  } else {
    float t=clamp(blade.x,0.,1.);
    float fold=abs(blade.y);
    float insolation=dot(normalDir,sun);
    float through=mix(max(insolation,0.),max(-insolation,0.),front);
    float specular=dot(normalDir,normalize(view+sun));
    float gleam=pow(abs(specular),28.)*mix(1.-front,front,step(0.,specular));
    float edge=mix(smoothstep(.77,1.,fold),.115,thin);
    if (mark.w>2.) {
      float lip=smoothstep(.48,1.,blade.y);
      float petal=(.61+.39*t)*(.63+.37*sky+.38*through+.18*gap);
      color=mix(vec3(.29,.001,.008),vec3(1.62,.009,.002),petal);
      color*=.64+.36*t+.22*sideLight;
      color+=vec3(1.26,.394,.006)*(lip*.86+t*t*t*t*.96+edge*.06);
      color+=vec3(.34,.027,.002)*rim;
    } else if (mark.w>1.) {
      float rib=1.-smoothstep(.02,.115,fold);
      float striation=cos(vein)/(1.+.24*blur);
      float growth=(.27+.73*t)*(.82+.18*striation);
      vec3 green=mix(vec3(.004,.035,.012),vec3(.062,.19,.005),mark.w-1.);
      color=green*(.21+.78*sky+.47*sideLight)*(growth+.36)*(.53+.79*gap);
      color+=vec3(.35,.391,.009)*growth*(.59*through+.29*rim)*beam;
      color+=honey*(rib*.11+edge*.51+max(facing,0.)*.19)*(.19+.81*t)*(.21+.79*beam);
    } else {
      float tip=smoothstep(.03,1.,t);
      float tint=.18+.82*mark.w;
      float gold=through*through*tip*(.31+.69*tip);
      float ridge=.81+.19*mix(cos(blade.y*4.2),-.20752,thin);
      color=mix(vec3(.004,.014,.007),vec3(.036,.119,.004),tint*(.21+.79*sky))*ridge;
      color+=vec3(.18,.259,.004)*tint*(.14+tip)*(.13+through*.43)*(.38+.62*gap);
      color+=honey*(1.22*gold+.77*rim*tip+.33*max(facing,0.)+.09*edge)*beam;
      if (mark.w<.08) color+=honey*(.04+.14*sideLight)*beam;
    }
    color+=vec3(1.,.78,.32)*gleam*(.13+1.21*t)*beam;
  }
  color+=mix(vec3(.01,.052,.064),vec3(.028,.04,.076),step(0.,N.y))*abs(N.y)*(.28+.44*(1.-gap));
  color+=fire*lava*(.04+.17*rim)*(.28+.72*gap);
  float air=.064*(1.-smoothstep(-6.,4.,p.z));
  color=mix(color,vec3(.114,.083,.087),air);
  if(flash!=0.) color+=vec3(.19,.22,.37)*flash*(rim+.25*sky)*(.15+.64*gap);
  gl_FragColor=vec4(color*reveal,1.);
`, '', 'varying vec2 blade;');

const rising = .06, launch = 3.6;
const breaking = `float age=fract(seconds*.29+mark.z),rise=smoothstep(0.,${rising},age),force=rise*(1.-smoothstep(.7,1.,age));`;

export const surge = finish(`
  ${breaking}
  if (traits.w>0.) {
    float t=min(1.,age*${launch});
    p.y+=.12+4.*t*(1.-t)*traits.w;
    p.x-=sign(p.x)*t*traits.w*.78;
    p.z+=sin(traits.z*285.)*t*.65;
    mark.w=1.+t;
  } else {
    float crest=rise*exp(-42.*pow(abs(traits.x-.25-.75*age),2.));
    float chop=sin(4.7*p.x+3.2*p.z+seconds*3.2);
    p.y+=.09*sin(seconds*2.2+p.z*2.)+(.42+.18*chop)*crest*(1.-age);
  }
`,`
  float alpha;
  vec3 color;
  ${breaking}
  if (mark.w>0.) {
    alpha=smoothstep(0.,${rising*launch},mark.w-1.)*(1.-smoothstep(1.5,2.,mark.w))*(1.-abs(mark.x));
    color=vec3(.74,.85,1.)+fire*.21;
  } else {
    vec2 uv=p.xz*.039;
    float detail=texture2D(foam,uv+vec2(.017,-.035)*seconds).r;
    float bubbles=texture2D(foam,uv.yx*2.6+seconds*.043).g;
    float front=mark.x+.42*(detail-.5)+.22*(bubbles-.5);
    float crest=force*(1.-smoothstep(.036,.23,abs(front-.25-.75*age)));
    float lace=smoothstep(.42,.69,.47*detail+.53*bubbles+.26*crest);
    float mask=sin(3.14159*mark.y)*(1.-smoothstep(.76,1.,mark.x))*smoothstep(0.,.19,mark.x);
    alpha=mask*(.15+.84*lace)*smoothstep(.28,.53,bubbles+.12*crest);
    color=mix(vec3(.04,.38,.45),vec3(.81,.97,1.)+fire*(.13+.33*crest),lace);
  }
  if(flash!=0.) color+=vec3(.24,.32,.59)*flash;
  gl_FragColor=vec4(color,alpha*reveal);
`, 'uniform sampler2D foam;', '', false);
