import { afterAll, describe, expect, it } from "vitest";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { cargoLockVersion } from "./release-check.mjs";
import {
  cell,
  CHECKOUT,
  compareVersions,
  evalCfg,
  fenceFor,
  findLocalPaths,
  groupTexts,
  installerText,
  isNormalForPlatform,
  licenceFileNames,
  licenceLabel,
  listItem,
  localRoots,
  narrowToTree,
  normalizeText,
  NOTICES_FILE,
  npmComponent,
  npmLicence,
  ownLicencePart,
  parseCargoTree,
  readLicenceTexts,
  redactLocalPaths,
  renderNotices,
  repositoryUrl,
  targetApplies,
  unexpectedEntries,
  walkShippedCrates,
  WEBVIEW2_LOADER,
  webviewLoader,
  webviewMode,
  webviewText,
  wrap,
  writeIfChanged,
} from "./third-party-notices.mjs";

// Made-up metadata, crates, folders and environments only: no real path or
// user name appears here.

const W = path.win32;
const tmp = mkdtempSync(path.join(os.tmpdir(), "third-party-notices-"));
afterAll(() => rmSync(tmp, { recursive: true, force: true }));

// ---------- made-up cargo metadata ----------

function crate(name, version, { procMacro = false, license = "MIT OR Apache-2.0" } = {}) {
  return {
    id: `registry+https://github.com/rust-lang/crates.io-index#${name}@${version}`,
    name,
    version,
    license,
    license_file: null,
    repository: `https://github.com/example/${name}`,
    manifest_path: `/registry/${name}-${version}/Cargo.toml`,
    targets: [{ kind: [procMacro ? "proc-macro" : "lib"], name }],
  };
}

/** A resolve edge; kinds are [kind, target] pairs (kind null = normal). */
function edge(to, ...kinds) {
  return { name: to.name, pkg: to.id, dep_kinds: kinds.map(([kind, target]) => ({ kind, target })) };
}

const C = {
  root: { ...crate("tickpane", "1.0.0"), id: "path+file:///checkout/src-tauri#tickpane@1.0.0" },
  serde: crate("serde", "1.0.0"),
  serdeCore: crate("serde_core", "1.0.0"),
  serdeDerive: crate("serde_derive", "1.0.0", { procMacro: true }),
  syn: crate("syn", "2.0.0"),
  unicodeIdent: crate("unicode-ident", "1.0.0"),
  memchr: crate("memchr", "2.7.0", { license: "Unlicense OR MIT" }),
  serdeJson: crate("serde_json", "1.0.0"),
  itoa: crate("itoa", "1.0.0"),
  tauriBuild: crate("tauri-build", "2.0.0"),
  toml: crate("toml", "0.9.0"),
  tempfile: crate("tempfile", "3.0.0"),
  windowsSys: crate("windows-sys", "0.59.0"),
  winreg: crate("winreg", "0.55.0"),
  libc: crate("libc", "0.2.0"),
  mio: crate("mio", "1.0.0"),
  forTriple: crate("only-for-this-triple", "0.1.0"),
  forMac: crate("only-for-mac", "0.1.0"),
};

const NODES = {
  root: [
    edge(C.serde, [null, null]),
    edge(C.serdeDerive, [null, null]),
    edge(C.serdeJson, [null, null], [null, 'cfg(target_arch = "wasm32")']),
    edge(C.tauriBuild, ["build", null]),
    edge(C.tempfile, ["dev", null]),
    edge(C.windowsSys, [null, "cfg(windows)"]),
    edge(C.winreg, [null, 'cfg(all(target_os = "windows", target_env = "msvc", not(windows_raw_dylib)))']),
    edge(C.libc, [null, "cfg(unix)"]),
    edge(C.mio, ["build", null], [null, 'cfg(target_os = "linux")']),
    edge(C.forTriple, [null, "x86_64-pc-windows-msvc"]),
    edge(C.forMac, [null, "aarch64-apple-darwin"]),
  ],
  serde: [edge(C.serdeCore, [null, null])],
  serdeDerive: [edge(C.syn, [null, null]), edge(C.memchr, [null, null])],
  syn: [edge(C.unicodeIdent, [null, null])],
  serdeJson: [edge(C.itoa, [null, null]), edge(C.memchr, [null, null]), edge(C.serde, [null, null])],
  tauriBuild: [edge(C.toml, [null, null])],
};

