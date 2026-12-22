// 全部測試共用一份材質和一個開發伺服器。
import type { TestProject } from "vitest/node";
import { dumpThemes, serveGallery } from "../../scripts/gallery.mjs";

declare module "vitest" {
  export interface ProvidedContext { gallery: { url: string; folder: string; kinds: string[] } }
}

export default async function setup(project: TestProject) {
  // 有安裝遊戲時，連本機遊戲的材質一起比。
  const { folder, made } = dumpThemes();
  const { server, url } = await serveGallery(folder, 0);
  project.provide("gallery", { url, folder, kinds: made });
  return () => server.close();
}
