/**
 * Turns the paper of a photographed/scanned signature transparent, in place (RGBA pixels).
 * The paper's brightness is taken as the 90th-percentile luminance, so grey-ish phone photos work too;
 * pixels near it fade to transparent, clearly darker pixels (ink) stay opaque with a soft edge between.
 */
export function removeBg(data) {
  const n = data.length / 4;
  const lum = new Float32Array(n);
  const hist = new Uint32Array(256);
  for (let i = 0; i < n; i++) {
    const l = 0.299 * data[i * 4] + 0.587 * data[i * 4 + 1] + 0.114 * data[i * 4 + 2];
    lum[i] = l;
    hist[l | 0]++;
  }
  let bg = 255;
  for (let v = 0, seen = 0; v < 256; v++) if ((seen += hist[v]) >= n * 0.9) { bg = v; break; }
  const hi = bg * 0.85, lo = bg * 0.55; // above hi: paper; below lo: ink
  for (let i = 0; i < n; i++) {
    const a = Math.min(1, Math.max(0, (hi - lum[i]) / (hi - lo)));
    data[i * 4 + 3] = Math.round(data[i * 4 + 3] * a);
  }
}

/** Loads an image file, scales it down to fit `max` px, and returns a transparent-background PNG data URL. */
export async function fileToSignature(file, max = 800) {
  const img = new Image();
  img.src = URL.createObjectURL(file);
  try {
    await img.decode();
  } catch {
    throw new Error('File bukan gambar yang bisa dibaca.');
  } finally {
    URL.revokeObjectURL(img.src);
  }
  const s = Math.min(1, max / Math.max(img.naturalWidth, img.naturalHeight));
  const c = document.createElement('canvas');
  c.width = Math.max(1, Math.round(img.naturalWidth * s));
  c.height = Math.max(1, Math.round(img.naturalHeight * s));
  const ctx = c.getContext('2d');
  ctx.drawImage(img, 0, 0, c.width, c.height);
  const px = ctx.getImageData(0, 0, c.width, c.height);
  removeBg(px.data);
  ctx.putImageData(px, 0, 0);
  return c.toDataURL('image/png');
}