function metadata() {
  const packages = Object.values(C);
  return {
    packages,
    workspace_members: [C.root.id],
    resolve: {
      root: C.root.id,
      nodes: Object.entries(C).map(([key, p]) => ({ id: p.id, deps: NODES[key] ?? [], features: [] })),
    },
  };
}

const names = (crates) => crates.map((c) => c.name);

// ---------- platform conditions ----------

describe("evalCfg and targetApplies", () => {
  it("evaluates names, key = value pairs, all, any and not for x86_64-pc-windows-msvc", () => {
    expect(evalCfg("cfg(windows)")).toBe(true);
    expect(evalCfg("cfg(unix)")).toBe(false);
    expect(evalCfg('cfg(target_os = "windows")')).toBe(true);
    expect(evalCfg('cfg(target_os = "macos")')).toBe(false);
    expect(evalCfg('cfg(all(any(target_arch = "x86_64", target_arch = "arm64ec"), target_env = "msvc", not(windows_raw_dylib)))')).toBe(true);
    expect(evalCfg('cfg(any(target_os = "linux", target_os = "dragonfly", target_os = "freebsd"))')).toBe(false);
    expect(evalCfg('cfg(not(all(target_arch = "wasm32", any(target_os = "unknown", target_os = "none"))))')).toBe(true);
    expect(evalCfg('cfg(all(tokio_unstable, target_os = "linux"))')).toBe(false);
    expect(evalCfg('cfg(target_has_atomic = "64")')).toBe(true);
    expect(evalCfg("cfg(all())")).toBe(true);
    expect(evalCfg("cfg(any())")).toBe(false);
    expect(evalCfg("cfg(any(unix, windows,))")).toBe(true);
  });
  it("refuses a malformed condition instead of guessing", () => {
    for (const bad of ["cfg(windows", "cfg(foo(windows))", "cfg(not(unix, windows))", 'cfg(target_os = windows)', "cfg(windows) x", "cfg()", "unix"]) {
      expect(() => evalCfg(bad), bad).toThrow(/cannot read the platform condition/);
    }
  });
  it("takes no target as every platform, and a triple only for itself", () => {
    expect(targetApplies(null)).toBe(true);
    expect(targetApplies(undefined)).toBe(true);
    expect(targetApplies("x86_64-pc-windows-msvc")).toBe(true);
    expect(targetApplies("aarch64-apple-darwin")).toBe(false);
    expect(targetApplies('cfg(target_family = "windows")')).toBe(true);
  });
  it("calls an edge normal only when a kind-null entry holds for the platform", () => {
    expect(isNormalForPlatform(edge(C.serde, [null, null]))).toBe(true);
    expect(isNormalForPlatform(edge(C.mio, ["build", null], [null, "cfg(unix)"]))).toBe(false);
    expect(isNormalForPlatform(edge(C.tempfile, ["dev", null]))).toBe(false);
    expect(isNormalForPlatform(edge(C.serdeJson, [null, "cfg(unix)"], [null, "cfg(windows)"]))).toBe(true);
    expect(() => isNormalForPlatform({ name: "old", pkg: "x" })).toThrow(/dep_kinds/);
  });
});

// ---------- the walk ----------

describe("walkShippedCrates", () => {
  const shipped = names(walkShippedCrates(metadata()));

  it("follows normal dependencies for the platform, sorted, without Tickpane itself", () => {
    expect(shipped).toEqual(["itoa", "memchr", "only-for-this-triple", "serde", "serde_core", "serde_json", "windows-sys", "winreg"]);
  });
  it("leaves out build and dev dependencies and what only they use", () => {
    for (const name of ["tauri-build", "toml", "tempfile"]) expect(shipped).not.toContain(name);
  });
  it("leaves out dependencies of other platforms, also when another kind is listed for this one", () => {
    for (const name of ["libc", "mio", "only-for-mac"]) expect(shipped).not.toContain(name);
  });
  it("leaves out proc-macro crates and what only they use, but keeps a crate also used normally", () => {
    for (const name of ["serde_derive", "syn", "unicode-ident"]) expect(shipped).not.toContain(name);
    expect(shipped).toContain("memchr"); // serde_derive's dependency, but serde_json's too
  });
  it("stops when the root package is missing", () => {
    expect(() => walkShippedCrates({ ...metadata(), workspace_members: [] })).toThrow(/no workspace package named tickpane/);
  });
});

