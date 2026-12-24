const scenePixels = 3400000;
const panelPixels = 1878 * 2670;
const pixels = (length, ratio) => Math.max(1,Math.round(length*ratio));

export function raster(width,height,pixelRatio,nativeScale,quality,canResolve) {
  const native=Number.isFinite(nativeScale) && nativeScale>=1 && nativeScale<=4;
  const density=native ? nativeScale : pixelRatio;
  const ratio=Math.min(Math.max(density||1,1.5),3.5,4096/Math.max(width,height));
  const sample=Math.min(ratio,Math.sqrt(scenePixels/(width*height)))*quality;
  const panel=canResolve && (native || Math.min(width,height)>=560 && density>=2.5);
  const output=panel ? Math.min(ratio,Math.sqrt(panelPixels/(width*height))) : sample;
  return {
    bufferWidth:pixels(width,sample), bufferHeight:pixels(height,sample),
    outputWidth:pixels(width,output), outputHeight:pixels(height,output),
  };
}
