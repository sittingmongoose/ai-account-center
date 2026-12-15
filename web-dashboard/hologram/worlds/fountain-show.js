const outerCount=8,innerCount=4;
const tallFlight=1.544,shortFlight=1.366,coreFlight=1.532;
const stagger='.37';
export const fountainPeriod=3.2;

export const nozzles=Array.from({length:outerCount+innerCount},(_,seed)=>{
  const inner=seed>=outerCount;
  const turn=inner ? (seed-outerCount+.25)/innerCount : seed/outerCount;
  const flight=inner ? coreFlight : seed%2 ? shortFlight : tallFlight;
  return {seed,inner,turn,flight,advance:seed*Number(stagger)};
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
    return mix(mix(${tallFlight},${shortFlight},mod(seed,2.)),${coreFlight},step(${outerCount-.5},seed));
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
    return min(strike(r,a,4.,3.62),
      min(strike(r,a-.7853982,4.,2.95),strike(r,a-.392699,4.,2.65)));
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
    float tall=ringWave(strike(r,a,4.,3.62),mod(2.*sector(a,0.),8.),${tallFlight});
    float shrt=ringWave(strike(r,a-.7853982,4.,2.95),mod(2.*sector(a,.7853982)+1.,8.),${shortFlight});
    float core=ringWave(strike(r,a-.392699,4.,2.65),8.+mod(sector(a,.392699),4.),${coreFlight});
    return tall+shrt+core;
  }
`;
