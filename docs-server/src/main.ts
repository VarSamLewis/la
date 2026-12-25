import * as duckdb from "@duckdb/duckdb-wasm";
import DOMPurify from "dompurify";
import { marked } from "marked";
import duckdbWasmMvp from "@duckdb/duckdb-wasm/dist/duckdb-mvp.wasm?url";
import duckdbWorkerMvp from "@duckdb/duckdb-wasm/dist/duckdb-browser-mvp.worker.js?url";
import "./style.css";

type DocEntry = { path: string; title: string; content: string };
type DuckRow = Record<string, unknown>;

const markdownFiles = import.meta.glob<string>([
  "../../docs/**/*.md",
  "!../../docs/internal/**/*.md",
], {
  query: "?raw",
  import: "default",
  eager: true,
});
const docs: DocEntry[] = Object.entries(markdownFiles)
  .map(([file, content]) => ({
    path: file.replace(/^.*\/docs\//, ""),
    title: titleFrom(content, file),
    content,
  }))
  .sort((a, b) => a.path.localeCompare(b.path));

const nav = element<HTMLElement>("doc-nav");
const content = element<HTMLElement>("doc-content");
const search = element<HTMLInputElement>("doc-search");
const sqlInput = element<HTMLTextAreaElement>("sql-input");
const runButton = element<HTMLButtonElement>("run-query");
const dbStatus = element<HTMLElement>("db-status");
const output = element<HTMLElement>("query-output");
const resultCount = element<HTMLElement>("result-count");
const defaultQuery = sqlInput.value;
let connection: duckdb.AsyncDuckDBConnection | undefined;

function element<T extends HTMLElement>(id: string): T {
  const found = document.getElementById(id);
  if (!found) throw new Error(`Missing page element #${id}`);
  return found as T;
}

function titleFrom(markdown: string, fallback: string): string {
  return markdown.match(/^#\s+(.+)$/m)?.[1] ?? fallback.split("/").at(-1) ?? fallback;
}

function pageHref(path: string): string {
  return `#${encodeURIComponent(path)}`;
}

function targetFromHref(href: string, source: string): string | undefined {
  if (/^(https?:|mailto:|#)/i.test(href)) return undefined;
  const path = href.split("#")[0];
  if (!path) return undefined;
  const base = new URL(`https://la.docs/${source}`);
  const resolved = new URL(path, base).pathname.replace(/^\//, "");
  return docs.find((doc) => doc.path === resolved)?.path;
}

function makeRenderer(source: string): typeof marked {
  const renderer = new marked.Renderer();
  renderer.link = ({ href, title, text }) => {
    if (href.startsWith("#")) {
      return `<a href="#${encodeURIComponent(source)}%23${encodeURIComponent(href.slice(1))}">${text}</a>`;
    }
    const localTarget = targetFromHref(href, source);
    const fragment = href.split("#")[1];
    const safeHref = localTarget
      ? `${pageHref(localTarget)}${fragment ? `%23${encodeURIComponent(fragment)}` : ""}`
      : href;
    const attrs = localTarget ? "" : ' target="_blank" rel="noreferrer"';
    const titleAttr = title ? ` title="${escapeAttribute(title)}"` : "";
    return `<a href="${escapeAttribute(safeHref)}"${titleAttr}${attrs}>${text}</a>`;
  };
  marked.setOptions({ gfm: true, breaks: false, renderer });
  return marked;
}

function escapeAttribute(value: string): string {
  return value.replace(/[&<>"']/g, (char) => ({
    "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
  })[char]!);
}

function renderNav(filter = ""): void {
  const normalized = filter.trim().toLowerCase();
  const visible = docs.filter((doc) => `${doc.title} ${doc.path}`.toLowerCase().includes(normalized));
  const groups = [
    ["Start here", ["index.md"]],
    ["Tutorials", visible.filter((doc) => doc.path.startsWith("tutorial/")).map((doc) => doc.path)],
    ["How-to guides", visible.filter((doc) => doc.path.startsWith("how-to/")).map((doc) => doc.path)],
    ["Explanation", visible.filter((doc) => doc.path.startsWith("explanation/")).map((doc) => doc.path)],
    ["Reference", visible.filter((doc) => doc.path.startsWith("reference/")).map((doc) => doc.path)],
  ] as const;
  nav.innerHTML = groups.map(([label, paths]) => {
    const entries = paths.map((path) => visible.find((doc) => doc.path === path)).filter((doc): doc is DocEntry => !!doc);
    if (!entries.length) return "";
    return `<section class="nav-group"><h2>${label}</h2>${entries.map((doc) => `<a class="nav-link${location.hash === pageHref(doc.path) ? " active" : ""}" href="${pageHref(doc.path)}">${escapeAttribute(doc.title)}</a>`).join("")}</section>`;
  }).join("");
}

function showDoc(path: string): void {
  const doc = docs.find((entry) => entry.path === path) ?? docs.find((entry) => entry.path === "index.md") ?? docs[0];
  if (!doc) return;
  content.innerHTML = DOMPurify.sanitize(makeRenderer(doc.path).parse(doc.content) as string);
  document.title = `${doc.title} — La Docs`;
  renderNav(search.value);
  content.focus({ preventScroll: true });
}

function navigateFromHash(): void {
  const route = decodeURIComponent(location.hash.slice(1));
  const [path, anchor] = route.split("#", 2);
  const destination = path || "index.md";
  showDoc(destination);
  if (anchor) requestAnimationFrame(() => document.getElementById(anchor)?.scrollIntoView());
}

async function initDuckDB(): Promise<void> {
  try {
    const bundles: duckdb.DuckDBBundles = {
      mvp: { mainModule: duckdbWasmMvp, mainWorker: duckdbWorkerMvp },
    };
    const bundle = await duckdb.selectBundle(bundles);
    const worker = new Worker(bundle.mainWorker!);
    const db = new duckdb.AsyncDuckDB(new duckdb.ConsoleLogger(), worker);
    await db.instantiate(bundle.mainModule, bundle.pthreadWorker);
    connection = await db.connect();
    await connection.query("CREATE TABLE CUSTOMER (CUSTOMER_ID INTEGER, NAME VARCHAR)");
    await connection.query(`INSERT INTO CUSTOMER VALUES
      (1, 'Ada'),
      (2, 'Linus'),
      (3, 'Mina')`);
    await connection.query("CREATE TABLE SALES (SALE_ID INTEGER, CUSTOMER_ID INTEGER, AMOUNT DECIMAL(10, 2))");
    await connection.query(`INSERT INTO SALES VALUES
      (1, 1, 18.50),
      (2, 1, 42.00),
      (3, 2, 23.00)`);
    dbStatus.classList.add("ready");
    dbStatus.innerHTML = "<i></i>Ready";
    runButton.disabled = false;
    output.innerHTML = '<p class="muted">Sample sales data is ready. Run the query to see results.</p>';
    await runQuery();
  } catch (error) {
    dbStatus.classList.add("error");
    dbStatus.innerHTML = "<i></i>Unavailable";
    output.innerHTML = `<p class="error-message">DuckDB could not start: ${escapeAttribute(String(error))}</p>`;
  }
}

async function runQuery(): Promise<void> {
  if (!connection) return;
  runButton.disabled = true;
  runButton.classList.add("busy");
  output.innerHTML = '<p class="muted">Running query…</p>';
  try {
    const table = await connection.query(sqlInput.value);
    const rows = table.toArray().map((row) => (typeof row.toJSON === "function" ? row.toJSON() : row)) as DuckRow[];
    resultCount.textContent = `${rows.length} row${rows.length === 1 ? "" : "s"}`;
    if (!rows.length) {
      output.innerHTML = '<p class="muted">Query completed with no rows.</p>';
    } else {
      const columns = table.schema.fields.map((field) => field.name);
      output.innerHTML = `<div class="table-scroll"><table><thead><tr>${columns.map((col) => `<th>${escapeAttribute(col)}</th>`).join("")}</tr></thead><tbody>${rows.map((row) => `<tr>${columns.map((col) => `<td>${escapeAttribute(formatValue(row[col]))}</td>`).join("")}</tr>`).join("")}</tbody></table></div>`;
    }
  } catch (error) {
    resultCount.textContent = "";
    output.innerHTML = `<pre class="query-error">${escapeAttribute(String(error))}</pre>`;
  } finally {
    runButton.disabled = false;
    runButton.classList.remove("busy");
  }
}

function formatValue(value: unknown): string {
  if (value === null || value === undefined) return "NULL";
  if (typeof value === "bigint") return value.toString();
  if (typeof value === "object") return JSON.stringify(value);
  return String(value);
}

search.addEventListener("input", () => renderNav(search.value));
runButton.addEventListener("click", () => void runQuery());
element<HTMLButtonElement>("reset-query").addEventListener("click", () => {
  sqlInput.value = defaultQuery;
  void runQuery();
});
sqlInput.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
    event.preventDefault();
    void runQuery();
  }
});
window.addEventListener("hashchange", navigateFromHash);

renderNav();
navigateFromHash();
void initDuckDB();
