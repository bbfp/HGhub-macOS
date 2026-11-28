import assert from "node:assert/strict";
import test from "node:test";
import { defaultStartupTab, detectPlatform, mediaBase, sitePageUrl } from "../../src/platform.ts";

test("macOS uses its registered custom scheme for media", () => {
  const platform = detectPlatform("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15");
  assert.equal(platform, "macos");
  assert.equal(mediaBase(platform), "hg://localhost");
});

test("Windows and Android keep their existing media origins", () => {
  assert.equal(mediaBase(detectPlatform("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")), "http://hg.localhost");
  assert.equal(mediaBase(detectPlatform("Mozilla/5.0 (Linux; Android 15)")), "http://hg.localhost");
});

test("macOS starts in 我的 while other platforms keep 首页", () => {
  assert.equal(defaultStartupTab("macos"), "profile");
  assert.equal(defaultStartupTab("windows"), "home");
  assert.equal(defaultStartupTab("android"), "home");
});

test("site links preserve a mirror's directory exactly once", () => {
  const base = "https://example.com/sites/hg";
  assert.equal(sitePageUrl(base, ""), base + "/");
  assert.equal(sitePageUrl(base, "/video/12/"), base + "/video/12/");
  assert.equal(sitePageUrl(base, "/sites/hg/video/12/?x=a%2Fb"), base + "/video/12/?x=a%2Fb");
  assert.equal(sitePageUrl(base, "/sites/hg2/file"), base + "/sites/hg2/file");
});
