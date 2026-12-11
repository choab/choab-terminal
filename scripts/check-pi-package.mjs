#!/usr/bin/env node
// Validates the Pi package manifest that this repository also ships:
// the app version, the declared resource paths, and the skill frontmatter.
// Run by CI on every push and before a release.
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const problems = [];
const fail = (msg) => problems.push(msg);

const pkg = JSON.parse(readFileSync(join(root, "package.json"), "utf8"));

// 1. The package must advertise itself in the gallery and stay installable.
if (!Array.isArray(pkg.keywords) || !pkg.keywords.includes("pi-package")) {
  fail('package.json keywords must include "pi-package"');
}
if (!pkg.version) fail("package.json needs a version");
if (!pkg.license) fail("package.json needs a license");

// 2. Version must match the binary, so `pi install ...@vX` and the app agree.
const configRs = readFileSync(join(root, "crates/core/src/config.rs"), "utf8");
const appVersion = configRs.match(/pub const VERSION: &str = "([^"]+)";/)?.[1];
if (appVersion && pkg.version !== appVersion) {
  fail(`package.json version ${pkg.version} != app VERSION ${appVersion}`);
}

// 3. Host-provided modules belong in peerDependencies, never dependencies.
const host = ["@earendil-works/pi-coding-agent", "@earendil-works/pi-ai", "typebox"];
for (const name of host) {
  if (pkg.dependencies?.[name]) fail(`${name} must be a peerDependency, not a dependency`);
}
for (const name of host) {
  if (pkg.peerDependencies?.[name] && pkg.peerDependencies[name] !== "*") {
    fail(`${name} peer range should be "*", got ${pkg.peerDependencies[name]}`);
  }
}

// 4. Declared extension and skill roots must exist and be non-empty.
const globToDir = (p) => p.replace(/^\.\//, "").replace(/\/\*.*$/, "").replace(/\/$/, "");
const extensions = (pkg.pi?.extensions ?? []).map(globToDir);
const skills = (pkg.pi?.skills ?? []).map(globToDir);
if (extensions.length === 0) fail("pi.extensions is empty");
if (skills.length === 0) fail("pi.skills is empty");

for (const dir of extensions) {
  const abs = join(root, dir);
  if (!existsSync(abs)) {
    fail(`pi.extensions path missing: ${dir}`);
    continue;
  }
  const files = statSync(abs).isDirectory() ? readdirSync(abs) : [dir];
  if (!files.some((f) => f.endsWith(".ts") || f.endsWith(".js"))) {
    fail(`pi.extensions path has no extension module: ${dir}`);
  }
}

for (const dir of skills) {
  const abs = join(root, dir);
  if (!existsSync(abs)) {
    fail(`pi.skills path missing: ${dir}`);
    continue;
  }
  const entries = statSync(abs).isDirectory() ? readdirSync(abs) : [];
  for (const entry of entries) {
    const skillFile = join(abs, entry, "SKILL.md");
    if (!existsSync(skillFile)) continue; // only directories containing SKILL.md are skills
    const text = readFileSync(skillFile, "utf8");
    const front = text.match(/^---\n([\s\S]*?)\n---/);
    if (!front) {
      fail(`${entry}/SKILL.md has no frontmatter`);
      continue;
    }
    for (const field of ["name", "description"]) {
      if (!new RegExp(`^${field}:`, "m").test(front[1])) {
        fail(`${entry}/SKILL.md frontmatter is missing ${field}`);
      }
    }
    if (text.includes("/home/") || text.includes("/mnt/")) {
      fail(`${entry}/SKILL.md leaks an absolute path from a developer machine`);
    }
  }
}

// 5. Nothing machine-specific may ship inside the extension either.
for (const dir of extensions) {
  const abs = join(root, dir);
  if (!existsSync(abs) || !statSync(abs).isDirectory()) continue;
  for (const file of readdirSync(abs)) {
    if (!file.endsWith(".ts")) continue;
    const text = readFileSync(join(abs, file), "utf8");
    for (const marker of ["/home/", "/mnt/DATA/", "@gmail.com"]) {
      if (text.includes(marker)) fail(`${dir}/${file} contains ${marker}`);
    }
  }
}

if (problems.length) {
  console.error("Pi package check failed:");
  for (const p of problems) console.error("  -", p);
  process.exit(1);
}
console.log(`Pi package ok: ${pkg.name}@${pkg.version} (${extensions.length} extension root, ${skills.length} skill root)`);
