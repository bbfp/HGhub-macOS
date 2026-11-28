export type Platform = "android" | "windows" | "macos";

export type StartupTab = "home" | "profile";

export function detectPlatform(userAgent: string): Platform {
  if (/Android/i.test(userAgent)) return "android";
  if (/Macintosh|Mac OS X/i.test(userAgent)) return "macos";
  return "windows";
}

/** Wry maps custom schemes to HTTP only on Windows/Android. */
export function mediaBase(platform: Platform): string {
  return platform === "macos" ? "hg://localhost" : "http://hg.localhost";
}

/** Links in a site's pages may already include the mirror's mount directory. */
export function sitePageUrl(base: string, path: string): string {
  const site = new URL(base);
  const suffix = path.startsWith("/") ? path : "/" + path;
  const [pathname] = suffix.split(/[?#]/, 1);
  if (site.pathname !== "/" && (pathname === site.pathname || pathname.startsWith(site.pathname + "/"))) {
    return site.origin + suffix;
  }
  return base + suffix;
}

export function defaultStartupTab(platform: Platform): StartupTab {
  return platform === "macos" ? "profile" : "home";
}
