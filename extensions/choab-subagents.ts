/**
 * Choab Terminal control for Pi — tab-contained Brain + Sub-Agents orchestration.
 *
 * How Choab Terminal actually works (matches crates/choab-terminal/src/*.rs)
 * --------------------------------------------------------------------------
 * - Single instance, GApplication/D-Bus handoff with `SEND_ENVIRONMENT`: running
 *   `choab-terminal <subcommand>` targets the running window, forwarding stdout,
 *   stderr (`printerr_literal`), exit code, cwd, and `CHOAB_PANE_ID` / `CHOAB_TAB_ID`.
 * - Every tab is self-contained (its own mother tab). Panes inherit
 *   `CHOAB_PANE_ID` and `CHOAB_TAB_ID`; spawned sub-agents also inherit
 *   `CHOAB_CREATOR_PANE` and `CHOAB_BRAIN_PANE` pinned to the creator Brain.
 * - Live metadata lives in `$XDG_RUNTIME_DIR/choab-terminal/panes.json`
 *   (`id`, `alias`, `spawnId`, `layoutId`, `tabId`, `tabIndex`, `role`,
 *   `brainPaneId`, `creatorPaneId`, `cwd`, `busy`, `process`, `cmdline`, `model`, `status`).
 * - Per-pane scrollback mirrors live at `$XDG_RUNTIME_DIR/choab-terminal/<id>.txt`
 *   (and captions at `title-<id>`). Mirrors refresh on redraw.
 * - Model catalog & Price-vs-Efficacy scoring come from `choab-terminal models --json`
 *   (backed by `~/.pi/agent/` + `~/.config/choab-terminal/config.json`).
 *
 * Team mode (sleep & wake)
 * ------------------------
 * - `choab_agent` launches/reuses Pi in a mother-tab pane with creator-brain env
 *   vars pinned, verifies Pi is running, and auto-arms the Brain's inbox watcher.
 * - `choab_inbox` (`action="sleep"` / `"watch"`) watches
 *   `$XDG_RUNTIME_DIR/choab-terminal/team/reports/` via `fs.watch` + fallback
 *   timer. `action="sleep"` returns `terminate: true` when no reports are waiting
 *   so the Brain genuinely sleeps (0 tokens, 0 polling) and wakes automatically via
 *   `pi.sendUserMessage()` the moment a sub-agent calls `choab_report`.
 * - `choab_report` atomically writes a `0444` JSON report to `team/reports/`,
 *   updates the pane caption, and wakes the creator brain (via live watcher when
 *   armed, or PTY notice fallback when no watcher PID is active).
 *
 * Disable by deleting this file (or set CHOAB_DISABLED=1).
 */

import { type AgentToolResult, type ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";
import { execFile, execFileSync } from "node:child_process";
import { promisify } from "node:util";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  renameSync,
  statSync,
  unlinkSync,
  watch,
  writeFileSync,
  type FSWatcher,
} from "node:fs";
import { basename, dirname, join } from "node:path";
import { homedir } from "node:os";

const execFileAsync = promisify(execFile);

const DEV_TREES = [
  ...(process.env.CHOAB_TREE ? [process.env.CHOAB_TREE] : []),
  join(homedir(), "src/choab-terminal"),
  join(homedir(), "code/choab-terminal"),
  join(homedir(), "workspace/choab-terminal"),
  join(process.cwd(), "..", "choab-terminal"),
];

const DEFAULT_TIMEOUT = 15_000;

/** The built-in model presets; Auto-Mode and Pi catalog discovery extend this dynamically. */
const AGENT_MODELS: Record<string, { id: string; label: string }> = {
  deepseek: { id: "commandcode/deepseek/deepseek-v4.1-flash", label: "DeepSeek V4.1 Flash" },
  muse: { id: "commandcode/meta/muse-ember", label: "Muse Ember" },
  glm: { id: "commandcode/z-ai/glm-5.3-flash", label: "GLM-5.3 Flash" },
  argon: { id: "antigravity/gemini-4-argon", label: "Gemini 4 Argon" },
};

const MODEL_ALIASES: Record<string, keyof typeof AGENT_MODELS> = {
  deepseek: "deepseek",
  "deepseek-v4.1-flash": "deepseek",
  "deepseek-flash": "deepseek",
  muse: "muse",
  ember: "muse",
  "muse-ember": "muse",
  "meta/muse-ember": "muse",
  glm: "glm",
  "glm-5.3-flash": "glm",
  "glm 5.3 flash": "glm",
  "z-ai/glm-5.3-flash": "glm",
  "commandcode/z-ai/glm-5.3-flash": "glm",
  argon: "argon",
  "gemini-4-argon": "argon",
  "antigravity/gemini-4-argon": "argon",
};

type ResolvedAgentModel = {
  key: string;
  id: string;
  label: string;
  category: string;
  reason: string;
};

async function resolveAgentModelDynamic(
  input: string | undefined,
  taskHint: string,
  paneId: string,
): Promise<ResolvedAgentModel> {
  const requested = (input || "auto").trim() || "auto";
  // Delegate to `choab-terminal model resolve` so ~/.config/choab-terminal/config.json
  // and ~/.pi/agent/ model discovery + custom rules + pane memory are 100% unified.
  const r = await choab([
    "model",
    "resolve",
    requested,
    "--task",
    taskHint.slice(0, 300),
    "--pane",
    paneId,
    "--json",
  ]);
  if (r.ok && r.stdout) {
    try {
      const parsed = JSON.parse(r.stdout) as {
        id?: string;
        label?: string;
        category?: string;
        reason?: string;
      };
      if (parsed.id) {
        const shortKey =
          parsed.id.split("/").pop() || parsed.category || requested;
        return {
          key: shortKey,
          id: parsed.id,
          label: parsed.label || parsed.id,
          category: parsed.category || "auto",
          reason: parsed.reason || "resolved via choab-terminal",
        };
      }
    } catch {
      // fall through to local fallback
    }
  }

  const aliasKey = MODEL_ALIASES[requested.toLowerCase()];
  if (aliasKey) {
    const preset = AGENT_MODELS[aliasKey];
    return {
      key: aliasKey,
      id: preset.id,
      label: preset.label,
      category: "preset",
      reason: `matched preset '${aliasKey}'`,
    };
  }
  if (requested.includes("/")) {
    return {
      key: requested.split("/").pop() || requested,
      id: requested,
      label: requested,
      category: "explicit",
      reason: `explicit model id '${requested}'`,
    };
  }
  // Local auto-classification fallback
  const combined = `${paneId} ${taskHint}`.toLowerCase();
  if (/\b(ui|ux|css|gtk|theme|style|web|vue|react|frontend|polish|view)\b/.test(combined)) {
    return {
      key: "muse",
      ...AGENT_MODELS.muse,
      category: "ui",
      reason: "auto-routed UI task to Muse Ember",
    };
  }
  if (/\b(arch|rust|core|parser|math|algo|concurren|pty|complex|hard|security)\b/.test(combined)) {
    return {
      key: "argon",
      ...AGENT_MODELS.argon,
      category: "reasoning",
      reason: "auto-routed reasoning task to Gemini 4 Argon",
    };
  }
  return {
    key: "deepseek",
    ...AGENT_MODELS.deepseek,
    category: "fast",
    reason: "auto-routed task to DeepSeek V4.1 Flash",
  };
}

function reportsDir(): string {
  return join(runtimeDir(), "team", "reports");
}

function watchersDir(): string {
  return join(runtimeDir(), "team", "watchers");
}

function watcherPidPath(brain: string): string {
  return join(watchersDir(), `${safeName(brain)}.pid`);
}

function isBrainWatcherAlive(brain: string): boolean {
  const p = watcherPidPath(brain);
  try {
    const raw = readFileSync(p, "utf8").trim();
    const pid = Number(raw);
    if (!Number.isInteger(pid) || pid <= 0) return false;
    process.kill(pid, 0);
    return true;
  } catch {
    try {
      unlinkSync(p);
    } catch {
      /* ignore */
    }
    return false;
  }
}

function safeName(s: string): string {
  return [...s].map((c) => (/[A-Za-z0-9_.-]/.test(c) ? c : "_")).join("");
}

