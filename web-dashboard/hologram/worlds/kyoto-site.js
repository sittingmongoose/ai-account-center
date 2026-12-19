export const shopRows=[[51.1,50.9,42.7,31,23,22,19],[50.6,51.4,44.35,28,26,21,18]];
export function shopDepth(side,lot) {
  return 7-lot*24+side*2;
}

export function rainChain(side,lot) {
  return [side*(shopRows[+(side>0)][lot]-4.45),12.61,shopDepth(side,lot)+5.39];
}