describe("parseCargoTree and narrowToTree", () => {
  const crates = walkShippedCrates(metadata());
  const tree = parseCargoTree(
    ["tickpane v1.0.0 (D:\\somewhere\\src-tauri)", "serde v1.0.0", "serde_core v1.0.0", "serde v1.0.0 (*)", "", "itoa v1.0.0", "memchr v2.7.0\r", "serde_json v1.0.0"].join("\n"),
  );

  it("reads name and version, ignoring repeats, sources and blank lines", () => {
    expect([...tree].sort()).toEqual(["itoa 1.0.0", "memchr 2.7.0", "serde 1.0.0", "serde_core 1.0.0", "serde_json 1.0.0", "tickpane 1.0.0"]);
  });
  it("keeps the crates cargo tree lists and reports the others", () => {
    const { kept, left } = narrowToTree(crates, tree);
    expect(names(kept)).toEqual(["itoa", "memchr", "serde", "serde_core", "serde_json"]);
    expect(names(left)).toEqual(["only-for-this-triple", "windows-sys", "winreg"]);
  });
  it("stops when cargo tree lists nothing or a crate the walk did not find", () => {
    expect(() => narrowToTree(crates, parseCargoTree("tickpane v1.0.0 (x)\n"))).toThrow(/no dependencies/);
    expect(() => narrowToTree(crates, parseCargoTree("serde v1.0.0\nsyn v2.0.0\n"))).toThrow(/syn 2\.0\.0/);
  });
});

// ---------- licence files ----------

describe("licenceFileNames", () => {
  it("picks LICENSE*, LICENCE*, COPYING*, COPYRIGHT* and NOTICE* files in any case, sorted", () => {
    const entries = [
      "LICENSE-MIT",
      "license-apache-2.0",
      "COPYING",
      "NOTICE",
      "NOTICE.txt",
      "COPYRIGHT",
      "Licence.md",
      "UNLICENSE",
      "README.md",
      "Cargo.toml",
      "licensing.rs",
    ].map((name) => ({ name, isFile: true }));
    entries.push({ name: "LICENSES", isFile: false }, { name: "src", isFile: false });
    expect(licenceFileNames(entries)).toEqual(["COPYING", "COPYRIGHT", "LICENSE-MIT", "Licence.md", "NOTICE", "NOTICE.txt", "license-apache-2.0"]);
  });
});

describe("readLicenceTexts", () => {
  const dir = path.join(tmp, "some-crate-1.0.0");
  mkdirSync(path.join(dir, "legal"), { recursive: true });
  writeFileSync(path.join(dir, "LICENSE-MIT"), "\uFEFF\r\nMIT License   \r\n\r\nCopyright (c) Someone\r\n\r\n");
  writeFileSync(path.join(dir, "NOTICE"), "Apache notice of some-crate\n");
  writeFileSync(path.join(dir, "LICENSE-EMPTY"), " \n\n");
  writeFileSync(path.join(dir, "LICENSE.bin"), Buffer.from([0x4c, 0x00, 0x49]));
  writeFileSync(path.join(dir, "legal", "EXTRA-TERMS.txt"), "Extra terms\n");
  writeFileSync(path.join(dir, "Cargo.toml"), "[package]\n");
  writeFileSync(path.join(tmp, "outside.txt"), "must not be read\n");

  it("reads the licence and notice files, normalized, skipping empty and binary ones", () => {
    expect(readLicenceTexts(dir)).toEqual([
      { file: "LICENSE-MIT", text: "MIT License\n\nCopyright (c) Someone" },
      { file: "NOTICE", text: "Apache notice of some-crate" },
    ]);
  });
  it("adds the file license_file names, inside the crate only, once", () => {
    expect(readLicenceTexts(dir, "legal/EXTRA-TERMS.txt").map((t) => t.file)).toEqual(["LICENSE-MIT", "NOTICE", "legal/EXTRA-TERMS.txt"]);
    expect(readLicenceTexts(dir, "license-mit").map((t) => t.file)).toEqual(["LICENSE-MIT", "NOTICE"]);
    expect(readLicenceTexts(dir, "../outside.txt").map((t) => t.file)).toEqual(["LICENSE-MIT", "NOTICE"]);
    expect(readLicenceTexts(dir, "missing.txt").map((t) => t.file)).toEqual(["LICENSE-MIT", "NOTICE"]);
  });
  it("gives no texts for a folder without licence files", () => {
    const bare = path.join(tmp, "bare-crate-0.1.0");
    mkdirSync(bare, { recursive: true });
    writeFileSync(path.join(bare, "Cargo.toml"), "[package]\n");
    expect(readLicenceTexts(bare)).toEqual([]);
  });
});

