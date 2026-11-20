// Images the user pastes or picks (palette and conversation window). The webview decodes them
// (any format it can show), scales them down and flattens transparency onto white; the core then
// encodes them like a screenshot and attaches them to the next question.
import { brain } from "./brain";

/** Longest edge sent to Claude, as for screenshots. */
const IMAGE_MAX_EDGE = 1568;
/** What the file picker offers (the core reads only these). */
export const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "heif", "tif", "tiff", "avif"];

/** The first image in a clipboard / drop payload, if any. */
export function imageFrom(data: DataTransfer | null): File | null {
  for (const item of data?.items ?? []) {
    if (item.kind === "file" && item.type.startsWith("image/")) return item.getAsFile();
  }
  return null;
}

/**
 * Attach an image to the next question (replacing any pending attachment). Returns its thumbnail;
 * throws an Error with a message for the user.
 */
export async function attachImage(file: Blob): Promise<string> {
  let bitmap: ImageBitmap;
  try {
    bitmap = await createImageBitmap(file);
  } catch {
    throw new Error("Huohuo can't open that kind of image. Try a PNG, JPEG, GIF or WebP.");
  }
  const scale = Math.min(1, IMAGE_MAX_EDGE / Math.max(bitmap.width, bitmap.height));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(bitmap.width * scale));
  canvas.height = Math.max(1, Math.round(bitmap.height * scale));
  const ctx = canvas.getContext("2d")!;
  ctx.fillStyle = "#fff"; // JPEG has no transparency
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.imageSmoothingQuality = "high";
  ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  bitmap.close();
  const png = await new Promise<Blob>((resolve, reject) =>
    canvas.toBlob((b) => (b ? resolve(b) : reject(new Error("Could not prepare that image."))), "image/png"),
  );
  return brain.attachImage(new Uint8Array(await png.arrayBuffer()));
}
