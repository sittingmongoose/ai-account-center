import * as THREE from 'three';

const tau=Math.PI*2;
const wrap=h=>THREE.MathUtils.euclideanModulo(h,24);

export function coastLight(kit,hour) {
  const {time}=kit.phase;
  const light={
    daylight:{value:0}, twilight:{value:0}, sun:{value:new THREE.Vector3()},
    sweepAngle:{value:0}, seconds:time, horizon:{value:.31},
    polar:{value:kit.textures?.acquire?.('polar') ?? null},
    moonRock:{value:kit.textures?.acquire?.('lunar') ?? null},
    trade:{value:kit.textures?.acquire?.('sealine') ?? null},
    grain:{value:kit.textures?.acquire?.('grain') ?? null},
    perspective:{value:new THREE.Vector3(0,55,154)},
    lantern:{value:new THREE.Vector3()},
    hour:{value:0},litStone:{value:new THREE.Vector2()},
  };
  let actual=hour+.5, initial=actual, target=actual, elapsed=1, requested=hour;
  function illuminate() {
    const fraction=wrap(actual)/24;
    const angle=tau*(fraction-.25);
    const altitude=Math.sin(angle);
    light.sun.value.set(-Math.cos(angle)*.79,.91*altitude+.085,-.63).normalize();
    light.daylight.value=THREE.MathUtils.smoothstep(altitude,-.29,.27);
    light.twilight.value=1-THREE.MathUtils.smoothstep(Math.abs(altitude),.035,.51);
    light.hour.value=fraction;
  }
  kit.prepareView(eye=>light.perspective.value.copy(eye));
  kit.tick(t=>{
    light.sweepAngle.value=kit.phase.enabled ? -.19+t*tau/26 : .135;
  });
  illuminate();
  return {
    light,
    set(column) {
      if (requested===column) return;
      requested=column;
      initial=actual;
      target=column+.5+24*Math.floor((actual-column+11.5)/24);
      elapsed=0;
    },
    advance(delta) {
      if (elapsed===1) return false;
      elapsed=delta>=500 ? 1 : Math.min(1,elapsed+Math.max(0,delta)/(330+Math.abs(target-initial)*52));
      actual=THREE.MathUtils.lerp(initial,target,THREE.MathUtils.smootherstep(elapsed,0,1));
      if (elapsed===1) initial=actual=target=wrap(target);
      illuminate();
      return elapsed<1;
    },
    get changing() {return elapsed<1;},
  };
}

export const seaDistance=`
  float headlandAzimuth(vec3 d) {
    return 5.26*(asin(clamp(d.x,-1.,1.))+atan(cameraPosition.x,length(cameraPosition.yz+vec2(0.,104.))));
  }
  vec2 moonAim(float loc,float horizon) {
    return vec2(.027*sin(loc+.3)-(horizon>.2?.395:.542),.29-.024*cos(loc));
  }
  vec2 solarAim(float loc,float altitude) {
    return vec2(-.175*sin(loc),.039+.45*max(.0,altitude));
  }
  float headlandAngle(vec3 ray) {
    return atan(ray.y,-ray.z)+atan(cameraPosition.y,cameraPosition.z+54.);
  }
`;

