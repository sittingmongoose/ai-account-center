export const routes = [
  [1, 0, 12.4, [-.65, 6.4, 11.3, 18.2]],
  [-1, 0, 9.6, [.5, 5.3, 12.6, 17.4]],
  [0, 1, 30.1, [3, 15]],
  [0, -1, 32.9, [9, 21]],
];

export const track=.8*.803;
export const pavementSpan=128;
export const density=64;
export const stride=pavementSpan*density;
export const samples=stride*routes.length*2;