function shellQuote(s: string): string {
  return `'${s.replace(/'/g, `'\\''`)}'`;
}

/* ------------------------------------------------------------------ paths */

function runtimeDir(): string {
  const base = process.env.XDG_RUNTIME_DIR?.trim() || "/tmp";
  return join(base, "choab-terminal");
}

/** Same sanitising the Rust side uses for mirror file names. */
function mirrorPath(id: string): string {
  const safe = [...id]
    .map((c) => (/[A-Za-z0-9_-]/.test(c) ? c : "_"))
    .join("");
  return join(runtimeDir(), `${safe}.txt`);
}

/* -------------------------------------------------------------- binary */

let cachedBin: string | null = null;

function binCandidates(): string[] {
  const out: string[] = [];
  const fromEnv = process.env.CHOAB_BIN?.trim();
  if (fromEnv) out.push(fromEnv);
  out.push("choab-terminal"); // marker: resolved through PATH in resolveBin()
  out.push(join(homedir(), ".local/bin/choab-terminal"));
  out.push("/usr/local/bin/choab-terminal");
  out.push("/usr/bin/choab-terminal");
  for (const tree of DEV_TREES) {
    out.push(join(tree, "target/release/choab-terminal"));
    out.push(join(tree, "target/debug/choab-terminal"));
  }
  return out;
}

function isExecutableFile(path: string): boolean {
  try {
    return existsSync(path) && statSync(path).isFile();
  } catch {
    return false;
  }
}

/** Where the binary lives, plus whether we found it at all. */
function resolveBin(): { bin: string; source: string } {
  if (cachedBin) return { bin: cachedBin, source: "cached" };
  const searched: string[] = [];
  for (const candidate of binCandidates()) {
    searched.push(candidate);
    if (candidate === "choab-terminal") {
      // PATH lookup: trust it optimistically, execFile reports ENOENT if wrong.
      const onPath = (process.env.PATH || "")
        .split(":")
        .filter(Boolean)
        .map((dir) => join(dir, "choab-terminal"))
        .find(isExecutableFile);
      if (onPath) {
        cachedBin = onPath;
        return { bin: onPath, source: "PATH" };
      }
      continue;
    }
    if (isExecutableFile(candidate)) {
      cachedBin = candidate;
      return { bin: candidate, source: "filesystem" };
    }
  }
  // Nothing found: return the bare name so the error message is concrete.
  return { bin: "choab-terminal", source: `not found (searched ${searched.length} locations)` };
}

type ScoredModelEntry = {
  id: string;
  label: string;
  provider?: string;
  inputCost: number;
  outputCost: number;
  costEstimated?: boolean;
  priceTier: string;
  efficacy: number;
  valueScore: number;
  bestFor: string;
  isDefault?: boolean;
  enabled?: boolean;
};

/**
 * Load a compact Price-vs-Efficacy cheat sheet from `choab-terminal models --json`
 * at extension load time (~5ms offline fast-path) so the Brain immediately knows
 * available models and their cost/efficacy trade-offs on turn 1.
 */
function loadModelScoreGuideLine(): string {
  try {
    const { bin } = resolveBin();
    const raw = execFileSync(bin, ["models", "--json"], {
      timeout: 1500,
      encoding: "utf8",
      maxBuffer: 2 * 1024 * 1024,
    });
    const parsed = JSON.parse(raw) as { models?: ScoredModelEntry[] };
    const models = Array.isArray(parsed.models) ? parsed.models : [];
    if (models.length === 0) return "";

    // Select a concise, representative palette across value & efficacy tiers
    const wantedIds = [
      "commandcode/deepseek/deepseek-v4.1-flash",
      "commandcode/z-ai/glm-5.3-flash",
      "commandcode/meta/muse-ember",
      "antigravity/gemini-4-argon",
      "deepseek/deepseek-v4-pro",
      "antigravity/gemini-4-hydrogen",
      "antigravity/claude-sonnet-5-5",
      "antigravity/claude-opus-5-5",
    ];
    const chosen: ScoredModelEntry[] = [];
    const seen = new Set<string>();
    for (const wid of wantedIds) {
      const m = models.find((x) => x.id === wid);
      if (m && !seen.has(m.id)) {
        chosen.push(m);
        seen.add(m.id);
      }
    }
    for (const m of models) {
      if (chosen.length >= 10) break;
      if ((m.isDefault || m.enabled) && !seen.has(m.id)) {
        chosen.push(m);
        seen.add(m.id);
      }
    }
    const summary = chosen
      .map((m) => {
        const est = m.costEstimated ? "~" : "";
        return `${m.id} [eff ${m.efficacy}%, val ${m.valueScore}%, ${m.priceTier} ${est}$${m.inputCost.toFixed(2)}/$${m.outputCost.toFixed(2)} — ${m.bestFor}]`;
      })
      .join("; ");
    return (
      `Available models (Price vs. Efficacy — pick the cheapest model with sufficient efficacy; call choab_models action='scores' for all ${models.length}): ` +
      summary
    );
  } catch {
    return (
      "Model Price-vs-Efficacy guide (call choab_models action='scores' for full live catalog): " +
      "deepseek [eff 82%, val 92%, $ $0.30/$1.20 — fast/docs/tests], " +
      "glm [eff 80%, val 91%, $ ~$0.25/$1.00 — mechanical/hotfixes], " +
      "muse [eff 84%, val 92%, $ ~$0.40/$1.60 — UI/CSS/GTK], " +
      "argon [eff 93%, val 95%, $$ $0.75/$3.75 — hard reasoning/architecture], " +
      "antigravity/claude-sonnet-5-5 [eff 95%, val 83%, $$$$ $3/$15 — tricky refactoring], " +
      "antigravity/claude-opus-5-5 [eff 99%, val 82%, $$$$$ $5/$25 — frontier escalations only]."
    );
  }
}

/* --------------------------------------------------------------- exec */

type Run = { ok: boolean; stdout: string; stderr: string; error?: string };

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** Pane ids created through this extension in this tab, so a brand-new pane counts as known. */
const spawnedIds = new Set<string>();
/** Maps a requested local alias (e.g. 'api') -> actual global pane id (e.g. 'api-2') in this mother tab. */
const spawnedAliases = new Map<string, string>();

function callerPaneId(): string | null {
  return process.env.CHOAB_PANE_ID?.trim() || null;
}

function callerTabIdEnv(): number | null {
  const raw = process.env.CHOAB_TAB_ID?.trim();
  if (!raw) return null;
  const n = Number(raw);
  return Number.isInteger(n) && n >= 0 ? n : null;
}

type Snapshot = { text: string; mtimeMs: number; size: number };

function snapshot(id: string): Snapshot {
  const path = mirrorPath(id);
  try {
    const text = readFileSync(path, "utf8");
    const { mtimeMs, size } = statSync(path);
    return { text, mtimeMs, size };
  } catch {
    return { text: "", mtimeMs: 0, size: -1 };
  }
}

/**
 * Wait for a pane to paint the text we just sent.
 *
 * Delivery has no client-side acknowledgement, so this is the only honest
 * confirmation: if the mirror starts containing the text, the pane received
 * it. Absence proves nothing (a busy pane repaints lazily), so callers phrase
 * it as "not seen yet" rather than an error.
 */
async function waitForEcho(
  id: string,
  text: string,
  before: Snapshot,
  timeoutMs = 1500,
): Promise<{ echoed: boolean; repainted: boolean }> {
  const needle = text.trim().split("\n")[0].slice(0, 24);
  const deadline = Date.now() + timeoutMs;
  // A TUI (Pi, vim, less…) consumes the input line, and a slash command never
  // echoes at all. For those panes the first repaint *is* the delivery signal;
  // waiting for a verbatim echo only burns the whole timeout.
  const tui =
    readPanesMetaMap().get(id)?.process === "pi" || text.trimStart().startsWith("/");
  let repainted = false;
  while (Date.now() < deadline) {
    await sleep(60);
    const now = snapshot(id);
    if (now.mtimeMs !== before.mtimeMs || now.size !== before.size) {
      repainted = true;
      if (needle.length >= 3 && now.text.includes(needle)) return { echoed: true, repainted: true };
      if (tui) return { echoed: false, repainted: true };
    } else if (needle.length >= 3 && now.text.includes(needle)) {
      return { echoed: true, repainted };
    }
  }
  return { echoed: false, repainted };
}

async function choab(args: string[], timeout = DEFAULT_TIMEOUT): Promise<Run> {
  const { bin } = resolveBin();
  const fullArgs = [...args];
  const first = fullArgs[0] ?? "";
  const isOfflineConfig = first === "model" || first === "models" || first === "memory";
  const hasExplicitOrigin = fullArgs.some(
    (a) =>
      a === "--from-pane" ||
      a.startsWith("--from-pane=") ||
      a === "--mother" ||
      a.startsWith("--mother=") ||
      a === "--tab-id" ||
      a.startsWith("--tab-id=") ||
      a === "--all-tabs",
  );
  if (!isOfflineConfig && !hasExplicitOrigin) {
    const pid = callerPaneId();
    const tid = callerTabIdEnv();
    if (pid) {
      fullArgs.unshift("--from-pane", pid);
    } else if (tid !== null) {
      fullArgs.unshift("--tab-id", String(tid));
    }
  }
  try {
    const { stdout, stderr } = await execFileAsync(bin, fullArgs, {
      timeout,
      maxBuffer: 4 * 1024 * 1024,
    });
    const out = (stdout || "").trim();
    const err = (stderr || "").trim();
    // Errors surface on stderr but the process still exits 0.
    const isFailure = /choab-terminal:\s/.test(err);
    if (isFailure) cachedBin = null; // force re-resolution next time
    return { ok: !isFailure, stdout: out, stderr: err };
  } catch (e: unknown) {
    const err = e as NodeJS.ErrnoException & { stdout?: string; stderr?: string; killed?: boolean };
    cachedBin = null;
    const detail =
      err.code === "ENOENT"
        ? `could not execute ${bin} (ENOENT). Install Choab Terminal so \`choab-terminal\` is on PATH, ` +
          `or point CHOAB_BIN at the binary (e.g. CHOAB_BIN=$HOME/.local/bin/choab-terminal), ` +
          `or set CHOAB_TREE to a checkout containing target/release/choab-terminal`
        : err.killed
          ? `${bin} timed out after ${timeout}ms (is the window responsive?)`
          : (err.stderr || err.message || String(e)).trim();
    return {
      ok: false,
      stdout: (err.stdout || "").trim(),
      stderr: (err.stderr || "").trim(),
      error: detail,
    };
  }
}

/* --------------------------------------------------------------- panes */

type PaneMeta = {
  id: string;
  alias?: string;
  spawnId?: string;
  layoutId?: number;
  layout?: string;
  tabId?: number;
  tabIndex?: number;
  tabTitle?: string;
  tabActive?: boolean;
  paneIndex?: number;
  role?: string;
  isBrainTab?: boolean;
  brainPaneId?: string;
  creatorPaneId?: string;
  cwd?: string;
  busy?: boolean;
  process?: string;
  cmdline?: string;
  status?: string;
  model?: string;
  command?: string;
};

type Pane = {
  id: string;
  alias?: string;
  title: string | null;
  lastLine: string;
  idle: boolean;
  bytes: number;
  layoutId?: number;
  layout?: string;
  tabId?: number;
  tabIndex?: number;
  tabTitle?: string;
  paneIndex?: number;
  role?: string;
  brainPaneId?: string;
  cwd?: string;
  process?: string;
  cmdline?: string;
};

type MotherTab = {
  layoutId?: number;
  tabId?: number;
  tabIndex?: number;
  tabTitle?: string;
  paneId?: string;
  brainPaneId?: string;
};

function readPanesMetaMap(): Map<string, PaneMeta> {
  const map = new Map<string, PaneMeta>();
  try {
    const raw = readFileSync(join(runtimeDir(), "panes.json"), "utf8");
    const arr = JSON.parse(raw) as PaneMeta[];
    if (Array.isArray(arr)) {
      for (const item of arr) {
        if (item && typeof item.id === "string") {
          map.set(item.id, item);
        }
      }
    }
  } catch {
    // panes.json may not exist yet before first status update
  }
  return map;
}

/** Identify the mother tab that owns this Pi session (via CHOAB_PANE_ID / CHOAB_TAB_ID). */
function myMotherTab(metaMap?: Map<string, PaneMeta>): MotherTab | null {
  const map = metaMap ?? readPanesMetaMap();
  const pid = callerPaneId();
  if (pid) {
    let selfMeta = map.get(pid);
    if (!selfMeta) {
      for (const m of map.values()) {
        if (m.spawnId === pid) {
          selfMeta = m;
          break;
        }
      }
    }
    if (selfMeta) {
      return {
        layoutId: selfMeta.layoutId,
        tabId: selfMeta.tabId,
        tabIndex: selfMeta.tabIndex,
        tabTitle: selfMeta.tabTitle,
        paneId: selfMeta.id,
        brainPaneId: selfMeta.brainPaneId,
      };
    }
  }
  const tid = callerTabIdEnv();
  if (tid !== null) {
    for (const m of map.values()) {
      if (m.tabId === tid) {
        return {
          layoutId: m.layoutId,
          tabId: m.tabId,
          tabIndex: m.tabIndex,
          tabTitle: m.tabTitle,
          paneId: pid ?? undefined,
          brainPaneId: m.brainPaneId,
        };
      }
    }
    return { tabId: tid, paneId: pid ?? undefined };
  }
  return null;
}

function isInMotherTab(meta: PaneMeta | undefined, mother: MotherTab | null): boolean {
  if (!mother) return true;
  if (!meta) return false;
  if (mother.tabId !== undefined && meta.tabId !== undefined) {
    if (meta.tabId !== mother.tabId) return false;
    if (mother.layoutId !== undefined && meta.layoutId !== undefined) {
      return meta.layoutId === mother.layoutId;
    }
    return true;
  }
  if (mother.tabIndex !== undefined && meta.tabIndex !== undefined) {
    return meta.tabIndex === mother.tabIndex && meta.layoutId === mother.layoutId;
  }
  return false;
}