describe("normalizeText and ownLicencePart", () => {
  it("drops the byte order mark, CRs, spaces at line ends and blank lines at the ends", () => {
    expect(normalizeText("\uFEFF\n\n  Title  \r\nline\t\r\rlast\n\n")).toBe("  Title\nline\n\nlast");
  });
  it("cuts Vite's list of the dependencies bundled into its own build", () => {
    const text = "# Vite core license\nMIT License\n\nCopyright (c) Vite\n\n# Licenses of bundled dependencies\nThe published Vite artifact ...\n## esbuild\nMIT";
    expect(ownLicencePart(text)).toBe("# Vite core license\nMIT License\n\nCopyright (c) Vite");
    expect(ownLicencePart("MIT License\n\nCopyright (c) Svelte")).toBe("MIT License\n\nCopyright (c) Svelte");
  });
});

describe("npmComponent", () => {
  it("reads an npm package's version, licence, repository and texts", () => {
    const modules = path.join(tmp, "node_modules");
    const dir = path.join(modules, "@scope", "pkg");
    mkdirSync(dir, { recursive: true });
    writeFileSync(path.join(dir, "package.json"), JSON.stringify({ name: "@scope/pkg", version: "2.1.0", license: "Apache-2.0 OR MIT", repository: { type: "git", url: "git+https://github.com/scope/pkg.git", directory: "packages/pkg" } }));
    writeFileSync(path.join(dir, "LICENSE_MIT"), "MIT text\r\n");
    expect(npmComponent("@scope/pkg", modules)).toEqual({
      kind: "npm",
      name: "@scope/pkg",
      version: "2.1.0",
      license: "Apache-2.0 OR MIT",
      repository: "https://github.com/scope/pkg",
      texts: [{ file: "LICENSE_MIT", text: "MIT text" }],
    });
    expect(() => npmComponent("not-installed", modules)).toThrow(/run npm ci/);
  });
});

describe("repositoryUrl, licenceLabel and npmLicence", () => {
  it("makes repository values browsable", () => {
    expect(repositoryUrl("https://github.com/serde-rs/serde")).toBe("https://github.com/serde-rs/serde");
    expect(repositoryUrl("https://github.com/x/y.git/")).toBe("https://github.com/x/y");
    expect(repositoryUrl({ type: "git", url: "git+https://github.com/vitejs/vite.git" })).toBe("https://github.com/vitejs/vite");
    expect(repositoryUrl("git://github.com/a/b.git")).toBe("https://github.com/a/b");
    expect(repositoryUrl("git@github.com:a/b.git")).toBe("https://github.com/a/b");
    expect(repositoryUrl("github:a/b")).toBe("https://github.com/a/b");
    expect(repositoryUrl("a/b")).toBe("https://github.com/a/b");
    expect(repositoryUrl(null)).toBeNull();
    expect(repositoryUrl("  ")).toBeNull();
  });
  it("shows the SPDX expression, else the licence file named, else says so", () => {
    expect(licenceLabel("MIT OR Apache-2.0", null)).toBe("MIT OR Apache-2.0");
    expect(licenceLabel(null, "LICENSE.txt")).toBe("see LICENSE.txt");
    expect(licenceLabel(null, "C:\\somewhere\\LICENSE")).toBe("see LICENSE");
    expect(licenceLabel(null, null)).toBe("not given");
  });
  it("reads package.json licence fields old and new", () => {
    expect(npmLicence({ license: "MIT" })).toBe("MIT");
    expect(npmLicence({ license: { type: "ISC" } })).toBe("ISC");
    expect(npmLicence({ licenses: [{ type: "MIT" }, { type: "Apache-2.0" }] })).toBe("MIT OR Apache-2.0");
    expect(npmLicence({})).toBe("not given");
  });
});

