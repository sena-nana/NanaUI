import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const repo = path.resolve(root, "..");
const skip = new Set(["node_modules", ".vitepress", "dist", "cache"]);
let failed = false;

function fail(message) {
  console.error(message);
  failed = true;
}

function markdownFiles(dir, out = []) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (skip.has(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) markdownFiles(full, out);
    else if (entry.name.endsWith(".md")) out.push(full);
  }
  return out;
}

function checkPair(left, right, label) {
  const leftExists = fs.existsSync(left);
  const rightExists = fs.existsSync(right);
  if (!leftExists || !rightExists) {
    const missing = !leftExists ? left : right;
    fail(`${label}: missing ${path.relative(repo, missing)}`);
  }
}

function checkRelativeLinks(file) {
  const text = fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  for (const match of text.matchAll(/(?<!!)\[[^\]]+\]\(([^)]+)\)/g)) {
    let target = match[1].trim();
    if (target.startsWith("<") && target.endsWith(">")) target = target.slice(1, -1);
    target = target.split("#")[0];
    if (!target || /^[a-z][a-z0-9+.-]*:/i.test(target) || target.startsWith("//") || target.startsWith("/")) {
      continue;
    }
    const resolved = path.resolve(path.dirname(file), decodeURIComponent(target));
    if (!fs.existsSync(resolved)) {
      fail(`${path.relative(repo, file)}: missing relative link target ${match[1]}`);
    }
  }
}

function checkSourcePaths(file) {
  const text = fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  for (const match of text.matchAll(/crates\/[A-Za-z0-9_.\-\/]+\.(?:rs|toml)/g)) {
    if (!fs.existsSync(path.join(repo, match[0]))) {
      fail(`${path.relative(repo, file)}: source path does not exist: ${match[0]}`);
    }
  }
}

