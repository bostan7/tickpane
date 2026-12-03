#!/usr/bin/env node
// Verifies a Tauri updater signature the way the updater does (minisign-verify):
//
//   node tools/verify-update-sig.mjs <file> <file.sig>
//        [--pubkey <base64> | --config <tauri.conf.json>] [--version <v>]
//
// The public key is base64 of a minisign public key file ("untrusted comment:"
// line, then base64 of "Ed" + 8-byte key id + 32-byte Ed25519 key), as in
// tauri.conf.json plugins.updater.pubkey (the default is that file). The .sig
// is base64 of a minisign signature file: an untrusted comment, base64 of the
// algorithm ("Ed" signs the file itself, "ED" its BLAKE2b-512 hash) + key id +
// 64-byte signature, a "trusted comment:" line, and base64 of the 64-byte
// global signature over the signature bytes followed by the trusted comment.
//
// Prints the trusted comment's version: field; with --version, also requires it
// to match (what requireSignedVersion checks). Only Node's own crypto is used.
// Exit code 0 when the signature is good, 1 when it is not, 2 on a usage error.

import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

// DER prefix of an SPKI structure holding a raw 32-byte Ed25519 key.
const ED25519_SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");

class SigError extends Error {}

function strictBase64(text, what) {
  const s = String(text).replace(/\s+/g, "");
  if (s === "" || s.length % 4 !== 0 || !/^[A-Za-z0-9+/]+={0,2}$/.test(s)) throw new SigError(`${what} is not base64`);
  return Buffer.from(s, "base64");
}

function lines(text) {
  return text.split(/\r?\n/).filter((l) => l !== "");
}

/** Parses a Tauri pubkey (base64 of a minisign public key file). */
export function parsePublicKey(base64) {
  const text = strictBase64(base64, "the public key").toString("utf8");
  const ls = lines(text);
  if (ls.length < 2 || !ls[0].startsWith("untrusted comment:")) throw new SigError("the public key is not a minisign public key");
  const raw = strictBase64(ls[1], "the public key line");
  if (raw.length !== 42) throw new SigError("the public key line is not 42 bytes");
  if (raw.subarray(0, 2).toString("latin1") !== "Ed") throw new SigError('the public key is not an Ed25519 minisign key ("Ed")');
  return { keyId: raw.subarray(2, 10), key: raw.subarray(10, 42) };
}

/** Parses a Tauri .sig (base64 of a minisign signature file). */
export function parseSignature(base64) {
  const text = strictBase64(base64, "the signature").toString("utf8");
  const ls = lines(text);
  if (ls.length < 4 || !ls[0].startsWith("untrusted comment:")) throw new SigError("the signature is not a minisign signature");
  const raw = strictBase64(ls[1], "the signature line");
  if (raw.length !== 74) throw new SigError("the signature line is not 74 bytes");
  const algorithm = raw.subarray(0, 2).toString("latin1");
  if (algorithm !== "Ed" && algorithm !== "ED") throw new SigError(`unknown signature algorithm "${algorithm}"`);
  const prefix = "trusted comment: ";
  if (!ls[2].startsWith(prefix)) throw new SigError('the signature has no "trusted comment:" line');
  const globalSig = strictBase64(ls[3], "the global signature");
  if (globalSig.length !== 64) throw new SigError("the global signature is not 64 bytes");
  return {
    algorithm,
    keyId: raw.subarray(2, 10),
    signature: raw.subarray(10, 74),
    trustedComment: ls[2].slice(prefix.length),
    globalSig,
  };
}

/** The fields of a trusted comment ("timestamp:1\tfile:x\tversion:1.0.0"). */
export function trustedFields(comment) {
  const fields = {};
  for (const part of comment.split("\t")) {
    const i = part.indexOf(":");
    if (i > 0) fields[part.slice(0, i)] = part.slice(i + 1);
  }
  return fields;
}

