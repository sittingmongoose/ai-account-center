export const tests = {
  async 'Weather at the high folded eye and across the back of the panorama'(t) {
    await t.goto('/');
    const result=await t.page.evaluate(()=>window.weatherPixels());
    const {left,right,join,forward,density}=result;
    await t.check('Rear reflections join opposite edges without sampling the center of the photograph',
      left[0]>250 && right[2]>250 &&
      join.every(([r,g,b])=>Math.abs(r-127.5)<3 && Math.abs(b-127.5)<3 && g<3),JSON.stringify(result));
    await t.check('The front bearing uses the signed gradient to resolve a fine checkerboard',
      forward.every(value=>Math.abs(value-127.5)<3),JSON.stringify(forward));
    for (const [index,reference] of [.439,.098,.290].entries()) {
      await t.check('Every jittered high-eye ray at opacity '+reference+' resolves with 16 and 24 samples',
        density[index].every(([low,average,high])=>low>reference*.5 && high<reference*1.5 &&
          Math.abs(average-reference)<.095),JSON.stringify(density[index]));
    }
  },
  async 'Folding screen reconstruction keeps each side of the joint separate'(t) {
    await t.goto('/');
    for (const strip of [0,3]) {
      const result=await t.page.evaluate(gap=>window.crease(gap),strip);
      await t.check('Two distinct half images survive the '+strip+' row hinge strip',
        result.mixed===0 && result.empty===result.expected && result.missing===0,
        JSON.stringify(result));
    }
  },
};