function listPanes(allTabs = false): Pane[] {
  const dir = runtimeDir();
  const metaMap = readPanesMetaMap();
  const mother = allTabs ? null : myMotherTab(metaMap);
  let entries: string[] = [];
  try {
    entries = readdirSync(dir);
  } catch {
    return [];
  }
  const panes: Pane[] = [];
  const seen = new Set<string>();
  for (const entry of entries) {
    if (!entry.endsWith(".txt") || entry.startsWith("title-")) continue;
    const id = entry.slice(0, -4);
    const meta = metaMap.get(id);
    if (mother) {
      // Strictly contain discovery to this session's mother tab!
      if (meta) {
        if (!isInMotherTab(meta, mother)) continue;
      } else if (!spawnedIds.has(id) && id !== mother.paneId) {
        continue;
      }
    }
    seen.add(id);
    let text = "";
    try {
      text = readFileSync(join(dir, entry), "utf8");
    } catch {
      continue;
    }
    const lines = text.split("\n").map((l) => l.trimEnd());
    const lastLine = [...lines].reverse().find((l) => l.trim().length > 0)?.trim() || "";
    let title: string | null = null;
    try {
      title = readFileSync(join(dir, `title-${id}`), "utf8").trim() || null;
    } catch {
      title = null;
    }
    const promptIdle = /[$#%>]\s*$/.test(lastLine);
    const isIdle = meta?.busy !== undefined ? !meta.busy : promptIdle;
    panes.push({
      id,
      alias: meta?.alias,
      title: title || (meta?.status ? meta.status : null),
      lastLine: lastLine.slice(0, 80),
      idle: isIdle,
      bytes: text.length,
      layoutId: meta?.layoutId,
      layout: meta?.layout,
      tabId: meta?.tabId,
      tabIndex: meta?.tabIndex,
      tabTitle: meta?.tabTitle,
      paneIndex: meta?.paneIndex,
      role: meta?.role,
      brainPaneId: meta?.brainPaneId,
      cwd: meta?.cwd,
      process: meta?.process,
      cmdline: meta?.cmdline,
    });
  }
  for (const [id, meta] of metaMap.entries()) {
    if (seen.has(id)) continue;
    if (mother && !isInMotherTab(meta, mother)) continue;
    panes.push({
      id,
      alias: meta.alias,
      title: meta.status || null,
      lastLine: "",
      idle: !meta.busy,
      bytes: 0,
      layoutId: meta.layoutId,
      layout: meta.layout,
      tabId: meta.tabId,
      tabIndex: meta.tabIndex,
      tabTitle: meta.tabTitle,
      paneIndex: meta.paneIndex,
      role: meta.role,
      brainPaneId: meta.brainPaneId,
      cwd: meta.cwd,
      process: meta.process,
      cmdline: meta.cmdline,
    });
  }
  return panes.sort((a, b) => {
    const ta = a.tabIndex ?? 99;
    const tb = b.tabIndex ?? 99;
    if (ta !== tb) return ta - tb;
    const pa = a.paneIndex ?? 99;
    const pb = b.paneIndex ?? 99;
    if (pa !== pb) return pa - pb;
    return a.id.localeCompare(b.id);
  });
}

function paneTable(allTabs = false): string {
  const panes = listPanes(allTabs);
  const mother = allTabs ? null : myMotherTab();
  if (panes.length === 0) {
    return mother
      ? `No Choab Terminal panes found in mother tab #${mother.tabIndex ?? "?"} (tabId=${mother.tabId ?? "?"}).`
      : `No Choab Terminal panes found (looked in ${runtimeDir()}). Is a window running?`;
  }
  const displayId = (p: Pane) =>
    p.alias && p.alias !== p.id ? `${p.id}(${p.alias})` : p.id;
  const width = Math.max(4, ...panes.map((p) => displayId(p).length));
  const rows = panes.map((p) => {
    const tabCol = (
      p.tabIndex
        ? `tab#${p.tabIndex}:${(p.tabTitle || p.layout || "").slice(0, 14)}`
        : "—"
    ).padEnd(19);
    const roleCol = (p.role ?? "term").slice(0, 8).padEnd(8);
    const procStr = p.idle
      ? "ready"
      : p.process && p.process !== "idle"
        ? p.cmdline
          ? `${p.process}(${p.cmdline.slice(0, 18)})`
          : p.process
        : "busy?";
    const procCol = procStr.slice(0, 24).padEnd(24);
    const cwdCol = (p.cwd ? p.cwd.replace(homedir(), "~") : "—").slice(-22).padEnd(22);
    const cap = (p.title ?? "—").slice(0, 16).padEnd(16);
    return `  ${displayId(p).padEnd(width)}  ${tabCol}  ${roleCol}  ${procCol}  ${cwdCol}  ${cap}  ${p.lastLine}`;
  });
  const header = mother
    ? `Panes in mother tab #${mother.tabIndex ?? "?"} (tabId=${mother.tabId ?? "?"}, "${mother.tabTitle ?? ""}") (${panes.length}):`
    : `Panes across all tabs in ${runtimeDir()} (${panes.length}):`;
  return [
    header,
    `  ${"id".padEnd(width)}  ${"tab".padEnd(19)}  ${"role".padEnd(8)}  ${"process".padEnd(24)}  ${"cwd".padEnd(22)}  ${"caption".padEnd(16)}  last painted line`,
    ...rows,
  ].join("\n");
}

/** Resolve a requested pane id/alias strictly within our mother tab (or all tabs if external). */
function resolvePaneId(requestedId: string): string | null {
  const req = requestedId.trim();
  if (!req) return null;
  const panes = listPanes(false);
  const exact = panes.find((p) => p.id === req);
  if (exact) return exact.id;
  const byAlias = panes.find((p) => p.alias === req);
  if (byAlias) return byAlias.id;
  const aliased = spawnedAliases.get(req);
  if (aliased && (spawnedIds.has(aliased) || panes.some((p) => p.id === aliased))) {
    return aliased;
  }
  if (spawnedIds.has(req)) return req;
  return null;
}

/** Parse the actual spawned pane id from `choab-terminal pane` stdout, with panes.json fallback. */
function parseSpawnedPaneId(stdout: string, requestedId: string): string {
  const m = stdout.match(/ok:\s+pane\s+"([^"]+)"\s+ready/);
  if (m && m[1]) return m[1];
  const resolved = resolvePaneId(requestedId);
  if (resolved) return resolved;
  return requestedId;
}

function knownIds(): Set<string> {
  const ids = new Set<string>();
  for (const p of listPanes(false)) {
    ids.add(p.id);
    if (p.alias) ids.add(p.alias);
  }
  for (const id of spawnedIds) ids.add(id);
  for (const alias of spawnedAliases.keys()) ids.add(alias);
  return ids;
}

/** A free-looking id to hand back when the model guessed a wrong one. */
function suggestion(): string {
  const ids = knownIds();
  for (const candidate of ["t1", "t2", "api", "web", "tests", "build", "scratch"]) {
    if (!ids.has(candidate)) return candidate;
  }
  let n = 1;
  while (ids.has(`t${n}`)) n += 1;
  return `t${n}`;
}

function failureText(headline: string, run: Run): string {
  const detail = run.error || run.stderr || "unknown error";
  return `${headline}\n\n${detail}\n\n${paneTable()}`;
}

/* ----------------------------------------------------------- team reports */

type Report = {
  task: string;
  from: string;
  to: string;
  status: string;
  summary: string;
  details?: string;
  artifacts?: string;
  timestamp: number;
  file: string;
};

/** Reports addressed to `brain` that are still waiting (consumed ones are moved). */
function pendingReports(brain: string): Report[] {
  const dir = reportsDir();
  let names: string[] = [];
  try {
    names = readdirSync(dir).filter((n) => n.endsWith(".json"));
  } catch {
    return [];
  }
  const reports: Report[] = [];
  for (const name of names.sort()) {
    const file = join(dir, name);
    try {
      // A 0-byte report is a truncated write (older builds typed a notice with
      // `-> path` into a shell, whose `>` redirect emptied the file). It holds
      // nothing, so drop the corpse instead of leaving it in the inbox.
      if (statSync(file).size === 0) {
        try {
          unlinkSync(file);
        } catch {
          /* someone else cleaned it already */
        }
        continue;
      }
      const parsed = JSON.parse(readFileSync(file, "utf8")) as Partial<Report>;
      const target = parsed.to ?? "main";
      if (!isBrainTarget(target, brain)) continue;
      if (!parsed.task || !parsed.from || !parsed.status) continue;
      reports.push({
        task: String(parsed.task),
        from: String(parsed.from),
        to: String(parsed.to ?? brainPaneTarget()),
        status: String(parsed.status),
        summary: String(parsed.summary ?? ""),
        details: parsed.details ? String(parsed.details) : undefined,
        artifacts: parsed.artifacts ? String(parsed.artifacts) : undefined,
        timestamp: Number(parsed.timestamp ?? 0),
        file,
      });
    } catch {
      // A half-written or foreign file must not block the queue.
      continue;
    }
  }
  return reports;
}

/** Pane ids that name "the brain" — reports addressed to any of them reach it. */
const BRAIN_ALIASES = ["main", "brain", "principal", "queen"];

function isBrainTarget(target: string, brain: string): boolean {
  if (target === brain) return true;
  if (BRAIN_ALIASES.includes(target) && BRAIN_ALIASES.includes(brain)) {
    const meta = readPanesMetaMap();
    const tm = meta.get(target);
    const bm = meta.get(brain);
    if (tm && bm && tm.tabId !== undefined && bm.tabId !== undefined && tm.tabId !== bm.tabId) {
      return false;
    }
    return true;
  }
  return false;
}

/**
 * Which pane is the brain?
 * Strictly resolves the creator brain that spawned this sub-agent (or this
 * session's mother tab brain), NEVER another tab's active brain:
 *   1. CHOAB_CREATOR_PANE (set at PTY/Pi launch to the exact creator brain pane)
 *   2. CHOAB_BRAIN_PANE (explicit override / launch env)
 *   3. `creatorPaneId` on this pane in panes.json (if live in our mother tab)
 *   4. `role === "brain"` pane inside our mother tab (`CHOAB_PANE_ID` / `CHOAB_TAB_ID`)
 *   5. `brainPaneId` / `paneId` / first pane in our mother tab
 *   6. Active tab fallback ONLY when invoked completely outside Choab Terminal.
 */
