import { describe, expect, it } from "vitest";
import { createHash, generateKeyPairSync, randomBytes, sign } from "node:crypto";
import { parseArgs, parseSignature, trustedFields, verifyUpdateSignature } from "./verify-update-sig.mjs";

// Minisign structures built here with Node's crypto, the way `tauri signer`
// writes them: the pubkey and the .sig are base64 of the minisign files.
function makeKey(keyId = randomBytes(8)) {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(12);
  const line = Buffer.concat([Buffer.from("Ed"), keyId, raw]).toString("base64");
  const text = `untrusted comment: minisign public key: ${Buffer.from(keyId).reverse().toString("hex").toUpperCase()}\n${line}\n`;
  return { pubkey: Buffer.from(text).toString("base64"), privateKey, keyId };
}

function makeSig(key, data, { algorithm = "ED", trusted = "timestamp:1764064800\tfile:Tickpane_1.0.0_x64-setup.exe\tversion:1.0.0" } = {}) {
  const message = algorithm === "ED" ? createHash("blake2b512").update(data).digest() : data;
  const signature = sign(null, message, key.privateKey);
  const global = sign(null, Buffer.concat([signature, Buffer.from(trusted)]), key.privateKey);
  const text =
    "untrusted comment: signature from tauri secret key\n" +
    `${Buffer.concat([Buffer.from(algorithm), key.keyId, signature]).toString("base64")}\n` +
    `trusted comment: ${trusted}\n${global.toString("base64")}\n`;
  return Buffer.from(text).toString("base64");
}

/** Rewrites one line of the minisign text inside a base64 .sig. */
function editSig(sig, lineIndex, change) {
  const lines = Buffer.from(sig, "base64").toString("utf8").split("\n");
  lines[lineIndex] = change(lines[lineIndex]);
  return Buffer.from(lines.join("\n")).toString("base64");
}

const data = Buffer.from("MZ pretend this is a setup program " + "x".repeat(1000));

describe("verifyUpdateSignature", () => {
  const key = makeKey();

  it("accepts a good prehashed (ED) signature and reports its version", () => {
    const result = verifyUpdateSignature(data, makeSig(key, data), key.pubkey, { version: "1.0.0" });
    expect(result.algorithm).toBe("ED");
    expect(result.fields.version).toBe("1.0.0");
    expect(result.keyId).toBe(Buffer.from(key.keyId).reverse().toString("hex").toUpperCase());
  });

  it("accepts a good plain (Ed) signature", () => {
    const result = verifyUpdateSignature(data, makeSig(key, data, { algorithm: "Ed" }), key.pubkey);
    expect(result.algorithm).toBe("Ed");
  });

  it("accepts a .sig with Windows line endings and a trailing newline", () => {
    const crlf = Buffer.from(Buffer.from(makeSig(key, data), "base64").toString("utf8").replace(/\n/g, "\r\n")).toString("base64");
    expect(() => verifyUpdateSignature(data, crlf + "\n", key.pubkey)).not.toThrow();
  });

  it("rejects tampered data", () => {
    const sig = makeSig(key, data);
    const tampered = Buffer.from(data);
    tampered[100] ^= 1;
    expect(() => verifyUpdateSignature(tampered, sig, key.pubkey)).toThrow(/does not match the file/);
  });

  it("rejects a tampered trusted comment", () => {
    const sig = editSig(makeSig(key, data), 2, (l) => l.replace("version:1.0.0", "version:9.9.9"));
    expect(() => verifyUpdateSignature(data, sig, key.pubkey)).toThrow(/trusted comment has been changed/);
  });

  it("rejects a signature made with another key", () => {
    const other = makeKey();
    expect(() => verifyUpdateSignature(data, makeSig(other, data), key.pubkey)).toThrow(/not with the configured key/);
  });

  it("rejects another key that claims the same key id", () => {
    const impostor = makeKey(key.keyId);
    expect(() => verifyUpdateSignature(data, makeSig(impostor, data), key.pubkey)).toThrow(/does not match the file/);
  });

  it("rejects a signature for another version", () => {
    const sig = makeSig(key, data, { trusted: "timestamp:1\tfile:Tickpane_0.19.0_x64-setup.exe\tversion:0.19.0" });
    expect(() => verifyUpdateSignature(data, sig, key.pubkey, { version: "1.0.0" })).toThrow(/for version 0\.19\.0, expected 1\.0\.0/);
  });

  it("rejects a signature without a version when one is required", () => {
    const sig = makeSig(key, data, { trusted: "timestamp:1\tfile:x.exe" });
    expect(() => verifyUpdateSignature(data, sig, key.pubkey)).not.toThrow();
    expect(() => verifyUpdateSignature(data, sig, key.pubkey, { version: "1.0.0" })).toThrow(/not bound to a version/);
  });

  it("rejects input that is not minisign", () => {
    expect(() => verifyUpdateSignature(data, "not base64!", key.pubkey)).toThrow(/not base64/);
    expect(() => verifyUpdateSignature(data, Buffer.from("hello").toString("base64"), key.pubkey)).toThrow(/not a minisign signature/);
    expect(() => verifyUpdateSignature(data, makeSig(key, data), Buffer.from("x\ny").toString("base64"))).toThrow(/not a minisign public key/);
    const badAlg = editSig(makeSig(key, data), 1, (l) => {
      const raw = Buffer.from(l, "base64");
      raw.write("XX", 0, "latin1");
      return raw.toString("base64");
    });
    expect(() => parseSignature(badAlg)).toThrow(/unknown signature algorithm/);
  });
});

describe("trustedFields", () => {
  it("splits tab-separated key:value pairs", () => {
    expect(trustedFields("timestamp:1\tfile:a:b.exe\tversion:1.0.0")).toEqual({ timestamp: "1", file: "a:b.exe", version: "1.0.0" });
  });
});

describe("parseArgs", () => {
  it("needs the file and its .sig, and one key source", () => {
    expect(parseArgs(["a.exe", "a.exe.sig", "--version", "1.0.0"])).toMatchObject({ positional: ["a.exe", "a.exe.sig"], version: "1.0.0" });
    expect(parseArgs(["a.exe"]).error).toBeDefined();
    expect(parseArgs(["a", "b", "--pubkey", "x", "--config", "y"]).error).toMatch(/not both/);
  });
});