function outsideFences(text) {
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  let fence = null;
  const out = [];
  for (const line of lines) {
    const match = line.match(/^\s*(`{3,}|~{3,})/);
    if (match) {
      const marker = match[1][0];
      if (!fence) fence = { marker, length: match[1].length };
      else if (marker === fence.marker && match[1].length >= fence.length) fence = null;
      out.push("");
      continue;
    }
    out.push(fence ? "" : line);
  }
  return out;
}

const blockPattern = /^:::api[ \t]*\n([\s\S]*?)^:::[ \t]*$/gm;
const viewFence = /^```rust view[ \t]*$/gm;
const rustFence = /^```rust rust[ \t]*$/gm;
const localeFiles = markdownFiles(root);
for (const file of localeFiles) {
  checkRelativeLinks(file);
  checkSourcePaths(file);
}

// Every localized docs page must exist in the other language tree. The root
// index maps to en/index.md; all other pages share the same relative path.
for (const file of localeFiles) {
  const relative = path.relative(root, file).split(path.sep).join("/");
  if (relative.startsWith("en/")) {
    const mirror = path.join(root, relative.slice(3));
    if (!fs.existsSync(mirror)) fail(`docs/en: missing Chinese mirror for ${relative}`);
  } else {
    const mirror = path.join(root, "en", relative);
    if (!fs.existsSync(mirror)) fail(`docs: missing English mirror for ${relative}`);
  }
}

const rootReadme = path.join(repo, "README.md");
const zhRootReadme = path.join(repo, "README.zh-CN.md");
checkPair(rootReadme, zhRootReadme, "root README");
for (const entry of fs.readdirSync(path.join(repo, "crates"), { withFileTypes: true })) {
  if (!entry.isDirectory()) continue;
  const dir = path.join(repo, "crates", entry.name);
  const readme = path.join(dir, "README.md");
  const zhReadme = path.join(dir, "README.zh-CN.md");
  checkPair(readme, zhReadme, `crate ${entry.name}`);
  if (fs.existsSync(readme)) checkRelativeLinks(readme);
  if (fs.existsSync(zhReadme)) checkRelativeLinks(zhReadme);
}
checkRelativeLinks(rootReadme);
checkRelativeLinks(zhRootReadme);
const wgpuReadme = path.join(repo, "third_party/wgpu/README.md");
const zhWgpuReadme = path.join(repo, "third_party/wgpu/README.zh-CN.md");
checkPair(wgpuReadme, zhWgpuReadme, "vendored wgpu README");
checkRelativeLinks(wgpuReadme);
checkRelativeLinks(zhWgpuReadme);
const accesskitReadme = path.join(repo, "third_party/accesskit/README.md");
const zhAccesskitReadme = path.join(repo, "third_party/accesskit/README.zh-CN.md");
checkPair(accesskitReadme, zhAccesskitReadme, "vendored accesskit README");
checkRelativeLinks(accesskitReadme);
checkRelativeLinks(zhAccesskitReadme);
for (const relative of [
  "examples/component-gallery/snapshots/README.md",
  "examples/web-output-bridge/README.md",
  "perf/README.md",
  "perf/micro/README.md",
  "perf/sched_trace/README.md",
  "platform/android/README.md",
  "scripts/baselines/README.md",
]) {
  const file = path.join(repo, relative);
  if (fs.existsSync(file)) checkRelativeLinks(file);
}

const crateDirectories = fs
  .readdirSync(path.join(repo, "crates"), { withFileTypes: true })
  .filter((entry) => entry.isDirectory())
  .map((entry) => entry.name)
  .sort();
const crateCount = crateDirectories.length;
const readCount = (file, pattern, label) => {
  const match = fs.readFileSync(file, "utf8").match(pattern);
  if (!match) fail(`${path.relative(repo, file)}: missing ${label}`);
  else if (Number(match[1]) !== crateCount) {
    fail(`${path.relative(repo, file)}: ${label} says ${match[1]}, expected ${crateCount}`);
  }
};
readCount(rootReadme, /All (\d+) crates under `crates\/`/, "crate count");
readCount(zhRootReadme, /全部 (\d+) 个 crate/, "crate count");
readCount(path.join(root, "learn/coverage-matrix.md"), /全部 \*\*(\d+)\*\* 个 crate/, "crate count");
readCount(path.join(root, "en/learn/coverage-matrix.md"), /for all \*\*(\d+)\*\* crates/, "crate count");

for (const [file, pattern] of [
  [rootReadme, /<summary><b>All (\d+) crates by architectural layer<\/b><\/summary>/],
  [zhRootReadme, /<summary><b>按架构分层查看全部 (\d+) 个 crate<\/b><\/summary>/],
]) {
  const text = fs.readFileSync(file, "utf8");
  const listed = new Set([...text.matchAll(/\[`(nana-[a-z0-9-]+)`\]\(crates\/[a-z0-9-]+\)/g)].map((match) => match[1]));
  const missing = crateDirectories.filter((name) => !listed.has(name));
  const extra = [...listed].filter((name) => !crateDirectories.includes(name));
  if (missing.length || extra.length) {
    fail(`${path.relative(repo, file)}: crate table differs from crates/ (missing=${missing.join(",") || "-"}, extra=${extra.join(",") || "-"})`);
  }
  const title = text.match(pattern);
  if (!title || Number(title[1]) !== crateCount) {
    fail(`${path.relative(repo, file)}: crate table title must say ${crateCount}`);
  }
}

// Keep both component indexes complete and make a missing sidebar entry fail
// before VitePress silently ships an unreachable page.
const componentDir = path.join(root, "components");
const componentIndexes = [path.join(componentDir, "index.md"), path.join(root, "en/components/index.md")];
const componentCount = fs
  .readdirSync(componentDir)
  .filter((name) => name.endsWith(".md") && name !== "index.md").length;
for (const [index, pattern] of [
  [componentIndexes[0], /这一页按族列出 \*\*(\d+) 个内置控件与组合视图\*\*/],
  [componentIndexes[1], /This page lists the \*\*(\d+) built-in controls and composed views\*\*/],
]) {
  const match = fs.readFileSync(index, "utf8").match(pattern);
  if (!match || Number(match[1]) !== componentCount) {
    fail(`${path.relative(root, index)}: component count must be ${componentCount}`);
  }
}
for (const file of localeFiles.filter((file) => path.dirname(file) === componentDir || path.dirname(file) === path.join(root, "en/components"))) {
  if (path.basename(file) === "index.md") continue;
  const slug = path.basename(file, ".md");
  for (const index of componentIndexes) {
    if (!fs.readFileSync(index, "utf8").includes(`](./${slug}.md)`)) {
      fail(`${path.relative(root, index)}: missing component link ${slug}`);
    }
  }
  const config = fs.readFileSync(path.join(root, ".vitepress/config.ts"), "utf8");
  if (!config.includes(`link: "/components/${slug}"`)) {
    fail(`.vitepress/config.ts: missing component sidebar link ${slug}`);
  }
}

// The home page repeats the public crate and component counts. Derive both
// numbers from the repository so a new crate or component cannot leave a
// stale marketing claim behind.
const homePath = path.join(root, ".vitepress/theme/Home.vue");
const home = fs.readFileSync(homePath, "utf8");
for (const [needle, label] of [
  [`${crateCount}-crate`, "English crate count"],
  [`${crateCount} 个 crate`, "Chinese crate count"],
  [`${componentCount} built-in controls`, "English component count"],
  [`${componentCount} 个内置控件`, "Chinese component count"],
  [`${componentCount} Components`, "English component card"],
  [`${componentCount} 个内置控件`, "Chinese component card"],
]) {
  if (!home.includes(needle)) {
    fail(`${path.relative(repo, homePath)}: missing current ${label} (${needle})`);
  }
}

// Every published page must be reachable from the module-oriented sidebar
// that replaces the old split between Architecture and Architecture Learn.
const config = fs.readFileSync(path.join(root, ".vitepress/config.ts"), "utf8");
for (const file of localeFiles) {
  const relative = path.relative(root, file).split(path.sep).join("/");
  if (relative === "index.md" || relative.startsWith("en/") || relative === "components/index.md") {
    continue;
  }
  const route = "/" + relative.replace(/\.md$/, "").replace(/(^|\/)index$/, "$1");
  if (!config.includes(`link: "${route}"`)) {
    fail(`${path.relative(root, file)}: page is not linked from .vitepress/config.ts (${route})`);
  }
}

// Skill links are consumed from the repository root rather than VitePress, so
// validate their local targets and frontmatter here.
const skillsDir = path.join(repo, ".agents/skills");
for (const entry of fs.readdirSync(skillsDir, { withFileTypes: true })) {
  if (!entry.isDirectory()) continue;
  const skill = path.join(skillsDir, entry.name, "SKILL.md");
  if (!fs.existsSync(skill)) {
    fail(`.agents/skills/${entry.name}: missing SKILL.md`);
    continue;
  }
  const text = fs.readFileSync(skill, "utf8").replace(/\r\n/g, "\n");
  const frontmatter = text.match(/^---\n([\s\S]*?)\n---\n/);
  if (!frontmatter || !frontmatter[1].includes(`name: ${entry.name}`)) {
    fail(`.agents/skills/${entry.name}/SKILL.md: frontmatter name must match directory`);
  }
  for (const match of text.matchAll(/\[[^\]]+\]\(([^)]+)\)/g)) {
    const target = match[1].split("#")[0];
    if (!target || /^[a-z]+:/i.test(target)) continue;
    const resolved = path.resolve(path.dirname(skill), target);
    if (!fs.existsSync(resolved)) {
      fail(`.agents/skills/${entry.name}/SKILL.md: missing link target ${target}`);
    }
  }
}

function hasEscapedBacktickOutsideInlineCode(line) {
  let delimiter = 0;
  for (let index = 0; index < line.length;) {
    if (line[index] !== "`") {
      index += 1;
      continue;
    }
    let run = 1;
    while (line[index + run] === "`") run += 1;
    if (delimiter === 0) {
      if (index > 0 && line[index - 1] === "\\") return true;
      delimiter = run;
    } else if (run === delimiter) {
      delimiter = 0;
    }
    index += run;
  }
  return false;
}