function brainPaneTarget(): string {
  const fromCreatorEnv = process.env.CHOAB_CREATOR_PANE?.trim();
  if (fromCreatorEnv) return fromCreatorEnv;
  const fromEnv = process.env.CHOAB_BRAIN_PANE?.trim();
  if (fromEnv) return fromEnv;
  const meta = readPanesMetaMap();
  const mother = myMotherTab(meta);
  if (mother) {
    const inTab = [...meta.values()].filter((m) => isInMotherTab(m, mother));
    const selfMeta = mother.paneId ? meta.get(mother.paneId) : undefined;
    if (selfMeta?.creatorPaneId && inTab.some((m) => m.id === selfMeta.creatorPaneId)) {
      return selfMeta.creatorPaneId;
    }
    const tabBrain = inTab.find((m) => m.role === "brain");
    if (tabBrain) return tabBrain.id;
    if (mother.brainPaneId) return mother.brainPaneId;
    if (mother.paneId) return mother.paneId;
    const first = inTab.find((m) => m.paneIndex === 1) ?? inTab[0];
    if (first) return first.id;
  }
  const brains = [...meta.values()].filter((m) => m.role === "brain");
  const active = brains.find((m) => m.process === "pi" && m.tabActive);
  if (active) return active.id;
  const anyPi = brains.find((m) => m.process === "pi");
  if (anyPi) return anyPi.id;
  for (const id of ["brain", "main", "principal"]) {
    const m = meta.get(id);
    if (m && m.process === "pi") return id;
  }
  if (brains.length > 0) return brains[0].id;
  return callerPaneId() || "main";
}

/** Verify a sub-agent pane is genuinely running Pi (not crashed or idle at a shell prompt). */
async function verifySubagentRunning(
  id: string,
  echo: { echoed: boolean; repainted: boolean },
  timeoutMs = 4500,
): Promise<{ running: boolean; status: string; process?: string }> {
  const errorRe = /Error: Failed|command not found|No such file or directory|ERR_MODULE_NOT_FOUND|SyntaxError:/;
  const piUiRe = /Working|Thinking|Model scope|Pi v\d|tok\/s|\/model|esc to interrupt/i;
  const deadline = Date.now() + timeoutMs;
  let lastProc = "";
  let refreshedOnce = false;
  while (Date.now() < deadline) {
    const meta = readPanesMetaMap().get(id);
    const snap = snapshot(id).text;
    if (errorRe.test(snap)) {
      return {
        running: false,
        status: `startup error visible in #${id}: ${snap.trim().slice(-240)}`,
        process: meta?.process,
      };
    }
    const proc = (meta?.process || "").trim().toLowerCase();
    const cmdline = (meta?.cmdline || "").trim().toLowerCase();
    lastProc = proc || lastProc;
    if (proc === "pi" || cmdline.includes("pi --model") || cmdline.startsWith("pi ")) {
      return {
        running: true,
        status: `RUNNING (process=${meta?.process || "pi"}, busy=${Boolean(meta?.busy)})`,
        process: meta?.process || "pi",
      };
    }
    if (piUiRe.test(snap) && !SHELL_PROCESSES.has(proc)) {
      return {
        running: true,
        status: `RUNNING (Pi UI confirmed in mirror${proc ? `, process=${proc}` : ""})`,
        process: proc || "pi",
      };
    }
    if (!refreshedOnce && Date.now() + timeoutMs / 2 > deadline) {
      // Trigger a fresh panes.json write from the window once if /proc sample lagged
      refreshedOnce = true;
      await choab(["list"]);
    }
    await sleep(300);
  }
  const finalMeta = readPanesMetaMap().get(id);
  const finalProc = (finalMeta?.process || lastProc || "").trim().toLowerCase();
  if (SHELL_PROCESSES.has(finalProc) && !finalMeta?.busy) {
    return {
      running: false,
      status: `NOT RUNNING — #${id} is back at idle shell (${finalProc}); Pi may have exited or failed to start`,
      process: finalProc,
    };
  }
  if (echo.echoed || echo.repainted) {
    return {
      running: true,
      status: `RUNNING (pane repainted${finalProc ? `, process=${finalProc}` : ""}; verify with choab_read if needed)`,
      process: finalProc || undefined,
    };
  }
  return {
    running: false,
    status: `UNCONFIRMED — #${id} did not confirm process=pi or repaint (process=${finalProc || "unknown"}); inspect with choab_read/choab_panes or close and retry`,
    process: finalProc || undefined,
  };
}

/**
 * Only type a notice into a pane that is actually running Pi. An idle shell
 * would execute the text (noise, and in older builds a `>` truncated the file);
 * the report file is authoritative anyway. A brain-role pane is allowed even if
 * the process sample lags, because reports are now written 0444 and the notice
 * uses '::', so nothing can be truncated.
 */
function paneAcceptsAgentNotice(id: string): boolean {
  const meta = readPanesMetaMap().get(id);
  if (!meta) return true; // metadata not refreshed yet — keep the old behaviour
  if (meta.role === "brain") return true;
  return paneRunsPi(id, meta);
}

const SHELL_PROCESSES = new Set([
  "bash",
  "sh",
  "zsh",
  "fish",
  "dash",
  "ksh",
  "grepconf.sh",
]);

/**
 * Does this pane run Pi?
 *
 * `panes.json` samples the foreground process via /proc, which can lag or fall
 * back to the shell for a moment, so it is a hint rather than an answer. A shell
 * is a hard no; otherwise Pi leaves tells in the painted mirror and in the
 * remembered model of panes launched through choab.
 */
function paneRunsPi(id: string, meta?: PaneMeta): boolean {
  if (!meta) return false;
  const proc = (meta.process || "").trim().toLowerCase();
  if (proc === "pi" || (meta.cmdline || "").trim().startsWith("pi")) return true;
  if (SHELL_PROCESSES.has(proc)) return false;
  if (meta.model) return true;
  return /Model scope|\/model|MCP:|tok\/s|Pi v\d/.test(snapshot(id).text);
}

function formatReport(r: Report): string {
  const when = r.timestamp ? new Date(r.timestamp).toISOString().replace("T", " ").slice(0, 19) : "?";
  const lines = [
    `[TEAM REPORT] ${r.task} · ${r.status.toUpperCase()} · from ${r.from} · ${when}`,
    `summary: ${r.summary || "(none)"}`,
  ];
  if (r.details) lines.push(`details: ${r.details}`);
  if (r.artifacts) lines.push(`artifacts: ${r.artifacts}`);
  lines.push(`report: ${r.file}`);
  lines.push(
    `cleanup: when #${r.from} is no longer needed, close it with choab_send(id="${r.from}", close=true).`,
  );
  return lines.join("\n");
}

/**
 * Move pending reports for `brain` to consumed/ and return them as text.
 * rename() is the claim: two watchers cannot both deliver the same report.
 */
function drainReports(brain: string): { text: string; count: number } {
  const reports = pendingReports(brain);
  const delivered: string[] = [];
  for (const r of reports) {
    const dest = join(reportsDir(), "consumed", basename(r.file));
    try {
      mkdirSync(dirname(dest), { recursive: true });
      renameSync(r.file, dest);
    } catch {
      continue;
    }
    delivered.push(formatReport(r));
  }
  return {
    text: delivered.join("\n\n"),
    count: delivered.length,
  };
}

async function waitForPainted(
  id: string,
  found: RegExp,
  timeoutMs: number,
  failed?: RegExp,
): Promise<{ ok: boolean; text: string }> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const text = snapshot(id).text;
    if (found.test(text)) return { ok: true, text };
    if (failed && failed.test(text)) return { ok: false, text };
    await sleep(250);
  }
  return { ok: false, text: snapshot(id).text };
}

/* ------------------------------------------------------------ extension */