const skyCode=`
  ${seaDistance}
  uniform sampler2D polar,trade,grain,moonRock;
  uniform float daylight,twilight,hour,horizon,seconds;
  uniform vec3 sun;
  vec3 coastalSky(vec3 direction) {
    float elevation = asin(clamp(direction.y,-1.,1.))+horizon;
    float azimuth = atan(direction.x, -direction.z);
    if (horizon>.2) {
      elevation = 5.26*headlandAngle(direction);
      azimuth = headlandAzimuth(direction);
    }
    vec2 uv=vec2(.47+azimuth*.72,1.64*elevation+.056);
    float crown=max(0.,uv.y-.69);
    uv.y=min(.69,uv.y)+.305*(1.-exp(-crown/.305));
    float lateral=uv.x-.5;
    float edge=max(0.,abs(lateral)-.414);
    uv.x=.5+sign(lateral)*(min(abs(lateral),.414)+.079*(1.-exp(-edge/.079)));
    float t=seconds*.008;
    vec3 noon=texture2D(trade,uv).rgb;
    vec3 night=texture2D(polar,uv).rgb;
    float canopy=smoothstep(.11,.59,crown);
    noon=mix(noon,vec3(.005,.049,.195),canopy);
    night=mix(night,vec3(.001,.003,.011),canopy);
    night*=(1.3+.92*night)*vec3(1.2,1.03,1.07);
    night+=night.g*vec3(.02,.36,.27)*(.5+.5*sin(uv.x*14.+t*3.+uv.y));
    vec2 pixel=vec2(azimuth,elevation)*188.;
    float area=max(.085,.58*length(fwidth(pixel)));
    vec2 cell=floor(pixel);
    vec2 particle=fract(pixel);
    vec3 scatter=fract(cell.xyx*vec3(.1031,.103,.0973));
    scatter+=dot(scatter,scatter.yzx+33.33);
    scatter=fract((scatter.xxy+scatter.yzz)*scatter.zyx);
    float random=scatter.x;
    vec2 centers=.15+.7*scatter.yz;
    float sphereSize=length(particle-centers);
    float star=smoothstep(.879,1.,random)*(1.-smoothstep(.0,area+.101,sphereSize))*min(1.,.022/(area*area));
    star*=.71+.29*sin(seconds*.42+random*9777.);
    night+=star*vec3(.95,1.43,1.97)*smoothstep(.04,.25,elevation)/(1.+36.*night.g);
    float loc=hour*6.2831853;
    vec2 moon=vec2(azimuth,elevation)-moonAim(loc,horizon);
    float radius=.0305;
    float lunar=length(moon);
    vec2 m=moon/radius;
    vec3 n=normalize(vec3(m,sqrt(max(.0,1.-dot(m,m)))));
    vec2 sphere=vec2(atan(n.x,n.z)*.15915494,asin(clamp(n.y,-1.,1.))*.31830989);
    float maria=texture2D(moonRock,.5+sphere).g;
    float disk=(.58+.48*max(.0,dot(n,vec3(.215,.18,.96))))*clamp(pow(max(maria,.02),4.32)*2.74,.145,1.27);
    float limb=1.-smoothstep(radius-.0014,radius+.0007,lunar);
    night=mix(night,vec3(.74,.862,.945)*disk,limb);
    night+=vec3(.49,.77,.95)*(.255*exp(-max(.0,lunar-radius)*99.)+.016*exp(-lunar*10.));
    vec2 offset=vec2(azimuth,elevation)-solarAim(loc,sun.y);
    float glow=length(offset);
    vec3 warm=vec3(1.72,.55,.16);
    float streak=clamp(noon.r*2.42,.21,1.);
    vec3 cirrus=mix(noon*vec3(1.17,1.31,1.46),noon.rbg*vec3(2.65,.65,.36)+vec3(.09,.039,.13)*uv.y,twilight);
    cirrus+=mix(vec3(1.,.91,.74),warm,twilight)*streak*(27.*(1.-smoothstep(.009,.013,glow))+.74*exp(-15.*glow)+.24*exp(-6.*glow));
    vec3 result=mix(night+vec3(.001,.003,.005),cirrus,daylight);
    result+=twilight*vec3(.41,.059,.014)*exp(-abs(elevation)*9.);
    return mix(mix(vec3(.009,.024,.043),vec3(.19,.35,.48),daylight),result,smoothstep(-.034,.092,elevation));
  }
`;