// ---------- grouping and output ----------

function component(kind, name, version, texts, license = "MIT") {
  return { kind, name, version, license, repository: `https://example.org/${name}`, texts };
}

const MIT_A = "MIT License\n\nCopyright (c) A";
const APACHE = "Apache License\nVersion 2.0, January 2004";
const SAMPLE = () => [
  component("crate", "zeta", "1.0.0", [{ file: "LICENSE-MIT", text: MIT_A }, { file: "LICENSE-APACHE", text: APACHE }], "MIT OR Apache-2.0"),
  component("crate", "alpha", "0.10.0", [{ file: "LICENSE", text: APACHE }], "Apache-2.0"),
  component("crate", "alpha", "0.9.0", [{ file: "license-mit", text: MIT_A }]),
  component("crate", "no-files", "0.1.0", [], "BSD-3-Clause"),
  component("npm", "@scope/pkg", "2.0.0", [{ file: "LICENSE_APACHE-2.0", text: APACHE }], "Apache-2.0 OR MIT"),
];

describe("groupTexts", () => {
  it("gives each identical text once, with every crate and package it covers", () => {
    const groups = groupTexts(SAMPLE());
    expect(groups.map((g) => g.text)).toEqual([MIT_A, APACHE]);
    expect(groups[0].users.map((u) => `${u.component.name} ${u.component.version} ${u.file}`)).toEqual(["alpha 0.9.0 license-mit", "zeta 1.0.0 LICENSE-MIT"]);
    expect(groups[1].users.map((u) => `${u.component.name} ${u.component.version} ${u.file}`)).toEqual([
      "alpha 0.10.0 LICENSE",
      "zeta 1.0.0 LICENSE-APACHE",
      "@scope/pkg 2.0.0 LICENSE_APACHE-2.0",
    ]);
  });
  it("groups texts that differ only in line ends and spaces at line ends", () => {
    const a = component("crate", "a", "1.0.0", [{ file: "LICENSE", text: normalizeText("X\r\nY  \r\n") }]);
    const b = component("crate", "b", "1.0.0", [{ file: "COPYING", text: normalizeText("X\nY\n") }]);
    expect(groupTexts([a, b])).toHaveLength(1);
  });
});

