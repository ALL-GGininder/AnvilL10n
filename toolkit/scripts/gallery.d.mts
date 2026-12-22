import type { ViteDevServer } from "vite";
export function dumpThemes(kinds?: string[]): { folder: string; made: string[] };
export function serveGallery(folder: string, port: number): Promise<{ server: ViteDevServer; url: string }>;
