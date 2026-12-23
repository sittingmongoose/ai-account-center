import { MathUtils } from 'three';

export const gustCycle = 14;
export const sheetTear = 3.3;
export const fenceHit = 5.15;
export const railHit = 7.2;
export const roofHit = 7.55;

const strike = { lead: '2.1', every: '17.9', flash: ['14.', '6.'], echo: ['.4', '11.', '6.29'] };

export function stormFlash(seconds) {
  const age = MathUtils.euclideanModulo(seconds + Number(strike.lead), Number(strike.every));
  const [fall, peak] = strike.flash.map(Number), [share, fade, second] = strike.echo.map(Number);
  return Math.exp(-fall * Math.abs(age - peak)) + share * Math.exp(-fade * Math.abs(age - second));
}

export const stormLight = `
  float stormLight(float t){
    float flash=mod(t+${strike.lead},${strike.every});
    return exp(-${strike.flash[0]}*abs(flash-${strike.flash[1]}))+${strike.echo[0]}*exp(-${strike.echo[1]}*abs(flash-${strike.echo[2]}));
  }
`;
