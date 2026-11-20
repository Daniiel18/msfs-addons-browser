import { api } from "./tauri";

/**
 * (v6.2.30 / R7) Utilities to export an SVG card as an image.
 *
 * We rasterize the SVG (self-contained: vector + text, no external
 * images to avoid a "tainted" canvas) to PNG on a canvas and then:
 *   · we copy it to the clipboard (share by pasting into Discord/WhatsApp)
 *   · or save it to disk via the backend command `save_binary_file`.
 */

export async function svgToPngBlob(
  svg: string,
  width: number,
  height: number,
  scale = 2,
  // (v7.4.2) OPAQUE background under the SVG: a PNG with transparent pixels
  // (e.g. rounded corners) comes out with white/gray corners when
  // pasted into WhatsApp/Discord.
  background = "#141416",
): Promise<Blob> {
  const svgBlob = new Blob([svg], { type: "image/svg+xml;charset=utf-8" });
  const url = URL.createObjectURL(svgBlob);
  try {
    const img = new Image();
    img.width = width;
    img.height = height;
    await new Promise<void>((resolve, reject) => {
      img.onload = () => resolve();
      img.onerror = () => reject(new Error("no se pudo rasterizar el SVG"));
      img.src = url;
    });
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(width * scale);
    canvas.height = Math.round(height * scale);
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("canvas 2d no disponible");
    ctx.fillStyle = background;
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.scale(scale, scale);
    ctx.drawImage(img, 0, 0, width, height);
    return await new Promise<Blob>((resolve, reject) =>
      canvas.toBlob(
        (b) => (b ? resolve(b) : reject(new Error("toBlob devolvió null"))),
        "image/png",
      ),
    );
  } finally {
    URL.revokeObjectURL(url);
  }
}

export async function copyImageToClipboard(blob: Blob): Promise<boolean> {
  try {
    // ClipboardItem puede no existir en runtimes viejos.
    const CI = (window as unknown as { ClipboardItem?: typeof ClipboardItem })
      .ClipboardItem;
    if (!CI || !navigator.clipboard?.write) return false;
    await navigator.clipboard.write([new CI({ "image/png": blob })]);
    return true;
  } catch {
    return false;
  }
}

function blobToDataUrl(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const fr = new FileReader();
    fr.onload = () => resolve(String(fr.result));
    fr.onerror = () => reject(new Error("no se pudo leer el blob"));
    fr.readAsDataURL(blob);
  });
}

export type SaveResult = "saved" | "cancelled" | "error";

export async function savePngToDisk(
  blob: Blob,
  defaultName: string,
): Promise<SaveResult> {
  try {
    const path = await api.pickSavePath(defaultName, [
      { name: "PNG", extensions: ["png"] },
    ]);
    if (!path) return "cancelled";
    const dataUrl = await blobToDataUrl(blob);
    await api.saveBinaryFile(path, dataUrl);
    return "saved";
  } catch {
    return "error";
  }
}
