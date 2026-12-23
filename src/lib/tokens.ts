function read(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

export function pixels(name: string): number {
  return parseFloat(read(name));
}

export function time(name: string): number {
  const value = read(name);
  return parseFloat(value) / (value.endsWith("ms") ? 1000 : 1);
}
