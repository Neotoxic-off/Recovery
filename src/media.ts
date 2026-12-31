import type { FoundFile } from "./backend";
import { create } from "./dom";
import { extensionOf } from "./text";

/** Formats the embedded browser can decode. */
const VIEWABLE = /\.(jpe?g|jpe|jfif|png|gif|webp|bmp|avif|mp4|m4v|mov|qt|webm|mkv|3gp|3g2|insv)$/iu;

function placeholder(file: FoundFile): HTMLElement {
  const text =
    file.condition === "lost"
      ? "Content erased"
      : `${extensionOf(file.name).toUpperCase()} has no preview`;
  return create("span", "no-preview", text);
}

/** An image or video element, replaced by a short text if it cannot be shown. */
export function createMedia(file: FoundFile, url: string, controls: boolean): HTMLElement {
  if (file.condition === "lost" || !VIEWABLE.test(file.name)) return placeholder(file);
  const media = document.createElement(file.kind === "image" ? "img" : "video");
  if (media instanceof HTMLVideoElement) {
    media.controls = controls;
    media.preload = "metadata";
    media.muted = !controls;
  } else {
    media.alt = "";
    media.decoding = "async";
  }
  media.addEventListener("error", () => {
    media.replaceWith(placeholder(file));
  });
  // The time fragment makes the player show a first frame.
  media.src = url + (file.kind === "video" ? "#t=0.1" : "");
  return media;
}

/** Frees the decoder at once instead of waiting for garbage collection. */
export function releaseMedia(container: HTMLElement): void {
  const video = container.querySelector("video");
  if (video !== null) {
    video.removeAttribute("src");
    video.load();
  }
  container.replaceChildren();
}
