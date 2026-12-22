import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, describe, expect, it } from "vitest";
import {
  absoluteLinks,
  build,
  check,
  localRefs,
  MARKER,
  parseArgs,
  plainHeadings,
  privacyPage,
  remoteLoads,
  renderMarkdown,
  REPO,
  SHARED,
  SITE_URL,
} from "./build-site.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const temp = mkdtempSync(path.join(os.tmpdir(), "build-site-"));
afterAll(() => rmSync(temp, { recursive: true, force: true }));

const TOKEN = "synthetic-token-for-this-test";

/** What GitHub's Markdown API answers for a small policy (its shape in December 2026). */
const RENDERED = [
  '<div class="markdown-heading"><h1 class="heading-element">Privacy policy</h1><a id="user-content-privacy-policy" class="anchor" aria-label="Permalink: Privacy policy" href="#privacy-policy"><span aria-hidden="true" class="octicon octicon-link"></span></a></div>',
  '<p>The full list is in <a href="docs/data-and-privacy.md">docs/data-and-privacy.md</a>.</p>',
  '<div class="markdown-heading"><h2 class="heading-element">The short version</h2><a id="user-content-the-short-version" class="anchor" aria-label="Permalink: The short version" href="#the-short-version"><span aria-hidden="true" class="octicon octicon-link"></span></a></div>',
  "<ul>\n<li>No telemetry.</li>\n</ul>",
].join("\n");

/**
 * A fetch that records its calls and gives its answers in turn, the last one
 * again and again. An answer that is an Error is thrown.
 */
function fakeFetch(...answers) {
  const calls = [];
  const fetchImpl = async (url, init) => {
    const answer = answers[Math.min(calls.length, answers.length - 1)];
    calls.push({ url, init });
    if (answer instanceof Error) throw answer;
    return answer;
  };
  return { calls, fetchImpl };
}

const ok = (text) => ({ ok: true, status: 200, text: async () => text });

/** A tiny stand-in for the repository, so the folder guards are never tried on the real one. */
function fakeRepo(name) {
  const repo = path.join(temp, name);
  mkdirSync(path.join(repo, "site"), { recursive: true });
  writeFileSync(path.join(repo, "site", "index.html"), '<a href="privacy.html">Privacy</a>');
  writeFileSync(path.join(repo, "site", "privacy.html"), "<main><!-- privacy:start --><h1>Stand-in</h1><!-- privacy:end --></main>");
  writeFileSync(path.join(repo, "PRIVACY.md"), "# Privacy policy\n");
  for (const [from] of SHARED) {
    mkdirSync(path.dirname(path.join(repo, from)), { recursive: true });
    writeFileSync(path.join(repo, from), "");
  }
  return repo;
}

