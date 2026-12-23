// SPDX-License-Identifier: AGPL-3.0-only
// Sends iPhone jobs again that never got a Mac (.github/workflows/iphone-queue.yml).
// GitHub has few free Macs: a job that waits too long is cancelled before its
// first step and leaves one sentence. Only such jobs start again – a job that
// ran and failed has found something, and stays for a person to repair.
// Looks at open pull requests (`ios`, needed for the merge), then at main
// (`ios`, `iphone`), each at its newest state: older ones are overtaken.
//   GITHUB_TOKEN=… node scripts/iphone-queue.mjs [--dry | --json]
// --dry shows what a round would do, --json prints the list; both send nothing.
import { appendFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

export const JOBS = ["ios", "iphone"], NO_MAC = "not acquired by Runner";
// So many may wait for a Mac at once, and so often one job starts again (GitHub ends at 50).
export const WAITING = 2, TRIES = 40;

/** One word for a job: waiting, running, passed, no-mac, stopped (by hand), broken. */
export function stateOf(job, notes = []) {
  if (job.status === "in_progress") return "running";
  if (job.status !== "completed") return "waiting";
  if (job.conclusion === "success") return "passed";
  if (notes.some((n) => n.includes(NO_MAC))) return "no-mac";
  return job.conclusion === "cancelled" ? "stopped" : "broken";
}

/** The jobs to send now: in the order of the list, as many as there is room for. */
export function toSend(list, room = WAITING) {
  const free = room - list.filter((x) => x.state === "waiting").length;
  return list.filter((x) => x.state === "no-mac" && x.tries < TRIES).slice(0, Math.max(0, free));
}

const SAYS = {
  waiting: "waits for a Mac", running: "runs on a Mac", passed: "✓ passed", "no-mac": "no Mac was free",
  stopped: "stopped by hand", broken: "✗ failed on the Mac: needs repair",
};
export function table(list, sent) {
  const open = list.filter((x) => x.state !== "passed").length;
  return [`### iPhone jobs: ${open ? `${open} of ${list.length} not through yet` : "all through"}`, "", "| For | Job | State | Try |", "|---|---|---|---|",
    ...list.map((x) => `| ${x.where.replace(/[|<>\r\n]/g, " ")} | [${x.name}](${x.url}) | ${sent.includes(x) ? "sent again" : SAYS[x.state]} | ${x.tries} |`), ""].join("\n");
}

async function main() {
  const repo = process.env.GITHUB_REPOSITORY ?? "CapitaMoney/capita-money", dry = process.argv.includes("--dry");
  const api = async (path, method = "GET") => {
    const r = await fetch(`https://api.github.com/repos/${repo}/${path}`, {
      method, signal: AbortSignal.timeout(30000),
      headers: { accept: "application/vnd.github+json", ...(process.env.GITHUB_TOKEN && { authorization: `Bearer ${process.env.GITHUB_TOKEN}` }) },
    });
    if (!r.ok) throw new Error(`${method} ${path}: ${r.status} ${(await r.text()).slice(0, 200)}`);
    return method === "GET" ? r.json() : null;
  };
  const places = (await api("pulls?state=open&sort=created&direction=asc&per_page=50"))
    .filter((p) => !p.draft && p.head.repo?.full_name === repo)
    .map((p) => ({ where: `PR ${p.number}: ${p.title}`, sha: p.head.sha }));
  const branch = (await api("branches/main")).commit.sha;
  places.push({ where: "main", sha: branch });
  // The walk runs only when the app changed, so its newest one may belong to an older state.
  const walk = (await api("actions/workflows/phones.yml/runs?branch=main&per_page=1")).workflow_runs[0]?.head_sha;
  if (walk && walk !== branch) places.push({ where: "main", sha: walk, only: "iphone" });

  const list = [];
  for (const { where, sha, only } of places) {
    const { check_runs: runs } = await api(`commits/${sha}/check-runs?filter=latest&per_page=100`);
    for (const name of only ? [only] : JOBS) {
      const job = runs.filter((c) => c.name === name && c.app?.slug === "github-actions" && c.conclusion !== "skipped").sort((a, b) => b.id - a.id)[0];
      if (!job) continue;
      const notes = job.conclusion && job.conclusion !== "success" ? (await api(`check-runs/${job.id}/annotations`)).map((n) => n.message ?? "") : [];
      list.push({ where, name, id: job.id, url: job.html_url, state: stateOf(job, notes), tries: (await api(`actions/jobs/${job.id}`)).run_attempt });
    }
  }
  if (process.argv.includes("--json")) return console.log(JSON.stringify({ at: new Date().toISOString(), jobs: list.map(({ where, name, url, state }) => ({ where, name, url, state })) }));
  const sent = [];
  for (const job of toSend(list)) {
    // Refused while other jobs of the same run still work: then the next round sends it.
    try { if (!dry) await api(`actions/jobs/${job.id}/rerun`, "POST"); sent.push(job); } catch (e) { console.log(`later: ${job.where} ${job.name} – ${e.message}`); }
  }
  const text = table(list, sent);
  console.log(text);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, text);
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
