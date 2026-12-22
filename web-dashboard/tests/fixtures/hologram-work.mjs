const {hypot}=Math,Plain=Float32Array,wide=128**2;
let distances=0,surfaces=0;
Math.hypot=(...sides)=>{
  distances++;
  return hypot(...sides);
};
globalThis.Float32Array=class Float32Array extends Plain {
  constructor(...source) {
    super(...source);
    if (this.length>=wide) surfaces++;
  }
  static get [Symbol.species]() { return Plain; }
};

export function distancesMeasuredIn(work) {
  distances=0;
  work();
  return distances;
}

export function surfacesBuiltIn(work) {
  surfaces=0;
  work();
  return surfaces;
}
