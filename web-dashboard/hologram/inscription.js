import * as THREE from 'three';

export function caption(text, width, height, options = {}) {
  const { color = '#f0f7ff', background, size = 0.71, weight = 580, align = 'center', mono = false } = options;
  const canvas = document.createElement('canvas');
  const lines = String(text).slice(0, 1024).split(/\r\n?|\n/u, 12);
  const rows = lines.length + (options.secondary ? 1 : 0);
  const w = canvas.width = Math.max(64, Math.min(2048, Math.round(144 * rows * width / height)));
  const h = canvas.height = Math.max(rows, Math.min(2048, Math.round(w * height / width)));
  const ctx = canvas.getContext('2d');
  if (background) {
    ctx.fillStyle = background;
    ctx.beginPath();
    ctx.roundRect(0, 0, w, h, Math.min(6, h / 12));
    ctx.fill();
  }
  const lineHeight = h/rows;
  const stroke = options.shadow ? (options.readout ? 9 : 4) : 0;
  const inset = Math.min(w/4, background ? lineHeight * 0.22 : 2 + stroke);
  ctx.fillStyle = color;
  ctx.textAlign = align;
  ctx.textBaseline = 'middle';
  const face = mono ? 'ui-monospace, "SF Mono", monospace' : '"Instrument Sans", -apple-system, system-ui, sans-serif';
  const font = n => weight + ' ' + Math.round(n) + 'px ' + face;
  const fit = w - 2 * inset;
  const x = align === 'left' ? inset : align === 'right' ? w - inset : w / 2;
  if (options.shadow) {
    ctx.shadowColor = "rgba(2,7,14,.95)";
    ctx.shadowOffsetY = 2;
    ctx.shadowBlur = 11;
    ctx.strokeStyle = "rgba(3,10,17,.55)";
    ctx.lineWidth = stroke;
    if (options.readout) {
      ctx.lineJoin='round';
      ctx.shadowBlur=18;
      ctx.strokeStyle='rgba(0,13,23,.78)';
    }
  }
  for (let i = 0; i < rows; i++) {
    const secondary = i === lines.length;
    const shrink = secondary || options.fit;
    const pixels = Math.round((secondary ? .85 : size) * lineHeight);
    let word = Array.from(secondary ? String(options.secondary) : lines[i]).slice(0, 180).join('');
    ctx.font = font(pixels);
    const scale = Math.min(1, fit / Math.max(1, ctx.measureText(word).width));
    ctx.font = font(shrink ? Math.max(1, Math.floor(pixels * scale)) : pixels * Math.max(.62, scale));
    if (!shrink && ctx.measureText(word).width > fit) {
      const letters = Array.from(word);
      while (letters.length && ctx.measureText(letters.join('') + '…').width > fit) letters.pop();
      word = letters.join('') + '…';
    }
    const y = lineHeight * (i + (secondary ? .47 : .53));
    if (secondary) ctx.fillStyle = options.secondaryColor || color;
    else if (stroke) {
      if (options.readout) ctx.strokeText(word, x, y, fit);
      ctx.strokeText(word, x, y, fit);
    }
    ctx.fillText(word, x, y, fit);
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