function ed25519Key(raw) {
  return createPublicKey({ key: Buffer.concat([ED25519_SPKI_PREFIX, raw]), format: "der", type: "spki" });
}

function keyIdHex(id) {
  return Buffer.from(id).reverse().toString("hex").toUpperCase();
}

/**
 * Verifies `data` (a Buffer) against a .sig text and a pubkey text (both base64).
 * Returns { keyId, trustedComment, fields, algorithm }; throws on any failure.
 */
export function verifyUpdateSignature(data, sigBase64, pubkeyBase64, { version } = {}) {
  const pk = parsePublicKey(pubkeyBase64);
  const sig = parseSignature(sigBase64);
  if (!pk.keyId.equals(sig.keyId)) {
    throw new SigError(`the signature was made with key ${keyIdHex(sig.keyId)}, not with the configured key ${keyIdHex(pk.keyId)}`);
  }
  const key = ed25519Key(pk.key);
  const message = sig.algorithm === "ED" ? createHash("blake2b512").update(data).digest() : data;
  if (!verify(null, message, key, sig.signature)) throw new SigError("the signature does not match the file");
  const global = Buffer.concat([sig.signature, Buffer.from(sig.trustedComment, "utf8")]);
  if (!verify(null, global, key, sig.globalSig)) throw new SigError("the trusted comment has been changed (global signature does not match)");
  const fields = trustedFields(sig.trustedComment);
  if (version !== undefined && fields.version !== version) {
    throw new SigError(
      fields.version === undefined
        ? `the signature is not bound to a version (no version: field), expected ${version}`
        : `the signature is for version ${fields.version}, expected ${version}`,
    );
  }
  return { keyId: keyIdHex(pk.keyId), trustedComment: sig.trustedComment, fields, algorithm: sig.algorithm };
}

export function parseArgs(argv) {
  const opts = { positional: [] };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--pubkey" || a === "--config" || a === "--version") {
      const v = argv[++i];
      if (v === undefined) return { error: `${a} needs a value` };
      opts[a.slice(2)] = v;
    } else if (a.startsWith("--")) {
      return { error: `unknown option ${a}` };
    } else {
      opts.positional.push(a);
    }
  }
  if (opts.positional.length !== 2) return { error: "give the file and its .sig" };
  if (opts.pubkey !== undefined && opts.config !== undefined) return { error: "give --pubkey or --config, not both" };
  return opts;
}

function main(argv) {
  const opts = parseArgs(argv);
  if (opts.error) {
    console.error(`verify-update-sig: ${opts.error}`);
    console.error("usage: node tools/verify-update-sig.mjs <file> <file.sig> [--pubkey <base64> | --config <tauri.conf.json>] [--version <v>]");
    return 2;
  }
  const [file, sigFile] = opts.positional;
  let pubkey = opts.pubkey;
  try {
    if (pubkey === undefined) {
      const config = opts.config ?? path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "src-tauri", "tauri.conf.json");
      pubkey = JSON.parse(readFileSync(config, "utf8")).plugins?.updater?.pubkey;
      if (!pubkey) throw new SigError(`no plugins.updater.pubkey in ${path.basename(config)}`);
    }
    const data = readFileSync(file);
    const sigText = readFileSync(sigFile, "utf8");
    const result = verifyUpdateSignature(data, sigText, pubkey, { version: opts.version });
    console.log(
      `verify-update-sig: ${path.basename(file)}: signature OK (key ${result.keyId}, ${result.algorithm === "ED" ? "prehashed" : "plain"}), ` +
        `version in the trusted comment: ${result.fields.version ?? "(none)"}`,
    );
    return 0;
  } catch (e) {
    if (e instanceof SigError) {
      console.error(`verify-update-sig: ${path.basename(file)}: REJECTED: ${e.message}`);
      return 1;
    }
    console.error(`verify-update-sig: ${e.code === "ENOENT" ? `cannot read ${path.basename(e.path ?? "")}` : e.message}`);
    return 2;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main(process.argv.slice(2));
}
