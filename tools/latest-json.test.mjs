import { describe, expect, it } from "vitest";
import { buildLatestJson, parseArgs, PLATFORM_KEYS, rfc3339 } from "./latest-json.mjs";

const good = {
  version: "1.0.0",
  tag: "v1.0.0",
  repo: "bostan7/tickpane",
  setupName: "Tickpane_1.0.0_x64-setup.exe",
  sigName: "Tickpane_1.0.0_x64-setup.exe.sig",
  signature: "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZQ==\n",
  notes: "\n### Added\n- Updates.\n",
  pubDate: "2026-11-25T10:00:00Z",
};

describe("buildLatestJson", () => {
  it("writes both Windows platform keys pointing at the NSIS setup", () => {
    const m = buildLatestJson(good);
    expect(m).toEqual({
      version: "1.0.0",
      notes: "### Added\n- Updates.",
      pub_date: "2026-11-25T10:00:00Z",
      platforms: {
        "windows-x86_64-nsis": {
          signature: "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZQ==",
          url: "https://github.com/bostan7/tickpane/releases/download/v1.0.0/Tickpane_1.0.0_x64-setup.exe",
        },
        "windows-x86_64": {
          signature: "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZQ==",
          url: "https://github.com/bostan7/tickpane/releases/download/v1.0.0/Tickpane_1.0.0_x64-setup.exe",
        },
      },
    });
    expect(Object.keys(m.platforms)).toEqual(PLATFORM_KEYS);
  });

  it("refuses a version that does not match the tag", () => {
    expect(() => buildLatestJson({ ...good, tag: "v1.0.1" })).toThrow(/does not match the tag/);
    expect(() => buildLatestJson({ ...good, version: "v1.0.0" })).toThrow(/not a version/);
  });

  it("refuses a setup of another version, an MSI and a stray .sig", () => {
    expect(() => buildLatestJson({ ...good, setupName: "Tickpane_0.19.0_x64-setup.exe", sigName: undefined })).toThrow(/not the setup of version/);
    expect(() => buildLatestJson({ ...good, setupName: "Tickpane_1.0.0_x64_en-US.msi", sigName: undefined })).toThrow(/NSIS setup/);
    expect(() => buildLatestJson({ ...good, sigName: "other.sig" })).toThrow(/does not belong/);
  });

  it("refuses an empty signature, a bad repo and a bad date", () => {
    expect(() => buildLatestJson({ ...good, signature: " \n" })).toThrow(/empty or not base64/);
    expect(() => buildLatestJson({ ...good, repo: "https://github.com/x/y" })).toThrow(/owner\/name/);
    expect(() => buildLatestJson({ ...good, pubDate: "25 Nov 2026" })).toThrow(/RFC 3339/);
  });

  it("puts a pre-release's tag and file name in the URL as they are", () => {
    const m = buildLatestJson({ ...good, version: "1.0.0-rc.1", tag: "v1.0.0-rc.1", setupName: "Tickpane_1.0.0-rc.1_x64-setup.exe", sigName: undefined });
    expect(m.platforms["windows-x86_64"].url).toMatch(/\/download\/v1\.0\.0-rc\.1\/Tickpane_1\.0\.0-rc\.1_x64-setup\.exe$/);
  });

  it("refuses build data, whose %2B the updater would not download", () => {
    expect(() =>
      buildLatestJson({ ...good, version: "1.0.0-rc.1+b5", tag: "v1.0.0-rc.1+b5", setupName: "Tickpane_1.0.0-rc.1+b5_x64-setup.exe", sigName: undefined }),
    ).toThrow(/build data/);
  });
});

describe("rfc3339", () => {
  it("drops the milliseconds", () => {
    expect(rfc3339(new Date(Date.UTC(2026, 10, 25, 10, 0, 0, 123)))).toBe("2026-11-25T10:00:00Z");
  });
});

describe("parseArgs", () => {
  it("needs the required options", () => {
    expect(parseArgs(["--version", "1.0.0"]).error).toMatch(/--tag is required/);
    expect(parseArgs(["--bogus", "1"]).error).toMatch(/unknown/);
    const all = ["--version", "1", "--tag", "v1", "--repo", "a/b", "--setup", "s", "--sig", "s.sig", "--out", "o"];
    expect(parseArgs(all)).toMatchObject({ version: "1", out: "o" });
  });
});