export function seascape(kit, light) {
  kit.sky=new THREE.ShaderMaterial({
    uniforms:light, side:THREE.BackSide, depthWrite:false,
    vertexShader:`
      varying vec3 direction;
      void main() {
        direction=position;
        vec4 p=projectionMatrix*vec4(mat3(viewMatrix)*position,1.);
        gl_Position=p.xyww;
      }
    `,
    fragmentShader:`
      ${skyCode}
      varying vec3 direction;
      void main() {
        gl_FragColor=vec4(coastalSky(normalize(direction)),1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  kit.release(()=>kit.sky.dispose());
}

export function rotatingOptic(material) {
  material.vertexShader=`
    #define main architectureVertex
    ${material.vertexShader}
    #undef main
    uniform float sweepAngle;
    void main() {
      architectureVertex();
      if (finish.x==5. && finish.y==1.) {
        vec2 axis=vec2(cos(sweepAngle),sin(sweepAngle));
        vec3 lens=position;
        lens.xz=mat2(axis,vec2(-axis.y,axis.x))*position.xz;
        gl_Position=projectionMatrix*modelViewMatrix*vec4(lens,1.);
        vec3 center=(modelMatrix*vec4(0.,5.79,0.,1.)).xyz;
        v=cameraPosition-center;
        n=normalize(mat3(modelMatrix)*vec3(axis.x,0.,axis.y));
      }
    }
  `;
  material.fragmentShader=`
    #define main architectureSurface
    ${material.fragmentShader}
    #undef main
    void main() {
      if (abs(finishData.x-5.)>.5 || finishData.y<.5) {
        architectureSurface();
        return;
      }
      float facing=clamp(dot(normalize(v),n),0.,1.);
      float flash=pow(facing,58.);
      float aperture=smoothstep(.19,.34,loc.x);
      float height=loc.y-5.79;
      float radius=length(vec2(height,min(abs(loc.x),abs(loc.z))));
      float bullseye=1.-smoothstep(.029,.16,radius);
      float rings=.5+.5*cos(157.*radius)*(1.-smoothstep(.008,.031,fwidth(radius)));
      float belts=.5+.5*cos(121.*(abs(height)-.083))*(1.-smoothstep(.011,.042,fwidth(height)));
      float grooves=mix(belts,rings,smoothstep(.285,.345,max(abs(loc.x),abs(loc.z))));
      float edge=1.-smoothstep(.182,.29,abs(height));
      float wick=exp(-31.*abs(height));
      vec3 brass=vec3(1.,.52,.14)*(.35+.54*grooves);
      vec3 white=vec3(1.,.965,.866);
      vec3 glass=brass+white*edge*(.32+.79*grooves+1.8*wick+1.64*bullseye);
      glass+=white*aperture*(1.7+flash*(3.6+5.9*bullseye));
      gl_FragColor=vec4(mix(glass,base*vec3(.72,.81,.91)+.32*grooves,daylight),1.);
      #include <tonemapping_fragment>
      #include <colorspace_fragment>
    }
  `;
}

export function shaft(kit,light,building) {
  const lens=new THREE.Vector3(0,5.79,0);
  const length=52, radius=1.42, spread=.057, flatten=.73;
  const volume=new THREE.CylinderGeometry(radius,radius+length*spread,length,24,1,false)
    .translate(0,-length/2,0).rotateZ(Math.PI*.5);
  const material=new THREE.ShaderMaterial({
    uniforms:{...light,intensity:{value:1}},
    side:THREE.FrontSide,transparent:true,premultipliedAlpha:true,blending:THREE.AdditiveBlending,depthWrite:false,
    vertexShader:`
      varying vec3 pos,viewPoint;
      void main(){
        pos=position;
        viewPoint=(inverse(modelMatrix)*vec4(cameraPosition,1.)).xyz;
        gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);
      }
    `,
    fragmentShader:`
      uniform sampler2D grain;
      uniform float seconds,daylight,intensity,sweepAngle;
      varying vec3 pos,viewPoint;
      const float aperture=${radius};
      const float slope=${spread};
      const float reach=${length}.;
      float exitDistance(vec3 d) {
        float r=aperture+slope*pos.x;
        float a=dot(d.yz,d.yz)-slope*slope*d.x*d.x;
        float b=dot(d.yz,pos.yz)-r*slope*d.x;
        float c=min(0.,dot(pos.yz,pos.yz)-r*r);
        float cap=d.x>0. ? (reach-pos.x)/max(.00001,d.x) : -pos.x/min(-.00001,d.x);
        float h=sqrt(max(0.,b*b-a*c));
        float side=b>0. ? -c/max(.00001,b+h) : (h-b)/max(.00001,a);
        return clamp(min(cap,side),0.,reach);
      }
      void main() {
        vec3 d=normalize(pos-viewPoint);
        float chord=exitDistance(d);
        vec3 eye=normalize(viewPoint*vec3(1.,${flatten},1.));
        float profile=length(vec2(eye.z,eye.y*eye.y));
        float side=smoothstep(.07,.71,profile);
        float range=reach*mix(.22,1.,side);
        vec2 axis=vec2(cos(sweepAngle),sin(sweepAngle));
        mat2 rotation=mat2(axis,vec2(-axis.y,axis.x));
        float wind=seconds*.017;
        vec2 fog=vec2(0.);
        for(int i=0;i<7;i++) {
          vec3 p=pos+d*chord*((float(i)+.5)/7.);
          float r=aperture+slope*p.x;
          vec2 uv=p.yz/r;
          float radial=dot(uv,uv);
          float opening=smoothstep(aperture,2.18,p.x);
          float windowAngle=sweepAngle+asin(clamp(uv.y*aperture/3.59,-1.,1.));
          float mullion=abs(fract(windowAngle*1.9098593)-.5);
          float shadow=1.-smoothstep(.033,.118+.002*p.x,mullion);
          float slit=1.-.76*shadow*smoothstep(3.39,3.86,p.x)*exp(-.036*p.x);
          vec2 sea=rotation*p.xz;
          vec2 drift=vec2(.006*sea.x+.004*sea.y-wind,.021*p.y-.0018*sea.x+.003*sea.y+.26*wind);
          vec3 moisture=texture2D(grain,drift).rgb-.5;
          float veil=clamp(1.+2.8*moisture.r+1.6*moisture.g+.94*moisture.b,.27,1.92);
          float band=uv.x+.024*uv.y;
          float ribs=.76+.24*cos(24.*band);
          float glass=.46+.54*ribs*ribs;
          float fade=max(0.,1.-p.x/range);
          float envelope=opening*slit*fade*fade*max(0.,1.-radial);
          float shaft=exp(-2.4*radial)*glass;
          float core=exp(-12.*band*band-3.8*uv.y*uv.y);
          fog+=envelope*vec2(veil*shaft+.39*core,core*exp(-.225*p.x));
        }
        float path=min(chord,5.6)/7.;
        float scattering=mix(.19,1.,side)*(.82+.23*eye.x);
        vec2 flux=1.-exp(-fog*path*scattering*vec2(.53,1.13));
        vec3 color=vec3(1.,.975,.917)*flux.x+vec3(1.,.66,.26)*flux.y*.51;
        gl_FragColor=vec4(color*intensity*(1.-.982*daylight),0.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const mesh=new THREE.Mesh(volume,material);
  mesh.name='Fresnel beam';
  mesh.renderOrder=9;
  mesh.userData.light=true;
  mesh.raycast=()=>{};
  mesh.scale.y=flatten;
  kit.root.add(mesh);
  kit.tick(()=>mesh.rotation.y=-light.sweepAngle.value);
  kit.animate(t=>{
    const open=THREE.MathUtils.smootherstep(t,.43,.77);
    mesh.position.copy(lens).multiply(building.scale).add(building.position);
    light.lantern.value.copy(mesh.position);
    mesh.visible=open>0;
    material.uniforms.intensity.value=open;
  });
  return mesh;
}
