import * as THREE from 'three';

export function caption(text, width, height, options = {}) {
  const { color = '#f0f7ff', background, size = 0.71, weight = 580, align = 'center', mono = false } = options;
  const canvas = document.createElement('canvas');
  const rows = options.secondary ? 2 : 1;
  const w = canvas.width = Math.max(64, Math.min(2048, Math.round(144 * rows * width / height)));
  const h = canvas.height = Math.round(w * height / width);
  const ctx = canvas.getContext('2d');
  if (background) {
    ctx.fillStyle = background;
    ctx.beginPath();
    ctx.roundRect(0, 0, w, h, Math.min(6, h / 12));
    ctx.fill();
  }
  const lineHeight = h/rows;
  const inset = background ? lineHeight * 0.22 : 2;
  ctx.fillStyle = color;
  ctx.textAlign = align;
  ctx.textBaseline = 'middle';
  const face = mono ? 'ui-monospace, "SF Mono", monospace' : '"Instrument Sans", -apple-system, system-ui, sans-serif';
  const font = n => weight + ' ' + Math.round(n) + 'px ' + face;
  ctx.font = font(size * lineHeight);
  const fit = w - 2 * inset;
  let word = Array.from(String(text)).slice(0, 180).join('');
  const scale = Math.min(1, fit / Math.max(1, ctx.measureText(word).width));
  ctx.font = font(size * lineHeight * Math.max(.62, scale));
  if (ctx.measureText(word).width > fit) {
    const letters = Array.from(word);
    while (letters.length && ctx.measureText(letters.join('') + '…').width > fit) letters.pop();
    word = letters.join('') + '…';
  }
  const x = align === 'left' ? inset : align === 'right' ? w - inset : w / 2;
  if (options.shadow) {
    ctx.shadowColor = "rgba(2,7,14,.95)";
    ctx.shadowOffsetY = 2;
    ctx.shadowBlur = 11;
    ctx.strokeStyle = "rgba(3,10,17,.55)";
    ctx.lineWidth = options.readout ? 9 : 4;
    if (options.readout) {
      ctx.lineJoin='round';
      ctx.shadowBlur=18;
      ctx.strokeStyle='rgba(0,13,23,.78)';
      ctx.strokeText(word, x, lineHeight * .53);
    }
    ctx.strokeText(word, x, lineHeight * .53);
  }
  ctx.fillText(word, x, lineHeight * 0.53);
  if (rows === 2) {
    ctx.fillStyle = options.secondaryColor || color;
    ctx.font = font(.85*lineHeight);
    const small=Math.min(1,fit/Math.max(1,ctx.measureText(options.secondary).width));
    ctx.font=font(.85*lineHeight*small);
    ctx.fillText(options.secondary,x,lineHeight*1.47);
  }
  const map = new THREE.CanvasTexture(canvas);
  map.colorSpace = THREE.SRGBColorSpace;
  map.anisotropy = 4;
  const material = new THREE.MeshBasicMaterial({
    map, transparent: true, depthWrite: false, toneMapped: false,
  });
  const display = new THREE.Mesh(new THREE.PlaneGeometry(width, height), material);
  display.userData.text = text;
  if (options.secondary) display.userData.secondary=options.secondary;
  return display;
}
