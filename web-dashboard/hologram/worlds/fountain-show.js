const outerCount=8,innerCount=4;
export const level=.78,gravity=9.81;
function arc(start,height,peak,end) {
  const lift=(Math.sqrt(peak-height)+Math.sqrt(peak-level))**2;
  return {start,height,end,lift,flight:Math.sqrt(2*lift/gravity)};
}
const tallJet=arc(1.22,3.22,5.05,3.62);
const shortJet=arc(1.22,3.22,4.45,2.95);
const centerJet=arc(.16,4.32,5.7,2.65);
const stagger='.37';
export const fountainPeriod=3.2;

export const nozzles=Array.from({length:outerCount+innerCount},(_,seed)=>{
  const inner=seed>=outerCount;
  const turn=inner ? (seed-outerCount+.25)/innerCount : seed/outerCount;
  const stream=inner ? centerJet : seed%2 ? shortJet : tallJet;
  return {seed,inner,turn,...stream,advance:seed*Number(stagger)};
});

export const jets=`
  float showLaunch(float seed) {
    return mod(seconds+seed*${stagger},${fountainPeriod});
  }
  float showGain(float seed) {
    float outer=.66+.34*sin(.8*seconds-.7853982*seed);
    float center=.9+.1*sin(.5*seconds+1.);
    return mix(outer,center,step(${outerCount-.5},seed));
  }
  float showTone(float seed,float along) {
    return .5+.5*sin(3.*along-.7853982*seed-1.9*seconds);
  }
  float jetFlight(float seed) {
    return mix(mix(${tallJet.flight},${shortJet.flight},mod(seed,2.)),${centerJet.flight},step(${outerCount-.5},seed));
  }
`;

export const show=`uniform float seconds;
${jets}`;

export const pool=`
  float strike(float r,float a,float count,float radius) {
    float q=(fract(a*count/6.2831853+.5)-.5)*6.2831853/count;
    return length(vec2(r*cos(q)-radius,r*sin(q)));
  }
  float impactDist(float r,float a) {
    return min(strike(r,a,4.,${tallJet.end}),
      min(strike(r,a-.7853982,4.,${shortJet.end}),strike(r,a-.392699,4.,${centerJet.end})));
  }
  float ringWave(float d,float seed,float flight) {
    float age=showLaunch(seed)-flight;
    float delta=(d-.55*age)*5.;
    float ring=exp(-delta*delta-1.15*age);
    return ring*smoothstep(0.,.047,age)*(1.-smoothstep(2.88,${fountainPeriod},age+flight));
  }
  float sector(float a,float offset) {
    return floor(mod(a-offset,6.2831853)/1.5707963+.5);
  }
  float impactWave(float r,float a) {
    float tall=ringWave(strike(r,a,4.,${tallJet.end}),mod(2.*sector(a,0.),8.),${tallJet.flight});
    float shrt=ringWave(strike(r,a-.7853982,4.,${shortJet.end}),mod(2.*sector(a,.7853982)+1.,8.),${shortJet.flight});
    float core=ringWave(strike(r,a-.392699,4.,${centerJet.end}),8.+mod(sector(a,.392699),4.),${centerJet.flight});
    return tall+shrt+core;
  }
`;