export default function (pi: ExtensionAPI) {
  if (process.env.CHOAB_DISABLED === "1") return;

  type StatusUi = { setStatus: (key: string, text: string | undefined) => void };
  let inboxWatch: string | null = null;
  let inboxFsWatcher: FSWatcher | null = null;
  let inboxPollTimer: ReturnType<typeof setInterval> | null = null;
  let agentBusy = false;
  let delivering = false;
  let lastUi: StatusUi | null = null;

  function setInboxStatus(text: string | undefined) {
    try {
      lastUi?.setStatus("choab-inbox", text);
    } catch {
      /* ignore UI status errors */
    }
  }

  function deliverPendingIfIdle(reason: string): boolean {
    if (!inboxWatch || agentBusy || delivering) return false;
    delivering = true;
    try {
      const drained = drainReports(inboxWatch);
      if (!drained.text || drained.count === 0) return false;
      setInboxStatus(`⚡ ${drained.count} report(s) delivered`);
      pi.sendUserMessage(
        `[TEAM INBOX] ${drained.count} sub-agent report(s) arrived (${reason}) — waking up to act.\n\n${drained.text}`,
        { deliverAs: "followUp" },
      );
      return true;
    } catch {
      return false;
    } finally {
      delivering = false;
    }
  }

  function stopInboxWatcher() {
    if (inboxFsWatcher) {
      try {
        inboxFsWatcher.close();
      } catch {
        /* ignore */
      }
      inboxFsWatcher = null;
    }
    if (inboxPollTimer) {
      clearInterval(inboxPollTimer);
      inboxPollTimer = null;
    }
    if (inboxWatch) {
      const pidFile = watcherPidPath(inboxWatch);
      try {
        if (readFileSync(pidFile, "utf8").trim() === String(process.pid)) {
          unlinkSync(pidFile);
        }
      } catch {
        /* ignore */
      }
      inboxWatch = null;
    }
    setInboxStatus(undefined);
  }

  function startInboxWatcher(brain: string, ui?: StatusUi | null) {
    if (ui) lastUi = ui;
    if (inboxWatch && inboxWatch !== brain) {
      stopInboxWatcher();
    }
    inboxWatch = brain;
    try {
      mkdirSync(reportsDir(), { recursive: true });
      mkdirSync(watchersDir(), { recursive: true });
      writeFileSync(watcherPidPath(brain), String(process.pid));
    } catch {
      /* best effort */
    }
    if (!inboxFsWatcher) {
      try {
        inboxFsWatcher = watch(reportsDir(), () => {
          deliverPendingIfIdle("report arrived");
        });
        inboxFsWatcher.on("error", () => {
          /* fallback timer covers any fs.watch hiccup */
        });
      } catch {
        inboxFsWatcher = null;
      }
    }
    if (!inboxPollTimer) {
      inboxPollTimer = setInterval(() => {
        deliverPendingIfIdle("report arrived");
      }, 1500);
      inboxPollTimer.unref?.();
    }
    setInboxStatus(`💤 waiting for sub-agents → #${brain}`);
  }

  pi.registerTool({
    name: "choab_panes",
    label: "List Choab Terminal Panes",
    description:
      "List the panes of this session's mother tab in Choab Terminal: id, caption, whether the shell looks ready, and the last line it painted. Pass allTabs=true only to inspect panes in other tabs.",
    promptSnippet: "List Choab Terminal panes in your mother tab and their ids",
    promptGuidelines: [
      "Use choab_panes when you need a Choab Terminal pane id; it returns ids, captions and the last painted line for your mother tab in one call.",
    ],
    parameters: Type.Object({
      allTabs: Type.Optional(
        Type.Boolean({ description: "List panes across all tabs instead of only this mother tab (default false)" }),
      ),
    }),
    async execute(_toolCallId, params) {
      const { bin, source } = resolveBin();
      const allTabs = Boolean(params.allTabs);
      return {
        content: [{ type: "text", text: paneTable(allTabs) }],
        details: { bin, source, allTabs, motherTab: myMotherTab(), panes: listPanes(allTabs) },
      };
    },
  });

  pi.registerTool({
    name: "choab_send",
    label: "Send Task to Choab Pane",
    description:
      'Send text to another visible Choab Terminal pane and press Enter by default — this is the whole "run this in that panel" job. Optionally stamps a workflow checkpoint (step/state) and sets the pane caption first, so delegation is one call. Set enter=false to type without running (e.g. when the pane already runs a TUI).',
    promptSnippet:
      "Send a task or command to another Choab Terminal pane (types it and presses Enter)",
    promptGuidelines: [
      "Use choab_send to run a command or hand a task to another terminal pane in your mother tab instead of reasoning about choab-terminal's CLI, tmux, or gdbus: one choab_send call is the whole job.",
      "When the user names a panel loosely (\"the api pane\"), call choab_panes first and pass the exact id to choab_send.",
      "If choab_send returns a pane list as an error, pick the right id from that list and retry once; do not switch to shell exploration.",
      "Never send instructions to your tab's brain pane (role='brain', e.g. 'main', 't1', 't4'): it is the coordinator, and text typed there can interfere with its session.",
    ],
    parameters: Type.Object({
      id: Type.String({ description: "Target pane id or alias in this mother tab, e.g. 'api', 'api-2', 'tests' (see choab_panes)" }),
      text: Type.Optional(
        Type.String({
          description: "Command or prompt to deliver to the pane (omit or '' when only stopping/moving/closing)",
        }),
      ),
      enter: Type.Optional(
        Type.Boolean({ description: "Press Enter after typing (default true)" }),
      ),
      interrupt: Type.Optional(
        Type.Boolean({
          description:
            "Send Ctrl+C first to stop a running process (e.g. Node.js, Java) in that pane before running text",
        }),
      ),
      moveToTab: Type.Optional(
        Type.String({
          description: "Optional destination tab ('1', '2', tab title, or 'new') to move this pane into",
        }),
      ),
      close: Type.Optional(
        Type.Boolean({ description: "Close this pane (or its tab if it is the only pane)" }),
      ),
      step: Type.Optional(
        Type.String({ description: "Optional workflow step id to stamp first, e.g. 'T1'" }),
      ),
      state: Type.Optional(
        Type.Union([
          Type.Literal("task"),
          Type.Literal("working"),
          Type.Literal("question"),
          Type.Literal("done"),
        ]),
      ),
      title: Type.Optional(
        Type.String({ description: "Optional pane caption to set before sending" }),
      ),
    }),
    async execute(_toolCallId, params): Promise<AgentToolResult<Record<string, unknown>>> {
      const notes: string[] = [];
      const targetId = resolvePaneId(params.id);
      if (!targetId) {
        // Strictly refuse ids outside our mother tab instead of leaking into another tab.
        return {
          content: [
            {
              type: "text",
              text: `No pane '#${params.id}' in this mother tab, so nothing was sent.\n\n${paneTable()}\n\nPick an id from the list above and call choab_send again (next free: ${suggestion()}).`,
            },
          ],
          details: { id: params.id, failedAt: "resolve-id" },
          isError: true,
        };
      }

      if (params.close) {
        const c = await choab(["close", targetId]);
        return {
          content: [
            {
              type: "text",
              text: c.ok
                ? `Closed pane '#${targetId}'.`
                : failureText(`Could not close pane '#${targetId}'.`, c),
            },
          ],
          details: { id: targetId, closed: c.ok },
          isError: !c.ok,
        };
      }

      if (params.moveToTab) {
        const mv = await choab(["move", targetId, params.moveToTab]);
        if (mv.ok) notes.push(`moved to tab '${params.moveToTab}'`);
      }

      if (params.interrupt) {
        const st = await choab(["stop", targetId]);
        if (st.ok) notes.push("sent Ctrl+C interrupt");
        if (params.text && params.text.trim().length > 0) {
          await sleep(350);
        }
      }

      const textToSend = params.text ?? "";
      if (!textToSend && (params.interrupt || params.moveToTab)) {
        return {
          content: [
            {
              type: "text",
              text: `#${targetId} ← ${notes.join("; ") || "ok"}.`,
            },
          ],
          details: { id: targetId, notes },
        };
      }

      const before = snapshot(targetId);

      if (params.title || params.step) {
        const title = params.title ?? `${params.step} · working`;
        const t = await choab(["title", targetId, title]);
        if (!t.ok) {
          return {
            content: [{ type: "text", text: failureText(`Could not set caption on #${targetId}.`, t) }],
            details: { id: targetId, failedAt: "title" },
            isError: true,
          };
        }
        notes.push(`caption → "${title}"`);
      }

      // `send ID "text" --step STEP` already stamps the tab-wide checkpoint in
      // the same D-Bus call (parse_args_from handles --step for send), so the
      // extra `mark` process is only needed for an explicit non-task state.
      const foldStep =
        Boolean(params.step) && params.enter !== false && (params.state ?? "task") === "task";

      if (params.step && !foldStep) {
        const m = await choab([
          "mark",
          params.step,
          `TASK: ${targetId} — ${textToSend}`.slice(0, 160),
          "--state",
          params.state ?? "task",
        ]);
        if (!m.ok) {
          notes.push(`checkpoint ${params.step} not stamped (${m.error || m.stderr})`);
        } else {
          notes.push(`checkpoint ${params.step} (${params.state ?? "task"})`);
        }
      } else if (foldStep && params.step) {
        notes.push(`checkpoint ${params.step} (task)`);
      }

      const verb = params.enter === false ? "--type" : "send";
      const sendArgs = [verb, targetId, textToSend];
      if (foldStep && params.step) sendArgs.push("--step", params.step);
      const r = await choab(sendArgs);
      if (!r.ok) {
        return {
          content: [
            {
              type: "text",
              text: failureText(
                `Could not ${params.enter === false ? "type into" : "send to"} pane '#${targetId}'.`,
                r,
              ),
            },
          ],
          details: { id: targetId, failedAt: verb },
          isError: true,
        };
      }

      const suffix = params.enter === false ? "typed, not run" : "sent + Enter";
      const echo = await waitForEcho(targetId, textToSend, before);
      const confirmation = echo.echoed
        ? "echoed in the pane"
        : echo.repainted
          ? "pane repainted, echo not visible yet"
          : "no repaint seen yet (busy pane, or it has not painted)";
      const extra = notes.length ? `\nAlso: ${notes.join("; ")}.` : "";
      return {
        content: [
          {
            type: "text",
            text: `#${targetId} ← ${suffix}: ${JSON.stringify(textToSend)}\nDelivery: ${confirmation}.${extra}\nRead it back with choab_read "${targetId}".`,
          },
        ],
        details: { id: targetId, enter: params.enter !== false, notes, ...echo },
      };
    },
  });

  pi.registerTool({
    name: "choab_read",
    label: "Read Choab Pane Output",
    description:
      "Read the recent painted output of a Choab Terminal pane (its scrollback mirror file, last N lines). Reads the mirror directly, so it works even if the binary path is broken. Note: the mirror refreshes on redraw, so a hidden pane may read stale.",
    promptSnippet: "Read recent output from a Choab Terminal pane",
    promptGuidelines: [
      "Use choab_read to check what a Choab Terminal pane painted after choab_send; if the mirror looks stale, ask that pane to write a file and read the file instead.",
    ],
    parameters: Type.Object({
      id: Type.String({ description: "Pane id to read, e.g. 'api'" }),
      tail: Type.Optional(Type.Number({ description: "Recent lines to return (default 60)" })),
    }),
    async execute(_toolCallId, params): Promise<AgentToolResult<Record<string, unknown>>> {
      const tail = Math.max(1, Math.min(2000, Math.trunc(params.tail ?? 60)));
      const mother = myMotherTab();
      const targetId = resolvePaneId(params.id);
      if (mother && !targetId) {
        return {
          content: [
            {
              type: "text",
              text: `No pane '${params.id}' in this mother tab.\n\n${paneTable()}`,
            },
          ],
          details: { id: params.id },
          isError: true,
        };
      }
      const effectiveId = targetId ?? params.id;
      const path = mirrorPath(effectiveId);
      let text: string;
      try {
        text = readFileSync(path, "utf8");
      } catch {
        return {
          content: [
            {
              type: "text",
              text: `No mirror for pane '${effectiveId}' at ${path}.\n\n${paneTable()}`,
            },
          ],
          details: { id: effectiveId, path },
          isError: true,
        };
      }
      const lines = text.split("\n");
      while (lines.length > 0 && lines[lines.length - 1].trim() === "") lines.pop();
      const slice = lines.slice(Math.max(0, lines.length - tail));
      return {
        content: [{ type: "text", text: slice.join("\n") || "(pane has painted nothing yet)" }],
        details: { id: effectiveId, path, lines: slice.length },
      };
    },
  });

  pi.registerTool({
    name: "choab_pane",
    label: "Spawn Choab Terminal Pane",
    description:
      "Split a new visible pane into this session's mother tab in Choab Terminal with a stable id, working directory, optional command and caption.",
    promptSnippet: "Split a new Choab Terminal pane into your mother tab with a stable id",
    promptGuidelines: [
      "Use choab_pane to create a dedicated Choab Terminal pane in your mother tab before choab_send when no existing pane fits the job.",
    ],
    parameters: Type.Object({
      id: Type.String({ description: "Short unique pane id, e.g. 'api', 'web', 'tests'" }),
      cwd: Type.Optional(Type.String({ description: "Working directory for the pane" })),
      cmd: Type.Optional(Type.String({ description: "Command/agent CLI to start in the pane" })),
      title: Type.Optional(Type.String({ description: "Initial caption" })),
      height: Type.Optional(
        Type.Number({ description: "Optional initial card height in pixels (e.g. 280, 440)" }),
      ),
      model: Type.Optional(
        Type.String({ description: "Optional remembered Pi model for this pane" }),
      ),
    }),
    async execute(_toolCallId, params): Promise<AgentToolResult<Record<string, unknown>>> {
      const existingId = resolvePaneId(params.id);
      const args = ["pane", "--id", params.id];
      if (params.cwd) args.push("--cwd", params.cwd);
      if (params.cmd) args.push("--cmd", params.cmd);
      if (params.title) args.push("--title", params.title);
      if (params.height) args.push("--height", String(Math.trunc(params.height)));
      if (params.model) args.push("--model", params.model);
      const r = await choab(args);
      if (!r.ok) {
        return {
          content: [{ type: "text", text: failureText(`Could not spawn pane '#${params.id}'.`, r) }],
          details: { id: params.id },
          isError: true,
        };
      }
      const actualId = parseSpawnedPaneId(r.stdout, params.id);
      let created = Boolean(existingId) || existsSync(mirrorPath(actualId));
      const deadline = Date.now() + 2500;
      while (!created && Date.now() < deadline) {
        await sleep(150);
        created = existsSync(mirrorPath(actualId));
      }
      if (!created) {
        return {
          content: [
            {
              type: "text",
              text: `Spawn of '#${actualId}' was dispatched but the pane never painted a mirror at ${mirrorPath(actualId)}.\n\n${paneTable()}`,
            },
          ],
          details: { id: actualId, created },
          isError: true,
        };
      }
      spawnedIds.add(actualId);
      if (actualId !== params.id) spawnedAliases.set(params.id, actualId);
      return {
        content: [
          {
            type: "text",
            text:
              (existingId
                ? `Pane '#${actualId}' already existed in this mother tab.`
                : `Spawned pane '#${actualId}' in this mother tab (mirror confirmed).`) +
              ` Send it work with choab_send id="${actualId}".`,
          },
        ],
        details: { id: actualId, alias: params.id, created },
      };
    },
  });

  pi.registerTool({
    name: "choab_mark",
    label: "Mark or Jump Choab Workflow Step",
    description:
      "Stamp a synchronized workflow checkpoint across every pane in the tab, or scroll all panes to one (jumpOnly=true, or step='live' for the bottom).",
    parameters: Type.Object({
      stepId: Type.String({ description: "Step id, e.g. 'T1', or 'live'" }),
      label: Type.Optional(Type.String({ description: "Milestone description" })),
      state: Type.Optional(
        Type.Union([
          Type.Literal("task"),
          Type.Literal("working"),
          Type.Literal("question"),
          Type.Literal("done"),
        ]),
      ),
      jumpOnly: Type.Optional(
        Type.Boolean({ description: "Scroll all panes to stepId instead of stamping" }),
      ),
    }),
    async execute(_toolCallId, params) {
      const args = params.jumpOnly
        ? ["jump", params.stepId]
        : ["mark", params.stepId, params.label ?? params.stepId, ...(params.state ? ["--state", params.state] : [])];
      const r = await choab(args);
      if (!r.ok) {
        return {
          content: [{ type: "text", text: failureText(`Could not ${params.jumpOnly ? "jump to" : "mark"} '${params.stepId}'.`, r) }],
          details: {},
          isError: true,
        };
      }
      return {
        content: [
          {
            type: "text",
            text: params.jumpOnly
              ? `Scrolled all panes to '${params.stepId}'.`
              : `Stamped checkpoint '${params.stepId}' (${params.state ?? "task"}).`,
          },
        ],
        details: {},
      };
    },
  });

  pi.registerTool({
    name: "choab_agent",
    label: "Launch a Model-Bound Pi in a Pane",
    description:
      "Start a fresh Pi inside an existing (or newly created) Choab Terminal pane and hand it a task. Model can be 'auto' (routes automatically based on task category, user rules, and Pi's models), a role ('fast', 'ui', 'reasoning', 'review', 'pi-default'), an alias ('deepseek', 'muse', 'argon', 'glm'), or any Pi model ID.",
    promptSnippet:
      "Launch a Pi sub-agent in a pane (supports model='auto', role categories, or explicit Pi models) and give it a task",
    promptGuidelines: [
      "Use choab_agent instead of typing 'pi --model ...' by hand when starting a sub-agent: it resolves the model, pins CHOAB_CREATOR_PANE / CHOAB_BRAIN_PANE to this creator brain, waits for Pi to start, sends the task, and verifies the sub-agent is running.",
      "Optimize model choice by price vs. efficacy: use high-value cheap models (deepseek/glm/muse) for mechanical, docs, tests, and UI work; use argon for hard reasoning/architecture; escalate to expensive frontier models (sonnet/opus) only for genuinely critical or stuck tasks.",
      loadModelScoreGuideLine(),
      "Give the sub-agent a one-line prompt that points at a task file in its worktree, and require it to report back to YOUR creator brain pane via choab_report (never another tab's active brain).",
      "Always verify after creating and prompting a sub-agent that it is actually running (check the Verification status returned by choab_agent; if unconfirmed or failed, inspect with choab_read/choab_panes and retry or close it).",
      "Once all parallel sub-agents are launched and verified running, call choab_inbox(action='sleep') to go to sleep immediately — Pi will wake you automatically with a [TEAM INBOX] message as soon as any sub-agent calls choab_report (never poll).",
      "Reuse before you create: if a pane in the same worktree already runs Pi, call choab_agent again on it (mode defaults to prompt when Pi is live). Create a pane only for genuinely parallel work or a long-lived service, and cap Pi sub-agents at 3-4 per tab.",
      "Changing model on a warm pane is an in-place /model switch (fast), not a relaunch: pass the new model and the same pane id. Only relaunch when the working directory must change.",
      "Close sub-agent panes promptly when no longer needed: once a sub-agent's task is finished and verified/integrated with no immediate follow-up queued, close it with choab_send(id='<pane>', close=true) to keep the mother tab clean.",
    ].filter(Boolean),
    parameters: Type.Object({
      id: Type.String({ description: "Target pane id, e.g. 'textDev' (see choab_panes)" }),
      model: Type.Optional(
        Type.String({
          description:
            "auto (default) | fast | ui | reasoning | review | pi-default | deepseek | muse | argon | glm | any Pi model id",
        }),
      ),
      prompt: Type.String({ description: "Task prompt to send once Pi is up" }),
      cwd: Type.Optional(Type.String({ description: "Working directory for the launch (defaults to the pane's)" })),
      create: Type.Optional(
        Type.Boolean({ description: "Spawn the pane if it does not exist (default false)" }),
      ),
      title: Type.Optional(Type.String({ description: "Caption for a created pane" })),
      task: Type.Optional(Type.String({ description: "Task id stamped on the pane caption" })),
      height: Type.Optional(
        Type.Number({ description: "Optional card height in pixels (persisted for this pane)" }),
      ),
      mode: Type.Optional(
        Type.Union([Type.Literal("launch"), Type.Literal("prompt")], {
          description: "launch = start Pi then prompt; prompt = send to an already running Pi",
        }),
      ),
    }),
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const taskHint = `${params.task ?? ""} ${params.title ?? ""} ${params.prompt}`;
      const spec = await resolveAgentModelDynamic(params.model, taskHint, params.id);

      const creatorBrain = callerPaneId() || brainPaneTarget();
      const mother = myMotherTab();
      const envPrefix = `CHOAB_CREATOR_PANE=${shellQuote(creatorBrain)} CHOAB_BRAIN_PANE=${shellQuote(creatorBrain)}`;

      const notes: string[] = [`model → ${spec.id} (${spec.reason})`, `creator brain → #${creatorBrain}`];
      const existingId = resolvePaneId(params.id);
      const exists = Boolean(existingId);
      let targetId = existingId ?? params.id;
      const meta = existingId ? readPanesMetaMap().get(existingId) : undefined;
      const piRunning = existingId ? paneRunsPi(existingId, meta) : false;
      const caption = params.title ?? (params.task ? `${params.task} · ${spec.key}` : null);
      // A pane that already runs Pi must never receive `pi --model …` as typed
      // input — that would paste the command into Pi's own prompt. Reuse the
      // live session instead; a model change is a /model call, not a relaunch.
      const mode = params.mode ?? (piRunning ? "prompt" : "launch");
      let startedInline = false;
      if (!exists) {
        if (!params.create) {
          return {
            content: [
              {
                type: "text",
                text: `No pane '#${params.id}' in this mother tab, so nothing was started.\n\n${paneTable()}\n\nPass create=true to spawn it in this mother tab (next free: ${suggestion()}).`,
              },
            ],
            details: { id: params.id, failedAt: "resolve-id" },
            isError: true,
          };
        }
        const args = ["pane", "--id", params.id, "--model", spec.id];
        if (params.cwd) args.push("--cwd", params.cwd);
        if (caption) args.push("--title", caption);
        if (params.height) args.push("--height", String(Math.trunc(params.height)));
        // One D-Bus call instead of three: `pane --cmd` starts Pi straight in the
        // new PTY with CHOAB_CREATOR_PANE / CHOAB_BRAIN_PANE pinned to this creator brain.
        if (mode === "launch") {
          args.push("--cmd", `${envPrefix} pi --model ${shellQuote(spec.id)}`);
        }
        const spawned = await choab(args);
        if (!spawned.ok) {
          return {
            content: [{ type: "text", text: failureText(`Could not spawn pane '#${params.id}'.`, spawned) }],
            details: { id: params.id },
            isError: true,
          };
        }
        targetId = parseSpawnedPaneId(spawned.stdout, params.id);
        spawnedIds.add(targetId);
        if (targetId !== params.id) spawnedAliases.set(params.id, targetId);
        // A cold login shell can spend several seconds in init hooks before it
        // paints a prompt (observed: grepconf.sh), so do not declare failure early.
        const appeared = await waitForPainted(targetId, /\S/, mode === "launch" ? 45_000 : 15_000);
        if (!appeared.ok) {
          return {
            content: [
              {
                type: "text",
                text: `Pane '#${targetId}' was dispatched but never painted.\n\n${paneTable()}`,
              },
            ],
            details: { id: targetId },
            isError: true,
          };
        }
        notes.push(`spawned pane #${targetId} in mother tab`);
        if (caption) notes.push(`caption → "${caption}"`);
        if (mode === "launch") startedInline = true;
      }

      if (piRunning) {
        const targetCwd = params.cwd;
        const sameCwd = !targetCwd || !meta?.cwd || meta.cwd === targetCwd;
        if (meta?.model === spec.id) {
          notes.push(`reused running Pi (${spec.label} already current)`);
        } else if (sameCwd) {
          // In-place switch: ~300 ms instead of a 6–10 s cold relaunch.
          await choab(["send", targetId, `/model ${spec.id}`]);
          await choab(["pane", "--id", targetId, "--model", spec.id]);
          notes.push(`switched model in place → ${spec.label} (${spec.id})`);
          await sleep(200);
        } else {
          // Pi cannot change directory inside a session, so this is the one
          // case that really needs a relaunch in the same pane.
          const cwdForRelaunch = targetCwd ?? meta?.cwd ?? ".";
          await choab(["send", targetId, "/quit"]);
          await sleep(350);
          await choab([
            "send",
            targetId,
            `cd ${shellQuote(cwdForRelaunch)} && ${envPrefix} pi --model ${shellQuote(spec.id)}`,
          ]);
          const relaunched = await waitForPainted(targetId, /Model scope|Pi v\d/, 45_000);
          notes.push(
            relaunched.ok
              ? `relaunched ${spec.label} in ${cwdForRelaunch}`
              : `relaunch sent to #${targetId} (welcome not mirrored)`,
          );
          await sleep(200);
        }
      } else if (!startedInline && mode === "launch") {
        if (params.height) {
          await choab([
            "pane",
            "--id",
            targetId,
            "--height",
            String(Math.trunc(params.height)),
            "--model",
            spec.id,
          ]);
        }
        const cd = params.cwd ? `cd ${shellQuote(params.cwd)} && ` : "";
        const launch = `${cd}${envPrefix} pi --model ${shellQuote(spec.id)}`;
        const typed = await choab(["send", targetId, launch]);
        if (!typed.ok) {
          return {
            content: [{ type: "text", text: failureText(`Could not start Pi in #${targetId}.`, typed) }],
            details: { id: targetId },
            isError: true,
          };
        }
        const up = await waitForPainted(
          targetId,
          /Model scope|Pi v\d/,
          45_000,
          /Error: Failed|command not found|No such file/,
        );
        if (!up.ok && /Error: Failed|command not found|No such file/.test(up.text)) {
          return {
            content: [
              {
                type: "text",
                text: `Pi failed to start in #${targetId} (${spec.label}). Last paint:\n\n${up.text.slice(-1200)}`,
              },
            ],
            details: { id: targetId, model: spec.id },
            isError: true,
          };
        }
        // Pi paints its welcome into an alternate screen the mirror may miss;
        // absence of the banner is not failure, the prompt still queues.
        notes.push(
          up.ok
            ? `launched ${spec.label} (${spec.id})`
            : `launched ${spec.label} (welcome not mirrored; prompt sent anyway)`,
        );
        await sleep(200);
      } else if (!startedInline && params.height) {
        await choab([
          "pane",
          "--id",
          targetId,
          "--height",
          String(Math.trunc(params.height)),
          "--model",
          spec.id,
        ]);
      }

      if (startedInline) {
        // Bounded probe for the record only: Pi reads the prompt from the PTY
        // whenever it is ready, so this never blocks delivery for long.
        const up = await waitForPainted(targetId, /Model scope|\/model|Pi v\d|Working/, 2_500);
        notes.push(
          up.ok
            ? `launched ${spec.label} (${spec.id})`
            : `launched ${spec.label} (welcome not mirrored; prompt queued)`,
        );
      }

      if (exists && caption) {
        const t = await choab(["title", targetId, caption]);
        if (t.ok) notes.push(`caption → "${caption}"`);
      }

      const hasBrainRouting = /\bbrain\s*=/.test(params.prompt) && /choab_report/.test(params.prompt);
      const taskLabel = params.task ?? targetId;
      const tabLabel = mother?.tabIndex ? `mother tab #${mother.tabIndex}` : "this mother tab";
      const deliveredPrompt = hasBrainRouting
        ? params.prompt
        : `${params.prompt.trim()} [choab: you are sub-agent #${targetId} in ${tabLabel}; always contact your creator brain #${creatorBrain} via choab_report(from="${targetId}", brain="${creatorBrain}", task="${taskLabel}", status="done|blocked|question", summary="...") — never target another tab's active brain]`;

      const beforeSend = snapshot(targetId);
      const sent = await choab(["send", targetId, deliveredPrompt]);
      if (!sent.ok) {
        return {
          content: [{ type: "text", text: failureText(`Could not send the task to #${targetId}.`, sent) }],
          details: { id: targetId },
          isError: true,
        };
      }
      const echo = await waitForEcho(targetId, params.prompt, beforeSend, 4000);
      const verification = await verifySubagentRunning(targetId, echo);
      if (verification.running) {
        // Automatically arm the live filesystem inbox watcher for this creator brain
        // so it can immediately sleep after dispatching and wake on reports.
        startInboxWatcher(creatorBrain, ctx?.ui);
      }
      return {
        content: [
          {
            type: "text",
            text:
              `#${targetId} ← ${spec.label} · task sent (${mode})${notes.length ? ` (${notes.join("; ")})` : ""}.\n` +
              `Delivery: ${echo.echoed ? "echoed in the pane" : echo.repainted ? "pane repainted (TUI accepted it)" : "no echo seen yet (Pi repaints lazily)"}.\n` +
              `Verification: ${verification.status}.\n` +
              `Creator brain: #${creatorBrain} (sub-agent instructed to call choab_report from=${targetId} brain=${creatorBrain}).\n` +
              `Sleep/Wake: live inbox watcher armed for #${creatorBrain}. Once all sub-agents are dispatched and verified, call choab_inbox(action="sleep") to go to sleep until reports wake you.\n` +
              `Lifecycle: when #${targetId} finishes and is no longer needed, close it with choab_send(id="${targetId}", close=true).`,
          },
        ],
        details: {
          id: targetId,
          alias: params.id,
          creatorBrain,
          model: spec.id,
          mode,
          notes,
          echoed: echo.echoed,
          verifiedRunning: verification.running,
          verifiedProcess: verification.process,
        },
        isError: !verification.running,
      };
    },
  });

  pi.registerTool({
    name: "choab_report",
    label: "Report Task Result to the Brain",
    description:
      "Finish a delegated task: write a JSON report to the team mailbox, stamp the pane caption and post a one-line notice to the brain pane. Call this as the last action of every sub-agent task (done, blocked or question).",
    promptSnippet: "Report a finished/blocked task to the brain (wakes it up)",
    promptGuidelines: [
      "Every sub-agent task must end with choab_report — it is how the creator brain learns the task finished without polling.",
      "Always contact the brain that created you (CHOAB_CREATOR_PANE / CHOAB_BRAIN_PANE / your mother tab's brain) — NEVER hard-code 'main' and NEVER contact another tab's active brain.",
      "Keep summary to one line; put test results and commit ids in artifacts; put decisions and open questions in details.",
      "On a blocker or a question, report status=blocked/question to your creator brain and stop; do not guess and do not start other tasks.",
      "Omit brain= (or pass your creator brain's pane id) so choab_report routes directly to the brain that created you in your mother tab.",
    ],
    parameters: Type.Object({
      from: Type.String({ description: "Your pane id, e.g. 'textDev'" }),
      task: Type.String({ description: "Task id, e.g. 'P1-textlayer'" }),
      status: Type.Union([Type.Literal("done"), Type.Literal("blocked"), Type.Literal("question")]),
      summary: Type.String({ description: "One line: what is now true" }),
      details: Type.Optional(Type.String({ description: "Decisions, open questions, next step" })),
      artifacts: Type.Optional(
        Type.String({ description: "Files, commits, test commands/results (one line)" }),
      ),
      brain: Type.Optional(
        Type.String({
          description:
            "Brain pane id (default: CHOAB_BRAIN_PANE, else the pane with role 'brain' from panes.json)",
        }),
      ),
      notify: Type.Optional(Type.Boolean({ description: "Post the one-line notice (default true)" })),
    }),
    async execute(_toolCallId, params): Promise<AgentToolResult<Record<string, unknown>>> {
      const fromId = resolvePaneId(params.from) ?? callerPaneId() ?? params.from;
      const brain = params.brain?.trim() || brainPaneTarget();
      const dir = reportsDir();
      const stamp = new Date().toISOString().replace(/[:.]/g, "-");
      const file = join(dir, `${stamp}-${safeName(params.task)}-${safeName(fromId)}.json`);
      const payload: Report = {
        task: params.task,
        from: fromId,
        to: brain,
        status: params.status,
        summary: params.summary,
        details: params.details,
        artifacts: params.artifacts,
        timestamp: Date.now(),
        file,
      };
      try {
        mkdirSync(dir, { recursive: true });
        const tmp = `${file}.tmp`;
        // 0o444 *before* the rename: the report is final the moment it appears,
        // so a stray shell redirection can no longer truncate it to 0 bytes.
        // (rename() only needs write access to the directories, so drainReports
        // can still move a read-only file into consumed/.)
        writeFileSync(tmp, JSON.stringify(payload, null, 2), { mode: 0o444 });
        chmodSync(tmp, 0o444);
        renameSync(tmp, file);
      } catch (e) {
        return {
          content: [
            {
              type: "text",
              text: `Could not write the report to ${file}: ${(e as Error).message}`,
            },
          ],
          details: { file },
          isError: true,
        };
      }

      const notes: string[] = [`report → ${file}`];
      const caption = `${params.task} · ${params.status}`;
      const titled = await choab(["title", fromId, caption]);
      if (titled.ok) notes.push(`caption → "${caption}"`);

      if (params.notify !== false) {
        if (isBrainWatcherAlive(brain)) {
          notes.push(`creator brain #${brain} live inbox watcher active — woken via mailbox`);
        } else {
          // Fallback for brains without a live fs.watch inbox watcher:
          // '::' instead of '->' so a shell redirection can never truncate the report file.
          const notice = `TEAM REPORT ${params.task} ${params.status} from ${fromId} :: ${file}`;
          if (!paneAcceptsAgentNotice(brain)) {
            notes.push(
              `brain #${brain} is not a Pi pane; notice skipped (report file is authoritative)`,
            );
          } else {
            const sent = await choab(["send", brain, notice]);
            if (!sent.ok) {
              notes.push(`brain notice failed (${sent.error || sent.stderr}); report file is still authoritative`);
            } else {
              notes.push(`brain #${brain} notified via PTY fallback`);
            }
          }
        }
      }

      return {
        content: [
          {
            type: "text",
            text: `Reported ${params.task} as ${params.status}.\n${notes.join("\n")}`,
          },
        ],
        details: { file, brain, status: params.status },
      };
    },
  });

  pi.registerTool({
    name: "choab_inbox",
    label: "Team Inbox — Brain Sleep & Wake",
    description:
      "Brain-side mailbox for sub-agent reports. action=sleep arms the live filesystem watcher and immediately puts the brain to sleep (terminating the turn with 0 polling) until a sub-agent report wakes it up automatically; action=watch arms the watcher without ending the turn; action=drain consumes pending reports now; action=list peeks; action=stop stops watching.",
    promptSnippet: "Go to sleep waiting for sub-agent reports (wakes automatically), or drain/list/stop inbox",
    promptGuidelines: [
      "After launching and verifying your sub-agent(s), call choab_inbox(action='sleep') to go to sleep immediately — do NOT poll with choab_read, sleep loops, or choab_panes. You will be woken up automatically with a [TEAM INBOX] user message the moment a sub-agent calls choab_report.",
      "After waking up and verifying/integrating a report, either dispatch the next task + call choab_inbox(action='sleep'), or close unneeded sub-agents with choab_send(id='<pane>', close=true) and call choab_inbox(action='stop') when all work is done.",
    ],
    parameters: Type.Object({
      action: Type.Union([
        Type.Literal("sleep"),
        Type.Literal("watch"),
        Type.Literal("drain"),
        Type.Literal("list"),
        Type.Literal("stop"),
      ]),
      pane: Type.Optional(
        Type.String({ description: "This (brain) pane id; reports addressed here wake this session" }),
      ),
    }),
    async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
      const brain = params.pane?.trim() || callerPaneId() || brainPaneTarget();
      if (params.action === "stop") {
        stopInboxWatcher();
        return { content: [{ type: "text", text: `Team inbox watcher stopped for #${brain}.` }], details: { brain, watching: false } };
      }
      if (params.action === "list") {
        const reports = pendingReports(brain);
        return {
          content: [
            {
              type: "text",
              text: reports.length
                ? reports.map(formatReport).join("\n\n")
                : `No pending reports for #${brain} in ${reportsDir()}.`,
            },
          ],
          details: { brain, count: reports.length },
        };
      }
      if (params.action === "watch" || params.action === "sleep") {
        startInboxWatcher(brain, ctx?.ui);
      }
      const drained = drainReports(brain);
      if (params.action === "sleep" && drained.count === 0) {
        setInboxStatus(`💤 sleeping · waiting for sub-agents (#${brain})`);
        return {
          content: [
            {
              type: "text",
              text: `Brain #${brain} is now sleeping and waiting for sub-agent reports in ${reportsDir()}. Pi will automatically wake you and start a new turn the moment a report arrives.`,
            },
          ],
          details: { brain, watching: true, sleeping: true, count: 0 },
          terminate: true,
        };
      }
      return {
        content: [
          {
            type: "text",
            text:
              (params.action === "watch" || params.action === "sleep"
                ? `Watching team inbox for #${brain}; incoming reports will wake this session automatically.\n\n`
                : "") +
              (drained.text ||
                `No pending reports for #${brain}. Call choab_inbox(action="sleep") (or end your turn) to sleep until a report arrives.`),
          },
        ],
        details: { brain, watching: inboxWatch === brain, sleeping: false, count: drained.count },
      };
    },
  });

  pi.registerTool({
    name: "choab_models",
    label: "Inspect Scored Models (Price vs. Efficacy), Routing & Memory",
    description:
      "List available Pi models with their Price-vs-Efficacy scores (efficacy %, value %, $in/$out per 1M tokens, best task fit), configure persistent task-to-model routing or custom model scores, toggle Brain/Terminals-Only mode, and read/write persistent memory.",
    promptSnippet:
      "Inspect available models with Price-vs-Efficacy scores, configure routing/scores, workspace mode, and agent memory",
    promptGuidelines: [
      "Call choab_models(action='scores') (or allModels=true) whenever you need the full live catalog of available models with their efficacy %, value %, and $in/$out pricing to optimize sub-agent model choice.",
    ],
    parameters: Type.Object({
      action: Type.Optional(
        Type.Union([
          Type.Literal("list"),
          Type.Literal("scores"),
          Type.Literal("set-score"),
          Type.Literal("remove-score"),
          Type.Literal("set-role"),
          Type.Literal("set-rule"),
          Type.Literal("remove-rule"),
          Type.Literal("resolve"),
          Type.Literal("workspace-mode"),
          Type.Literal("layouts"),
          Type.Literal("layouts-path"),
          Type.Literal("open-layout"),
          Type.Literal("close-layout"),
          Type.Literal("delete-layout"),
          Type.Literal("memory-get"),
          Type.Literal("memory-set"),
          Type.Literal("memory-list"),
        ]),
      ),
      allModels: Type.Optional(
        Type.Boolean({ description: "For action='list'/'scores': include all discovered models instead of top 24" }),
      ),
      role: Type.Optional(
        Type.String({
          description:
            "Role or pattern: 'mode' | 'fast' | 'ui' | 'reasoning' | 'review' | 'default' | keyword pattern",
        }),
      ),
      model: Type.Optional(
        Type.String({
          description: "Model ID or alias (e.g. 'auto', 'pi-default', 'deepseek', 'muse', 'argon', or full Pi model ID)",
        }),
      ),
      efficacy: Type.Optional(
        Type.Number({ description: "For action='set-score': capability efficacy score 1-100" }),
      ),
      inputCost: Type.Optional(
        Type.Number({ description: "For action='set-score': USD per 1M input tokens" }),
      ),
      outputCost: Type.Optional(
        Type.Number({ description: "For action='set-score': USD per 1M output tokens" }),
      ),
      bestFor: Type.Optional(
        Type.String({ description: "For action='set-score': short description of ideal task types" }),
      ),
      task: Type.Optional(Type.String({ description: "Task description for action='resolve'" })),
      pane: Type.Optional(Type.String({ description: "Pane ID for action='resolve'" })),
      brain: Type.Optional(
        Type.Boolean({
          description: "For action='workspace-mode': false = Terminals Only (No Brain), true = Brain + Sub-Agents",
        }),
      ),
      key: Type.Optional(Type.String({ description: "Memory key for memory-get / memory-set" })),
      value: Type.Optional(Type.String({ description: "Memory value for memory-set" })),
    }),
    async execute(_toolCallId, params): Promise<AgentToolResult<Record<string, unknown>>> {
      const action = params.action ?? "list";
      if (action === "set-score" && params.model) {
        const args = ["model", "score", params.model, String(Math.trunc(params.efficacy ?? 85))];
        if (params.inputCost !== undefined) args.push(String(params.inputCost));
        if (params.outputCost !== undefined) args.push(String(params.outputCost));
        if (params.bestFor) args.push(params.bestFor);
        const r = await choab(args);
        return {
          content: [{ type: "text", text: r.stdout || `Updated score for ${params.model}` }],
          details: { model: params.model, efficacy: params.efficacy },
        };
      }
      if (action === "remove-score" && params.model) {
        const r = await choab(["model", "unscore", params.model]);
        return {
          content: [{ type: "text", text: r.stdout || `Removed score override for ${params.model}` }],
          details: { model: params.model },
        };
      }
      if (action === "scores") {
        const args = params.allModels ? ["models", "--all"] : ["models"];
        const r = await choab(args);
        return {
          content: [{ type: "text", text: r.stdout || "Could not query scored models." }],
          details: { allModels: Boolean(params.allModels) },
        };
      }
      if (action === "layouts-path") {
        const r = await choab(["layouts", "path"]);
        return {
          content: [{ type: "text", text: r.stdout || "~/.config/choab-terminal/layouts" }],
          details: {},
        };
      }
      if (action === "delete-layout" && (params.key || params.value)) {
        const target = (params.key || params.value || "").trim();
        const r = await choab(["layouts", "delete", target]);
        return {
          content: [{ type: "text", text: r.stdout || r.stderr || `Deleted layout '${target}'.` }],
          details: { layout: target },
          isError: !r.ok,
        };
      }
      if (action === "workspace-mode") {
        const flag = params.brain ? "--brain" : "--no-brain";
        const r = await choab([flag]);
        return {
          content: [{ type: "text", text: r.stdout || `Workspace mode updated (${flag}).` }],
          details: { brain: Boolean(params.brain) },
        };
      }
      if (action === "layouts") {
        const r = await choab(["layouts", "list"]);
        return {
          content: [{ type: "text", text: r.stdout || "No layouts found." }],
          details: {},
        };
      }
      if (action === "open-layout" && (params.key || params.value)) {
        const target = (params.key || params.value || "").trim();
        const r = await choab(["layouts", "open", target]);
        return {
          content: [{ type: "text", text: r.stdout || r.stderr || `Opened layout '${target}'.` }],
          details: { layout: target },
          isError: !r.ok,
        };
      }
      if (action === "close-layout" && (params.key || params.value)) {
        const target = (params.key || params.value || "").trim();
        const r = await choab(["layouts", "close", target]);
        return {
          content: [{ type: "text", text: r.stdout || r.stderr || `Closed layout '${target}'.` }],
          details: { layout: target },
          isError: !r.ok,
        };
      }
      if (action === "set-role" && params.role && params.model) {
        const r = await choab(["model", "set", params.role, params.model]);
        return {
          content: [{ type: "text", text: r.stdout || `Set ${params.role} -> ${params.model}` }],
          details: { role: params.role, model: params.model },
        };
      }
      if (action === "set-rule" && params.role && params.model) {
        const r = await choab(["model", "rule", params.role, params.model]);
        return {
          content: [{ type: "text", text: r.stdout || `Saved rule ${params.role} -> ${params.model}` }],
          details: { pattern: params.role, model: params.model },
        };
      }
      if (action === "remove-rule" && params.role) {
        const r = await choab(["model", "unrule", params.role]);
        return {
          content: [{ type: "text", text: r.stdout || `Removed rule ${params.role}` }],
          details: { pattern: params.role },
        };
      }
      if (action === "resolve") {
        const spec = await resolveAgentModelDynamic(
          params.model,
          params.task ?? "",
          params.pane ?? "",
        );
        return {
          content: [
            {
              type: "text",
              text: `Resolved model: ${spec.id} (${spec.label})\nCategory: ${spec.category}\nReason: ${spec.reason}`,
            },
          ],
          details: spec,
        };
      }
      if (action === "memory-list") {
        const r = await choab(["memory", "list"]);
        return {
          content: [{ type: "text", text: r.stdout || "{}" }],
          details: {},
        };
      }
      if (action === "memory-get" && params.key) {
        const r = await choab(["memory", "get", params.key]);
        return {
          content: [{ type: "text", text: r.stdout || "(none)" }],
          details: { key: params.key },
        };
      }
      if (action === "memory-set" && params.key) {
        const r = await choab(["memory", "set", params.key, params.value ?? ""]);
        return {
          content: [{ type: "text", text: r.stdout || `Saved ${params.key}` }],
          details: { key: params.key, value: params.value },
        };
      }
      const r = await choab(params.allModels ? ["models", "--all"] : ["models"]);
      return {
        content: [{ type: "text", text: r.stdout || "Could not query models." }],
        details: {},
      };
    },
  });

  // Brain sleep/wake lifecycle hooks:
  // - Track busy vs idle (`agent_start` / `agent_settled`)
  // - Wake immediately via `fs.watch` + `pi.sendUserMessage(..., { deliverAs: "followUp" })`
  //   when idle, or flush queued reports at `agent_settled` when busy
  // - Clean up `fs.watch`, fallback timer, and PID file on `session_shutdown`.
  pi.on("agent_start", async (_event, ctx) => {
    lastUi = ctx.ui;
    agentBusy = true;
  });

  pi.on("agent_settled", async (_event, ctx) => {
    lastUi = ctx.ui;
    agentBusy = false;
    if (!inboxWatch) return;
    if (!deliverPendingIfIdle("arrived while busy")) {
      setInboxStatus(`💤 sleeping · waiting for sub-agents (#${inboxWatch})`);
    }
  });

  pi.on("session_start", async (_event, ctx) => {
    lastUi = ctx.ui;
    agentBusy = false;
    if (!inboxWatch) return;
    deliverPendingIfIdle("pending on session start");
  });

  pi.on("session_shutdown", async () => {
    stopInboxWatcher();
  });

  pi.registerCommand("choab", {
    description: "Send text to a Choab Terminal pane: /choab <id> <text>",
    handler: async (args, ctx) => {
      const [id, ...rest] = (args || "").trim().split(/\s+/);
      if (!id) {
        ctx.ui.notify(paneTable(), "info");
        return;
      }
      const text = rest.join(" ");
      if (!text) {
        ctx.ui.notify(`Usage: /choab <pane-id> <text>`, "warning");
        return;
      }
      const r = await choab(["send", id, text]);
      ctx.ui.notify(
        r.ok ? `Sent to #${id}: ${text}` : failureText(`Failed to send to #${id}.`, r),
        r.ok ? "info" : "error",
      );
    },
  });
}