// Escaped backticks outside fenced code render as literal backslashes in
// Markdown. Code examples that mention backticks use double-backtick spans.
for (const file of [...localeFiles, path.join(repo, "AGENTS.md")]) {
  const lines = outsideFences(fs.readFileSync(file, "utf8"));
  lines.forEach((line, index) => {
    if (hasEscapedBacktickOutsideInlineCode(line)) {
      fail(`${path.relative(repo, file)}:${index + 1}: escaped backtick outside a code fence`);
    }
  });
}

for (const file of localeFiles) {
  const text = fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  const blocks = [...text.matchAll(blockPattern)];
  let rest = text;
  for (const block of blocks) rest = rest.replace(block[0], "");
  if (/^```rust (?:view|rust)[ \t]*$/m.test(rest)) {
    fail(`${path.relative(root, file)}: rust view/rust fence outside :::api`);
  }
  blocks.forEach((block, index) => {
    const body = block[1];
    const view = (body.match(viewFence) || []).length;
    const rust = (body.match(rustFence) || []).length;
    if (view !== 1 || rust !== 1) {
      fail(
        `${path.relative(root, file)}: :::api #${index + 1} has view=${view} rust=${rust}`,
      );
    }
  });
}

// Architecture, module, and component pages carry their execution model as
// Mermaid. Enforce that coverage here; the VitePress build and browser smoke
// test validate rendering syntax.
const mermaidFence = /^```mermaid[ \t]*\n([\s\S]*?)^```[ \t]*$/gm;
for (const file of localeFiles) {
  const relative = path.relative(root, file).split(path.sep).join("/");
  const text = fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  const diagrams = [...text.matchAll(mermaidFence)];
  if (
    (relative.startsWith("learn/") ||
      relative.startsWith("en/learn/") ||
      relative.startsWith("architecture/") ||
      relative.startsWith("en/architecture/")) &&
    diagrams.length === 0
  ) {
    fail(`${path.relative(repo, file)}: module and architecture pages need a Mermaid diagram`);
  }
  if (
    (path.dirname(file) === componentDir || path.dirname(file) === path.join(root, "en/components")) &&
    path.basename(file) !== "index.md"
  ) {
    const expected = relative.startsWith("en/") ? "## How it works" : "## 工作逻辑";
    if (!text.includes(expected)) fail(`${path.relative(repo, file)}: missing ${expected}`);
    if (diagrams.length === 0) fail(`${path.relative(repo, file)}: component page needs a Mermaid diagram`);
  }
}

if (failed) process.exit(1);