describe("renderNotices", () => {
  const model = (crates, packages, extra = {}) => ({
    productName: "Tickpane",
    version: "1.0.0",
    crates,
    packages,
    webviewMode: "downloadBootstrapper",
    cli: { version: "2.11.5", license: "Apache-2.0 OR MIT" },
    ...extra,
  });
  const sample = SAMPLE();
  const text = renderNotices(model(sample.filter((c) => c.kind === "crate"), sample.filter((c) => c.kind === "npm")));

  it("lists the crates and packages in tables with their text numbers", () => {
    expect(text.startsWith("# Third-party notices\n\nTickpane 1.0.0 contains open-source software")).toBe(true);
    expect(text).toContain("- Rust crates compiled into tickpane.exe: 4, and the Rust standard library\n");
    expect(text).toContain("- JavaScript packages bundled into its pages: 1\n");
    expect(text).toContain("- Licence and notice texts, each given once: 2\n");
    expect(text).toContain("| Crate | Version | Licence | Repository | Texts |\n| --- | --- | --- | --- | --- |\n");
    expect(text).toContain("| alpha | 0.9.0 | MIT | https://example.org/alpha | 1 |\n| alpha | 0.10.0 | Apache-2.0 | https://example.org/alpha | 2 |\n");
    expect(text).toContain("| zeta | 1.0.0 | MIT OR Apache-2.0 | https://example.org/zeta | 1, 2 |\n");
    expect(text).toContain("| @scope/pkg | 2.0.0 | Apache-2.0 OR MIT | https://example.org/@scope/pkg | 2 |\n");
    expect(text).toContain("The Rust standard library is compiled into tickpane.exe as well");
  });
  it("lists a crate without a licence file by SPDX id and repository", () => {
    expect(text).toContain("| no-files | 0.1.0 | BSD-3-Clause | https://example.org/no-files | none |\n");
    expect(text).toContain("## Without a licence file\n");
    expect(text).toContain("| no-files | 0.1.0 | BSD-3-Clause | https://example.org/no-files |\n");
    const complete = renderNotices(model(sample.filter((c) => c.kind === "crate" && c.texts.length > 0), []));
    expect(complete).not.toContain("## Without a licence file");
  });
  it("gives each text once, after the files and crates it covers", () => {
    expect(text).toContain(
      "### Text 1\n\n- LICENSE-MIT: zeta 1.0.0\n- license-mit: alpha 0.9.0\n\n```text\nMIT License\n\nCopyright (c) A\n```\n",
    );
    expect(text).toContain("### Text 2\n\n- LICENSE: alpha 0.10.0\n- LICENSE-APACHE: zeta 1.0.0\n- LICENSE_APACHE-2.0: @scope/pkg 2.0.0 (npm)\n\n```text\n");
    expect(text.split("Copyright (c) A")).toHaveLength(2);
  });
  it("has the WebView2 and Setup sections", () => {
    expect(text).toContain("## Microsoft Edge WebView2\n\nTickpane shows its windows with Microsoft Edge WebView2");
    expect(text).toContain("## Setup\n\nSetup (Tickpane_1.0.0_x64-setup.exe) is made by Tauri's bundler (the Tauri CLI\n2.11.5");
    expect(text).toContain("zlib/libpng licence");
  });
  it("is the same bytes whatever order the input comes in, with LF line ends and one final newline", () => {
    const shuffled = renderNotices(model([...sample.filter((c) => c.kind === "crate")].reverse(), sample.filter((c) => c.kind === "npm")));
    expect(shuffled).toBe(text);
    expect(text).not.toContain("\r");
    expect(text.endsWith("```\n")).toBe(true);
    expect(text.endsWith("\n\n")).toBe(false);
  });
  it("escapes table cells and fences texts that hold backticks", () => {
    const odd = component("crate", "odd", "1.0.0", [{ file: "LICENSE", text: "Use ```code``` and ````more````" }], "MIT | weird");
    const out = renderNotices(model([odd], []));
    expect(out).toContain("| odd | 1.0.0 | MIT \\| weird |");
    expect(out).toContain("`````text\nUse ```code``` and ````more````\n`````\n");
    expect(cell(" a\n|b ")).toBe("a \\|b");
    expect(fenceFor("no backticks")).toBe("```");
  });
});

describe("wrap and listItem", () => {
  it("breaks prose at spaces within the width", () => {
    expect(wrap("aaa bbb ccc ddd", 7)).toBe("aaa bbb\nccc ddd");
    expect(wrap("a-very-long-word x", 5)).toBe("a-very-long-word\nx");
  });
  it("breaks a list item between items, keeping a crate's name and version together", () => {
    expect(listItem("LICENSE:", ["alpha 1.0.0", "beta 2.0.0", "gamma 3.0.0"], 30)).toBe("- LICENSE: alpha 1.0.0,\n  beta 2.0.0, gamma 3.0.0");
  });
});

