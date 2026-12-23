// SPDX-License-Identifier: AGPL-3.0-only
// Sends iPhone jobs again that never got a Mac (.github/workflows/iphone-queue.yml).
// GitHub has few free Macs: a job that waits too long is cancelled before its
// first step and leaves one sentence. Only such jobs start again – a job that
// ran and failed has found something, and stays for a person to repair.
// Every job that asks for a Mac counts, whatever its name and workflow: first
// those of open pull requests, then those of main, each at its newest state –
// older ones are overtaken.
//   GITHUB_TOKEN=… node scripts/iphone-queue.mjs [--dry | --json]
// --dry shows what a round would do, --json prints the list; both send nothing.
import { appendFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

export const NO_MAC = "not acquired by Runner";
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

/** The newest run of each workflow; one started by hand stands beside the one of the push. */
export function newest(runs) {
  const by = new Map();
  for (const r of [...runs].sort((a, b) => a.id - b.id)) by.set(`${r.workflow_id} ${r.event}`, r);
  return [...by.values()];
}
export const onMac = (job) => job.conclusion !== "skipped" && (job.labels ?? []).some((l) => /^macos/i.test(l));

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
    .filter((p) => p.head.repo?.full_name === repo)
    .map((p) => ({ where: `PR ${p.number}: ${p.title}`, runs: `head_sha=${p.head.sha}` }));
  // On main a workflow may run only when its part changed: its newest run counts, however old.
  places.push({ where: "main", runs: "branch=main&event=push" });

  const list = [];
  for (const { where, runs } of places) {
    for (const run of newest((await api(`actions/runs?${runs}&per_page=100`)).workflow_runs)) {
      for (const job of (await api(`actions/runs/${run.id}/jobs?filter=latest&per_page=100`)).jobs.filter(onMac)) {
        const notes = job.conclusion && job.conclusion !== "success" ? (await api(`check-runs/${job.id}/annotations`)).map((n) => n.message ?? "") : [];
        list.push({ where, name: job.name, id: job.id, url: job.html_url, state: stateOf(job, notes), tries: job.run_attempt });
      }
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