/** The anchors GitHub gives the headings of a Markdown file of the repository. */
function slugs(file) {
  const found = [];
  let fenced = false;
  for (const line of readFileSync(path.join(root, file), "utf8").split(/\r?\n/)) {
    if (line.startsWith("```")) fenced = !fenced;
    const heading = fenced ? null : line.match(/^#{1,6}\s+(.*?)\s*$/);
    if (!heading) continue;
    found.push(
      heading[1]
        .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
        .replace(/[`*]/g, "")
        .toLowerCase()
        .replace(/[^\p{L}\p{N}_\- ]/gu, "")
        .replaceAll(" ", "-"),
    );
  }
  return found;
}

describe("parseArgs", () => {
  it("takes the out folder and --offline", () => {
    expect(parseArgs(["--out", "_site"])).toEqual({ out: "_site", offline: false });
    expect(parseArgs(["--offline", "--out", "x"])).toEqual({ out: "x", offline: true });
  });

  it("refuses a missing folder and an unknown argument", () => {
    expect(parseArgs([])).toEqual({ error: "--out is required" });
    expect(parseArgs(["--out"])).toEqual({ error: "--out needs a folder" });
    expect(parseArgs(["--out", "--offline"])).toEqual({ error: "--out needs a folder" });
    expect(parseArgs(["--force"])).toEqual({ error: "unknown argument --force" });
  });
});

describe("plainHeadings", () => {
  it("gives the heading the id and drops GitHub's wrapper and link icon", () => {
    const html = plainHeadings(RENDERED);
    expect(html).toContain('<h1 id="privacy-policy">Privacy policy</h1>');
    expect(html).toContain('<h2 id="the-short-version">The short version</h2>');
    expect(html).not.toMatch(/markdown-heading|octicon|user-content-|class="anchor"/);
  });

  it("keeps a link inside a heading and leaves other HTML alone", () => {
    const heading =
      '<div class="markdown-heading"><h3 class="heading-element">See <a href="x.md">x</a></h3><a id="user-content-see-x" class="anchor" aria-label="Permalink: See x" href="#see-x"><span aria-hidden="true" class="octicon octicon-link"></span></a></div>';
    expect(plainHeadings(heading)).toBe('<h3 id="see-x">See <a href="x.md">x</a></h3>');
    expect(plainHeadings("<p>No headings here.</p>")).toBe("<p>No headings here.</p>");
    expect(plainHeadings('<li id="user-content-fn-1">Note <a href="#user-content-fnref-1">back</a></li>')).toBe('<li id="fn-1">Note <a href="#fnref-1">back</a></li>');
    expect(plainHeadings('<a href="https://example.com/#user-content-x">Elsewhere</a>')).toBe('<a href="https://example.com/#user-content-x">Elsewhere</a>');
  });

  it("takes a wrapper with more attributes and line breaks in it", () => {
    const heading =
      '<div class="markdown-heading" dir="auto">\n<h2 tabindex="-1" class="heading-element" dir="auto">Children</h2>\n<a id="user-content-children" class="anchor" aria-label="Permalink: Children" href="#children"><span aria-hidden="true" class="octicon octicon-link"></span></a>\n</div>';
    expect(plainHeadings(heading)).toBe('<h2 id="children">Children</h2>');
  });

  it("stops when GitHub writes its headings another way, and does not let the link icons through", () => {
    const iconFirst =
      '<div class="markdown-heading"><a id="user-content-children" class="anchor" href="#children"><span class="octicon octicon-link"></span></a><h2 class="heading-element">Children</h2></div>';
    expect(() => plainHeadings(iconFirst)).toThrow(/headings in a way this script does not know/);
    expect(() => plainHeadings('<h2>Children</h2><a id="user-content-children" class="octicon anchor" href="#children"></a>')).toThrow(/does not know/);
    expect(plainHeadings('<p class="anchors markdown-headings">Words that only look alike.</p>')).toContain("look alike");
  });
});

describe("absoluteLinks", () => {
  it("points a file of the repository at GitHub", () => {
    expect(absoluteLinks('<a href="docs/data-and-privacy.md">x</a>')).toBe(`<a href="https://github.com/${REPO}/blob/main/docs/data-and-privacy.md">x</a>`);
    expect(absoluteLinks('<a href="./SECURITY.md#reporting">x</a>')).toBe(`<a href="https://github.com/${REPO}/blob/main/SECURITY.md#reporting">x</a>`);
    expect(absoluteLinks('<a href="/CHANGELOG.md">x</a>', "someone/fork")).toBe('<a href="https://github.com/someone/fork/blob/main/CHANGELOG.md">x</a>');
  });

  it("keeps links within the page, https links and mailto links", () => {
    for (const href of ["#children", `https://github.com/${REPO}/issues`, "mailto:someone@example.com", ""]) {
      expect(absoluteLinks(`<a href="${href}">x</a>`)).toBe(`<a href="${href}">x</a>`);
    }
  });

  it("refuses a link out of the repository and a link that is not https", () => {
    expect(() => absoluteLinks('<a href="../elsewhere.md">x</a>')).toThrow(/leaves the repository/);
    expect(() => absoluteLinks('<a href="docs/../../x.md">x</a>')).toThrow(/leaves the repository/);
    expect(() => absoluteLinks('<a href="http://example.com/">x</a>')).toThrow(/neither https/);
    expect(() => absoluteLinks('<a href="javascript:alert(1)">x</a>')).toThrow(/neither https/);
    expect(() => absoluteLinks('<a href="//example.com/x">x</a>')).toThrow(/neither https/);
  });
});

describe("privacyPage", () => {
  const shell = "<main>\n    <!-- privacy:start -->\n    <h1>Stand-in</h1>\n    <!-- privacy:end -->\n    <h2>This website</h2>\n</main>";

  it("puts the policy between the two comments and keeps the rest", () => {
    const page = privacyPage(shell, "<h1>Privacy policy</h1>\n<p>Text.</p>\n");
    expect(page).toContain("<!-- privacy:start -->\n<h1>Privacy policy</h1>\n<p>Text.</p>\n    <!-- privacy:end -->");
    expect(page).not.toContain("Stand-in");
    expect(page).toContain("<h2>This website</h2>");
  });

  it("refuses a page without the comments and a policy without a main heading", () => {
    expect(() => privacyPage("<main></main>", "<h1>Privacy policy</h1>")).toThrow(/privacy:start/);
    expect(() => privacyPage(shell, "<p>No heading.</p>")).toThrow(/no main heading/);
  });
});

describe("remoteLoads", () => {
  it("finds what a page would fetch from another site", () => {
    const html = [
      '<link rel="stylesheet" href="https://fonts.example/css">',
      '<script src="//cdn.example/x.js"></script>',
      '<img src="data:image/png;base64,AAAA" alt="">',
      '<img srcset="a.png 1x, https://img.example/b.png 2x" alt="">',
      '<video poster="https://img.example/p.webp"></video>',
    ].join("\n");
    expect(remoteLoads(html)).toEqual([
      "https://fonts.example/css",
      "//cdn.example/x.js",
      "data:image/png;base64,AAAA",
      "https://img.example/b.png",
      "https://img.example/p.webp",
    ]);
  });

  it("allows links, the canonical address, text in scripts and comments", () => {
    const html = [
      `<link rel="canonical" href="${SITE_URL}">`,
      `<a href="https://github.com/${REPO}">GitHub</a>`,
      `<meta property="og:image" content="${SITE_URL}social-preview.png">`,
      '<script type="application/ld+json">{ "image": "https://example.com/a.png", "html": "<img src=\\"https://example.com/b.png\\">" }</script>',
      '<!-- <img src="https://example.com/c.png"> -->',
      '<img src="img/lockup.webp" alt="Tickpane">',
    ].join("\n");
    expect(remoteLoads(html)).toEqual([]);
  });

  it("reads a value written without quotes, or in single quotes", () => {
    const html = "<script src=https://cdn.example/x.js></script><img alt=x src=img/a.png><img alt='a b' src='//img.example/b.png'><a href=privacy.html>P</a>";
    expect(remoteLoads(html)).toEqual(["https://cdn.example/x.js", "//img.example/b.png"]);
    expect(localRefs(html)).toEqual([
      { ref: "img/a.png", file: "img/a.png" },
      { ref: "privacy.html", file: "privacy.html" },
    ]);
    // Text inside a quoted value is not an attribute of its own.
    expect(remoteLoads('<img alt="written as src=https://example.com/a.png" src="img/a.png">')).toEqual([]);
  });
});

describe("localRefs", () => {
  it("lists the site's own files a page names, once each", () => {
    const html =
      '<link rel="stylesheet" href="styles.css"><a href="./">Home</a><a href="privacy.html#this-website">P</a><img src="img/a.png" alt=""><img src="img/a.png" alt=""><a href="#top">Top</a><a href="https://example.com/">E</a>';
    expect(localRefs(html)).toEqual([
      { ref: "styles.css", file: "styles.css" },
      { ref: "./", file: "index.html" },
      { ref: "privacy.html#this-website", file: "privacy.html" },
      { ref: "img/a.png", file: "img/a.png" },
    ]);
  });

  it("reads addresses from the site's top folder, and from a page in a folder", () => {
    expect(localRefs('<link rel="icon" href="/tickpane/img/icon-32.png"><a href="/tickpane/">Home</a>', "404.html")).toEqual([
      { ref: "/tickpane/img/icon-32.png", file: "img/icon-32.png" },
      { ref: "/tickpane/", file: "index.html" },
    ]);
    expect(localRefs('<a href="../privacy.html">P</a><img src="a.png" alt="">', "guide/page.html")).toEqual([
      { ref: "../privacy.html", file: "privacy.html" },
      { ref: "a.png", file: "guide/a.png" },
    ]);
  });

  it("marks an address that leads outside the site", () => {
    expect(localRefs('<a href="/other/x.html">x</a><a href="../x.html">y</a>')).toEqual([
      { ref: "/other/x.html", file: null },
      { ref: "../x.html", file: null },
    ]);
  });
});

describe("renderMarkdown", () => {
  it("posts the text to GitHub's Markdown API and returns the HTML", async () => {
    const { calls, fetchImpl } = fakeFetch(ok("<h1>Hi</h1>"));
    expect(await renderMarkdown("# Hi", { fetchImpl })).toBe("<h1>Hi</h1>");
    expect(calls).toHaveLength(1);
    expect(calls[0].url).toBe("https://api.github.com/markdown");
    expect(calls[0].init.method).toBe("POST");
    expect(JSON.parse(calls[0].init.body)).toEqual({ text: "# Hi", mode: "markdown" });
    expect(calls[0].init.headers.Authorization).toBeUndefined();
  });

  it("sends a token as the Authorization header only, and never in an error", async () => {
    const good = fakeFetch(ok("<p>x</p>"));
    await renderMarkdown("x", { token: TOKEN, fetchImpl: good.fetchImpl });
    expect(good.calls[0].init.headers.Authorization).toBe(`Bearer ${TOKEN}`);
    expect(good.calls[0].url).not.toContain(TOKEN);
    expect(good.calls[0].init.body).not.toContain(TOKEN);

    const refused = fakeFetch({ ok: false, status: 403, text: async () => `no more requests for ${TOKEN}` });
    const answered = await renderMarkdown("x", { token: TOKEN, fetchImpl: refused.fetchImpl }).catch((e) => e);
    expect(answered.message).toMatch(/answered 403/);
    expect(answered.message).not.toContain(TOKEN);

    const down = fakeFetch(new Error(`no connection, with ${TOKEN}`));
    const unreachable = await renderMarkdown("x", { token: TOKEN, fetchImpl: down.fetchImpl, pauseMs: 0 }).catch((e) => e);
    expect(unreachable.message).toMatch(/could not be reached/);
    expect(unreachable.message).not.toContain(TOKEN);
  });

  it("asks once more after a server error or no answer, and takes the second answer", async () => {
    const busy = fakeFetch({ ok: false, status: 502, text: async () => "" }, ok("<p>x</p>"));
    expect(await renderMarkdown("x", { fetchImpl: busy.fetchImpl, pauseMs: 0 })).toBe("<p>x</p>");
    expect(busy.calls).toHaveLength(2);
    expect(busy.calls[1].init.body).toBe(busy.calls[0].init.body);

    const dropped = fakeFetch(new Error("socket hang up"), ok("<p>y</p>"));
    expect(await renderMarkdown("y", { fetchImpl: dropped.fetchImpl, pauseMs: 0 })).toBe("<p>y</p>");
    expect(dropped.calls).toHaveLength(2);

    const cutShort = fakeFetch({ ok: true, status: 200, text: async () => Promise.reject(new Error("aborted")) }, ok("<p>z</p>"));
    expect(await renderMarkdown("z", { fetchImpl: cutShort.fetchImpl, pauseMs: 0 })).toBe("<p>z</p>");
  });

  it("gives up after the second try, and at once after a refusal", async () => {
    const down = fakeFetch({ ok: false, status: 503, text: async () => "" });
    await expect(renderMarkdown("x", { fetchImpl: down.fetchImpl, pauseMs: 0 })).rejects.toThrow(/answered 503/);
    expect(down.calls).toHaveLength(2);

    const gone = fakeFetch(new Error("no connection"));
    await expect(renderMarkdown("x", { fetchImpl: gone.fetchImpl, pauseMs: 0 })).rejects.toThrow(/could not be reached/);
    expect(gone.calls).toHaveLength(2);

    for (const status of [403, 422, 429]) {
      const refused = fakeFetch({ ok: false, status, text: async () => "" });
      await expect(renderMarkdown("x", { fetchImpl: refused.fetchImpl, pauseMs: 0 })).rejects.toThrow(new RegExp(`answered ${status}`));
      expect(refused.calls, String(status)).toHaveLength(1);
    }
  });

  it("gives every request a time limit, and gives up one that hangs", async () => {
    const { calls, fetchImpl } = fakeFetch(ok("<p>x</p>"));
    await renderMarkdown("x", { fetchImpl });
    expect(calls[0].init.signal).toBeInstanceOf(AbortSignal);

    let asked = 0;
    const hanging = (_url, init) => {
      asked++;
      return new Promise((_resolve, reject) => init.signal.addEventListener("abort", () => reject(init.signal.reason)));
    };
    await expect(renderMarkdown("x", { fetchImpl: hanging, timeoutMs: 20, pauseMs: 0 })).rejects.toThrow(/could not be reached/);
    expect(asked).toBe(2);
  });
});

describe("check", () => {
  it("finds a missing file, a name in the wrong case, a load from elsewhere and a stray sitemap entry", () => {
    const folder = path.join(temp, "broken");
    mkdirSync(path.join(folder, "img"), { recursive: true });
    writeFileSync(path.join(folder, "img", "a.png"), "");
    writeFileSync(
      path.join(folder, "index.html"),
      '<img src="img/A.png" alt=""><img src="img/gone.png" alt=""><script src="https://cdn.example/x.js"></script><a href="/elsewhere/">x</a>',
    );
    writeFileSync(
      path.join(folder, "sitemap.xml"),
      `<urlset><url><loc>${SITE_URL}</loc></url><url><loc>${SITE_URL}gone.html</loc></url><url><loc>https://example.com/</loc></url></urlset>`,
    );
    expect(check(folder)).toEqual([
      "index.html loads https://cdn.example/x.js, which is not part of the site",
      "index.html names img/A.png, which is not in the site",
      "index.html names img/gone.png, which is not in the site",
      "index.html names /elsewhere/, which is outside the site",
      `sitemap.xml lists ${SITE_URL}gone.html, which is not a page of the site`,
      "sitemap.xml lists https://example.com/, which is not a page of the site",
    ]);
  });
});

describe("build", () => {
  const out = path.join(temp, "site");

  it("builds offline: the pages, the shared pictures, the marker, and a clean check", async () => {
    const lines = [];
    const done = await build({ root, out, offline: true, log: (line) => lines.push(line) });
    for (const file of ["index.html", "privacy.html", "404.html", "sitemap.xml", "styles.css", "site.js", MARKER, ...SHARED.map(([, to]) => to)]) {
      expect(existsSync(path.join(out, file)), file).toBe(true);
    }
    expect(done.files).toBeGreaterThan(10);
    expect(done.bytes).toBeGreaterThan(0);
    expect(lines).toEqual(["privacy.html keeps its stand-in text (--offline)"]);
    expect(check(out)).toEqual([]);
    expect(readFileSync(path.join(out, "privacy.html"), "utf8")).toBe(readFileSync(path.join(root, "site", "privacy.html"), "utf8"));
  });

  it("puts the rendered policy into privacy.html, with links to GitHub", async () => {
    const { calls, fetchImpl } = fakeFetch(ok(RENDERED));
    await build({ root, out, token: TOKEN, fetchImpl });
    expect(JSON.parse(calls[0].init.body).text).toBe(readFileSync(path.join(root, "PRIVACY.md"), "utf8"));
    const page = readFileSync(path.join(out, "privacy.html"), "utf8");
    expect(page).toContain('<h1 id="privacy-policy">Privacy policy</h1>');
    expect(page).toContain(`href="https://github.com/${REPO}/blob/main/docs/data-and-privacy.md"`);
    expect(page).toContain('<h2 id="this-website">This website</h2>');
    expect(page.match(/<h1[\s>]/g)).toHaveLength(1);
    expect(page).not.toContain(TOKEN);
    expect(check(out)).toEqual([]);
  });

  it("empties a folder it made, and refuses one with other files in it", async () => {
    writeFileSync(path.join(out, "stale.html"), "old");
    await build({ root, out, offline: true });
    expect(existsSync(path.join(out, "stale.html"))).toBe(false);

    const theirs = path.join(temp, "theirs");
    mkdirSync(theirs);
    writeFileSync(path.join(theirs, "notes.txt"), "keep me");
    await expect(build({ root, out: theirs, offline: true })).rejects.toThrow(/did not put there/);
    expect(readdirSync(theirs)).toEqual(["notes.txt"]);
  });

  it("refuses site/ itself, a folder inside it, the repository's folder and a folder that holds it", async () => {
    const repo = fakeRepo("guarded");
    for (const bad of [path.join(repo, "site"), path.join(repo, "site", "out"), repo, path.dirname(repo)]) {
      await expect(build({ root: repo, out: bad, offline: true })).rejects.toThrow(/out folder cannot be/);
    }
    expect(readdirSync(path.join(repo, "site")).sort()).toEqual(["index.html", "privacy.html"]);
    expect(existsSync(path.join(repo, MARKER))).toBe(false);
  });

  it("says so when the policy cannot be rendered, and when the built site has a problem", async () => {
    const refused = fakeFetch({ ok: false, status: 403, text: async () => "" });
    await expect(build({ root, out, fetchImpl: refused.fetchImpl })).rejects.toThrow(/answered 403/);

    const changed = fakeFetch(ok('<div class="markdown-heading"><a class="anchor" href="#privacy-policy"></a><h1>Privacy policy</h1></div>'));
    await expect(build({ root, out, fetchImpl: changed.fetchImpl })).rejects.toThrow(/headings in a way this script does not know/);

    const repo = fakeRepo("broken-link");
    writeFileSync(path.join(repo, "site", "index.html"), '<img src="img/gone.png" alt="">');
    await expect(build({ root: repo, out: path.join(temp, "broken-out"), offline: true })).rejects.toThrow(
      /a problem:\n {2}index\.html names img\/gone\.png, which is not in the site/,
    );
  });
});

describe("the site's pages", () => {
  const read = (name) => readFileSync(path.join(root, "site", name), "utf8");
  // Google Search Console's proof of ownership is one line of text, not a page.
  const googleFile = "google68e72db702d9c034.html";
  const pages = readdirSync(path.join(root, "site")).filter((name) => name.endsWith(".html") && name !== googleFile);
  const meta = (html, name) => html.match(new RegExp(`<meta (?:name|property)="${name}" content="([^"]*)"`))?.[1];
  const indexable = pages.filter((name) => meta(read(name), "robots") !== "noindex");
  const address = (name) => (name === "index.html" ? SITE_URL : SITE_URL + name);
  const shared = SHARED.map(([, to]) => SITE_URL + to);

  it("lets search engines list the home page and the policy, and not the page for a wrong address", () => {
    expect(indexable).toContain("index.html");
    expect(indexable).toContain("privacy.html");
    expect(indexable).not.toContain("404.html");
  });

  it("gives every page a language, a viewport, one main heading and a policy against outside content", () => {
    for (const name of pages) {
      const html = read(name);
      expect(html, name).toContain('<html lang="en">');
      expect(html, name).toContain('<meta name="viewport" content="width=device-width, initial-scale=1">');
      expect(html, name).toMatch(/<meta http-equiv="Content-Security-Policy" content="default-src 'none';[^"]*base-uri 'none'; form-action 'none'">/);
      expect(html.match(/<h1[\s>]/g), name).toHaveLength(1);
    }
  });

  it("fits a search result: a title of up to 60 characters and a description of 50 to 160", () => {
    for (const name of indexable) {
      const html = read(name);
      const title = html.match(/<title>([^<]*)<\/title>/)?.[1] ?? "";
      const description = meta(html, "description") ?? "";
      expect(title, name).toContain("Tickpane");
      expect(title.length, `${name}: title`).toBeLessThanOrEqual(60);
      expect(description.length, `${name}: description`).toBeGreaterThanOrEqual(50);
      expect(description.length, `${name}: description`).toBeLessThanOrEqual(160);
    }
  });

  it("names its own address: the canonical link, og:url and the sitemap agree", () => {
    for (const name of indexable) {
      const html = read(name);
      expect(html.match(/<link rel="canonical" href="([^"]*)">/)?.[1], name).toBe(address(name));
      expect(meta(html, "og:url"), name).toBe(address(name));
    }
    const listed = [...read("sitemap.xml").matchAll(/<loc>([^<]*)<\/loc>/g)].map((loc) => loc[1]);
    expect(listed.sort()).toEqual(indexable.map(address).sort());
    expect(read("404.html")).not.toContain('rel="canonical"');
  });

  it("keeps both proofs Google Search Console looks for, which must stay on the site", () => {
    expect(read(googleFile)).toBe(`google-site-verification: ${googleFile}`);
    expect(meta(read("index.html"), "google-site-verification")).toMatch(/^[\w-]{43}$/);
  });

  it("is shared with a picture that the build puts on the site", () => {
    for (const name of indexable) {
      const html = read(name);
      expect(shared, name).toContain(meta(html, "og:image"));
      expect(meta(html, "twitter:card"), name).toBe("summary_large_image");
    }
    expect(shared).toContain(meta(read("index.html"), "twitter:image"));
  });

  it("describes the app to search engines without inventing a rating", () => {
    const app = JSON.parse(read("index.html").match(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/)?.[1]);
    expect(app["@context"]).toBe("https://schema.org");
    expect(app["@type"]).toBe("SoftwareApplication");
    expect(app.name).toBe("Tickpane");
    expect(app.url).toBe(SITE_URL);
    expect(app.operatingSystem).toBe("Windows 11");
    expect(app.applicationCategory).toBe("DesktopEnhancementApplication");
    expect(app.downloadUrl).toBe(`https://github.com/${REPO}/releases/latest`);
    expect(app.offers).toEqual({ "@type": "Offer", price: "0", priceCurrency: "USD" });
    expect(shared).toContain(app.image);
    expect(app.screenshot).toBe(app.image);
    expect(app).not.toHaveProperty("aggregateRating");
    expect(app).not.toHaveProperty("review");
  });

  it("gives every picture a text and every clip a name", () => {
    for (const name of pages) {
      const html = read(name);
      for (const [img] of html.matchAll(/<img\b[^>]*>/g)) expect(img, name).toMatch(/\balt="[^"]+"/);
      for (const [video] of html.matchAll(/<video\b[^>]*>/g)) expect(video, name).toMatch(/\baria-label="[^"]{20,}"/);
    }
  });

  it("uses nothing over plain http, and no inline styles, scripts or handlers", () => {
    for (const name of readdirSync(path.join(root, "site")).filter((file) => /\.(?:html|css|js|xml)$/.test(file))) {
      // The sitemap format's own name is an http address; it is a name, not a request.
      expect(read(name).replace("http://www.sitemaps.org/schemas/sitemap/0.9", ""), name).not.toContain("http://");
    }
    for (const name of pages) {
      const html = read(name);
      expect(html, name).not.toMatch(/<style\b|\sstyle="|\son[a-z]+="/);
      for (const [script] of html.matchAll(/<script\b[^>]*>/g)) expect(script, name).toMatch(/\bsrc="[^"]+"|type="application\/ld\+json"/);
      expect(remoteLoads(html), name).toEqual([]);
    }
  });

  it("keeps the line that Tickpane is not affiliated with Doist", () => {
    for (const name of indexable) {
      expect(read(name).replace(/\s+/g, " "), name).toContain("not affiliated with, endorsed by, or sponsored by Doist, the makers of Todoist");
    }
  });

  it("downloads from this repository's releases", () => {
    expect(read("index.html")).toContain(`id="download" href="https://github.com/${REPO}/releases/latest"`);
    expect(read("site.js")).toContain(`var REPO = "${REPO}";`);
  });

  it("links only to files and headings of the repository that exist", () => {
    for (const name of pages) {
      for (const [, rest] of read(name).matchAll(new RegExp(`href="https://github\\.com/${REPO}([^"]*)"`, "g"))) {
        const blob = rest.match(/^\/blob\/main\/([^#]+)(?:#(.*))?$/);
        if (blob) {
          expect(existsSync(path.join(root, blob[1])), `${name}: ${rest}`).toBe(true);
          if (blob[2] !== undefined) expect(slugs(blob[1]), `${name}: ${rest}`).toContain(blob[2]);
        } else if (rest.startsWith("#")) {
          expect(slugs("README.md"), `${name}: ${rest}`).toContain(rest.slice(1));
        } else {
          expect(["", "/releases/latest", "/issues"], `${name}: ${rest}`).toContain(rest);
        }
      }
    }
  });
});

describe("the workflow that publishes the site", () => {
  const workflow = readFileSync(path.join(root, ".github", "workflows", "pages.yml"), "utf8");

  it("builds again when a page, the policy, a shared picture or the build script changes", () => {
    for (const watched of ["site/**", "PRIVACY.md", "tools/build-site.mjs", ".github/workflows/pages.yml", ...SHARED.map(([from]) => from)]) {
      expect(workflow, watched).toContain(`- "${watched}"`);
    }
  });

  it("starts with no permissions, pins every action to a commit, and builds with the policy", () => {
    expect(workflow).toMatch(/^permissions: \{\}\r?$/m);
    const pins = [...workflow.matchAll(/uses: \S+@(\S+)/g)].map((use) => use[1]);
    expect(pins.length).toBeGreaterThanOrEqual(4);
    for (const pin of pins) expect(pin).toMatch(/^[0-9a-f]{40}$/);
    expect(workflow).toContain("run: node tools/build-site.mjs --out _site");
    expect(workflow).not.toContain("--offline");
  });

  it("publishes only what passed the site's tests: test, then build, then publish", () => {
    // The jobs by name, without the lines that are only a comment.
    const jobs = Object.fromEntries(
      workflow
        .slice(workflow.search(/^jobs:\r?$/m))
        .replace(/^\s*#.*\r?\n/gm, "")
        .split(/\r?\n(?= {2}[a-z]+:\r?\n)/)
        .slice(1)
        .map((job) => [job.match(/^ {2}([a-z]+):/)[1], job]),
    );
    expect(Object.keys(jobs)).toEqual(["test", "build", "publish"]);
    expect(jobs.test).toContain("run: npm ci");
    expect(jobs.test).toContain("run: npx vitest run tools/build-site.test.mjs");
    expect(jobs.test).not.toMatch(/^ {4}needs:/m);
    expect(jobs.build).toMatch(/^ {4}needs: test\r?$/m);
    expect(jobs.publish).toMatch(/^ {4}needs: build\r?$/m);
    // Only the build job makes the pages, and it uses no npm package.
    expect(jobs.build).not.toMatch(/\bnpm\b|\bnpx\b/);
    expect(jobs.publish).not.toMatch(/\bnpm\b|\bnpx\b|actions\/checkout/);
    // Only the publish job may write anything.
    expect(jobs.test).not.toMatch(/: write/);
    expect(jobs.build).not.toMatch(/: write/);
  });
});