describe("webviewMode, webviewText and installerText", () => {
  it("reads the install mode, downloadBootstrapper by default", () => {
    expect(webviewMode({})).toBe("downloadBootstrapper");
    expect(webviewMode({ bundle: { windows: { webviewInstallMode: { type: "embedBootstrapper", silent: true } } } })).toBe("embedBootstrapper");
    expect(webviewMode({ bundle: { windows: { webviewInstallMode: { type: "fixedRuntime", path: "x" } } } })).toBe("fixedRuntime");
  });
  it("says whether Setup embeds Microsoft's bootstrapper", () => {
    expect(webviewText("downloadBootstrapper")).toMatch(/Setup does not contain it/);
    expect(webviewText("embedBootstrapper")).toMatch(/Setup contains Microsoft's WebView2 bootstrapper/);
    expect(webviewText("offlineInstaller")).toMatch(/offline installer/);
    expect(webviewText("fixedRuntime")).toMatch(/fixed version/);
    expect(webviewText("skip")).toMatch(/neither contains nor installs/);
    for (const mode of ["downloadBootstrapper", "embedBootstrapper", "skip", "somethingNew"]) {
      expect(webviewText(mode)).toMatch(/Microsoft's own licence terms\.$/);
    }
  });
  it("names NSIS with its licences and Tauri's plugin", () => {
    const t = installerText("Tickpane_1.0.0_x64-setup.exe", null);
    expect(t).toMatch(/^Setup \(Tickpane_1\.0\.0_x64-setup\.exe\) is made by Tauri's bundler \(https:\/\/github\.com\/tauri-apps\/tauri\)/);
    expect(t).toMatch(/zlib\/libpng licence/);
    expect(t).toMatch(/Common Public License 1\.0/);
    expect(t).toMatch(/nsis_tauri_utils/);
  });
});

describe("webviewLoader", () => {
  const licence = normalizeText(readFileSync(WEBVIEW2_LOADER.licenceFile, "utf8"));
  const sys = (version = "0.38.2") => component("crate", "webview2-com-sys", version, []);
  const notices = (crates, loaderLicence) =>
    renderNotices({ productName: "Tickpane", version: "1.0.0", crates, packages: [], webviewMode: "downloadBootstrapper", loaderLicence, cli: null });

  it("writes no notices without the SDK's licence while webview2-com-sys is among the crates", () => {
    for (const missing of [undefined, null, "", "\r\n", MIT_A]) {
      expect(() => notices([sys()], missing)).toThrow(/webview2-com-sys links Microsoft's WebView2 loader .*webview2-sdk\.txt\) is missing/);
    }
    // Without the crate the program holds no loader, and the notices say nothing of one.
    expect(notices([component("crate", "other", "1.0.0", [])], null)).not.toMatch(/loader/i);
  });
  it("names the loader and gives its licence word for word, once, in the WebView2 section", () => {
    const text = notices([sys()], `\uFEFF${licence.replace(/\n/g, "\r\n")}\r\n`);
    const section = text.slice(text.indexOf("## Microsoft Edge WebView2"), text.indexOf("## Setup"));
    expect(section.replace(/\s+/g, " ")).toContain(
      "tickpane.exe contains Microsoft's WebView2 loader (WebView2LoaderStatic.lib), the part of the WebView2 SDK 1.0.3650.58 " +
        "(https://www.nuget.org/packages/Microsoft.Web.WebView2) that finds WebView2 on the PC. It comes with the crate " +
        "webview2-com-sys 0.38.2 and is under the SDK's own licence:",
    );
    expect(section).toContain(`\n\n\`\`\`text\n${licence}\n\`\`\`\n`);
    expect(text.split("Copyright (C) Microsoft Corporation")).toHaveLength(2);
    expect(text).not.toContain("\r");
  });
  it("leaves the SDK's version out for a version of the crate nobody has looked at", () => {
    expect(webviewLoader([sys("9.9.9")], licence).text).toContain("the part of the WebView2 SDK (https://");
  });
  it("keeps the licence whole, as NuGet gives it for the SDK", () => {
    // The SHA-256 of https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3650.58/License, without spaces at line ends.
    expect(createHash("sha256").update(licence).digest("hex")).toBe("2b39e78c5ea2ac66e1351236372b7d676ceca22b432fd9275f10b77f64abc3ef");
  });
  it("knows the SDK of the crate in Cargo.lock", () => {
    const locked = cargoLockVersion(readFileSync(path.join(CHECKOUT, "src-tauri", "Cargo.lock"), "utf8"), WEBVIEW2_LOADER.crate);
    // After an update of the crate: compare the licence with its SDK's, then add the version to WEBVIEW2_LOADER.sdks.
    if (locked !== null) expect(Object.keys(WEBVIEW2_LOADER.sdks)).toContain(locked);
  });
});

// ---------- privacy ----------

describe("localRoots, findLocalPaths and redactLocalPaths", () => {
  const env = { USERPROFILE: "C:\\Users\\Jane Q", CARGO_HOME: "E:\\cargo-home", LOCALAPPDATA: "C:\\Users\\Jane Q\\AppData\\Local" };
  const roots = localRoots(env, "D:\\Work\\checkout", W);

  it("finds the checkout, the user folder and cargo's folder in any spelling", () => {
    expect(findLocalPaths("clean text, MIT License, /cargo/registry", roots)).toEqual([]);
    expect(findLocalPaths("see c:/users/jane q/.cargo/registry/x", roots)).toEqual(expect.arrayContaining(["<user folder>"]));
    expect(findLocalPaths("at E:\\\\cargo-home\\\\registry", roots)).toEqual(["<cargo home>"]);
    expect(findLocalPaths("file:///D:/Work/checkout/src-tauri", roots)).toEqual(["<checkout>"]);
    expect(findLocalPaths("file:///D:/Work/checkout%20x", localRoots({}, "D:\\Work\\checkout x", W))).toEqual(["<checkout>"]);
    expect(findLocalPaths("C:\\Users\\someone-else\\x", roots)).toEqual(["a path in a user folder"]);
  });
  it("replaces them in printed errors, the longest folder first", () => {
    const plain = localRoots({ USERPROFILE: "C:\\Users\\Jane Q" }, "D:\\Work\\checkout", W);
    const out = redactLocalPaths("failed to read `C:\\Users\\Jane Q\\.cargo\\registry\\src\\x\\Cargo.toml` from D:/Work/checkout/src-tauri", plain);
    expect(out).toBe("failed to read `<cargo home>\\registry\\src\\x\\Cargo.toml` from <checkout>/src-tauri");
    expect(redactLocalPaths("C:\\Users\\Jane Q\\.cargo\\x", roots)).toBe("<user folder>\\.cargo\\x"); // CARGO_HOME is elsewhere here
    expect(redactLocalPaths("C:\\Users\\Other\\x", roots)).toBe("<a user folder>\\x");
  });
  it("defaults CARGO_HOME and RUSTUP_HOME to the user folder's", () => {
    const labels = localRoots({ USERPROFILE: "C:\\Users\\Jane Q" }, "D:\\c", W);
    expect(labels.find((r) => r.label === "<cargo home>").variants).toContain("C:\\Users\\Jane Q\\.cargo");
    expect(labels.find((r) => r.label === "<rustup home>").variants).toContain("C:/Users/Jane Q/.rustup");
  });
});

// ---------- files ----------

describe("writeIfChanged and unexpectedEntries", () => {
  it("writes through a temporary file outside the installed folder, and only on a change", () => {
    const folder = path.join(tmp, "target", "notices");
    const file = path.join(folder, "THIRD-PARTY-NOTICES.md");
    expect(writeIfChanged(file, "one\n", path.dirname(folder))).toBe(true);
    expect(readFileSync(file, "utf8")).toBe("one\n");
    expect(writeIfChanged(file, "one\n", path.dirname(folder))).toBe(false);
    expect(writeIfChanged(file, "two\n", path.dirname(folder))).toBe(true);
    expect(readdirSync(folder)).toEqual(["THIRD-PARTY-NOTICES.md"]);
    expect(readdirSync(path.dirname(folder))).toEqual(["notices"]);
  });
  it("names anything else in the notices folder", () => {
    expect(unexpectedEntries(["THIRD-PARTY-NOTICES.md"])).toEqual([]);
    expect(unexpectedEntries(["x.tmp", "THIRD-PARTY-NOTICES.md", "a.txt"])).toEqual(["a.txt", "x.tmp"]);
  });
  it("puts the notices in src-tauri/target/notices beside this script's folder", () => {
    const checkout = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
    expect(path.relative(checkout, NOTICES_FILE).split(path.sep)).toEqual(["src-tauri", "target", "notices", "THIRD-PARTY-NOTICES.md"]);
  });
});

describe("compareVersions", () => {
  it("orders numeric parts as numbers", () => {
    const versions = ["0.10.0", "0.9.0", "1.0.0", "0.59.0", "0.52.6", "1.2.1+spec-1.1.0"];
    expect([...versions].sort(compareVersions)).toEqual(["0.9.0", "0.10.0", "0.52.6", "0.59.0", "1.0.0", "1.2.1+spec-1.1.0"]);
  });
});
