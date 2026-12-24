// 物品的貼圖：疊起來、乘上顏色，變成一張圖。
import { type Look, assetUrl } from "../../../api";

const load = async (url: string): Promise<HTMLImageElement> => {
  const image = new Image();
  // 要讀出像素才能上色和擠出厚度，所以要允許跨來源。
  image.crossOrigin = "anonymous";
  image.src = url;
  await image.decode();
  return image;
};

/** 把每一層疊成一張正方形的圖。會動的材質直向排列，只取第一格。沒有貼圖或讀不到時是 `null`。 */
export async function compose(look: Look, version: string): Promise<HTMLCanvasElement | null> {
  try {
    const images = await Promise.all(look.layers.map((layer) => load(assetUrl(layer.texture, version))));
    if (images.length === 0) return null;
    const size = Math.max(...images.map((image) => image.width));
    const [canvas, layer] = [0, 1].map(() => Object.assign(document.createElement("canvas"), { width: size, height: size }));
    const [target, scratch] = [canvas, layer].map((c) => c.getContext("2d", { willReadFrequently: true })!);
    for (const context of [target, scratch]) context.imageSmoothingEnabled = false;
    images.forEach((image, i) => {
      const { tint } = look.layers[i];
      const side = Math.min(image.width, image.height);
      scratch.clearRect(0, 0, size, size);
      scratch.drawImage(image, 0, 0, side, side, 0, 0, size, size);
      if (tint !== undefined) {
        const pixels = scratch.getImageData(0, 0, size, size);
        const color = [tint >> 16, (tint >> 8) & 255, tint & 255];
        for (let at = 0; at < pixels.data.length; at++) if (at % 4 < 3) pixels.data[at] = (pixels.data[at] * color[at % 4]) / 255;
        scratch.putImageData(pixels, 0, 0);
      }
      target.drawImage(layer, 0, 0);
    });
    return canvas;
  } catch {
    return null;
  }
}

/** 給一般圖示用的網址。只有一層、不必上色時直接用原圖。 */
export async function pictureUrl(look: Look, version: string): Promise<string | null> {
  if (look.layers.length === 0) return null;
  if (look.layers.length === 1 && look.layers[0].tint === undefined) return assetUrl(look.layers[0].texture, version);
  return (await compose(look, version))?.toDataURL() ?? null;
}
