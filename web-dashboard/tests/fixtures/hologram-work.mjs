const {hypot}=Math;
let distances=0;
Math.hypot=(...sides)=>{
  distances++;
  return hypot(...sides);
};

export function distancesMeasuredIn(work) {
  distances=0;
  work();
  return distances;
}
