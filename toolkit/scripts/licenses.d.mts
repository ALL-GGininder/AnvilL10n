export type Package = { name: string; version: string; license: string | null; source: string; texts: string[] };
export function licenseTexts(folder: string): string[];
export function render(packages: Package[]): string;
export function linked(): Package[];
export function writeLicenses(folder: string): number;
export function bundled(): Package[];
