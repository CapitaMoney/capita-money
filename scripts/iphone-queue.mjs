// SPDX-License-Identifier: AGPL-3.0-only
// Sends iPhone jobs again that never got a Mac (.github/workflows/iphone-queue.yml).
// GitHub has few free Macs: a job that waits too long is cancelled before its
// first step. Every job that was not tested starts again, for as long as it
// takes – a job that ran and failed has found something and stays for repair.
// Every job that asks for a Mac counts, whatever its name and workflow: first
// those of open pull requests, then those of main, each at its newest state –
// older ones are overtaken.
// And any job, on whatever machine, that a broken line to the internet ended
// goes again, at most twice. A job whose tests failed never does.
//   GITHUB_TOKEN=… node scripts/iphone-queue.mjs [--dry | --json]
// --dry shows what a round would do, --json prints the list; both send nothing.
import { appendFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

// GitHub's own words: no Mac took the job, or the Mac broke down on the way.
export const NO_MAC = /not acquired by Runner|lost communication with the server/i;
// So many may wait for a Mac at once.
export const WAITING = 2;
// No job is ever given up. GitHub starts a run again some 50 times and for 30
// days; before that its workflow starts afresh on the same branch.
export const TRIES = 40, DAYS = 25;
export const usedUp = (job, now = Date.now()) => job.tries >= TRIES || now - Date.parse(job.since) > DAYS * 864e5;

// The last words of a program that could not fetch something. Not the warnings
// before: those are also there when a later try went well.
export const NO_LINE = /network failure seems to have happened|could(?:n't| not) resolve host|^(?:error|fatal|curl|npm (?:ERR!|error)).*(?:ECONNRESET|ETIMEDOUT|EAI_AGAIN|ENOTFOUND|connection (?:timed out|reset)|unable to access 'https|returned error: (?:429|5\d\d))/im;
// A test that ran and failed: that is a finding, whatever else the log says.
export const TESTED = /test result: FAILED|^✖|^not ok|panicked at|^✗|error\[E\d+\]/m;
export const AGAIN = 2;
/** Did the line to the internet end this job, by its log? Only the end of the step that failed counts. */
export function lineBroke(log) {
  const lines = log.split("\n").map((l) => l.replace(/^\uFEFF?\d{4}-\S+Z /, "").replace(/\x1b\[[0-9;]*m/g, ""));
  const end = lines.findIndex((l) => l.startsWith("##[error]Process completed with exit code"));
  if (end < 0) return false;
  const start = lines.slice(0, end).findLastIndex((l) => l.startsWith("##[group]Run "));
  const step = lines.slice(start + 1, end);
  return !TESTED.test(step.join("\n")) && NO_LINE.test(step.slice(-40).join("\n"));
}

/** One word for a job: waiting, running, passed, no-mac, stopped (by hand), broken. */
export function stateOf(job, notes = []) {
  if (job.status === "in_progress") return "running";
  if (job.status !== "completed") return "waiting";
  if (job.conclusion === "success") return "passed";
  if (notes.some((n) => NO_MAC.test(n))) return "no-mac";
  // Dropped while it waited, without a word: another job took its place in the line.
  if (job.conclusion === "cancelled" && !job.steps?.length) return "no-mac";
  return job.conclusion === "cancelled" ? "stopped" : "broken";
}

/** The last of each kind: the newest run of each workflow and event, the newest job of each name. */
export function newest(things, kind = (r) => `${r.workflow_id} ${r.event}`) {
  const by = new Map();
  for (const x of [...things].sort((a, b) => a.id - b.id)) by.set(kind(x), x);
  return [...by.values()];
}
export const onMac = (job) => job.conclusion !== "skipped" && (job.labels ?? []).some((l) => /^macos/i.test(l));

/** The jobs to send now: in the order of the list, as many as there is room for.
 * One that another job pushed out of the line goes alone: sent beside others,
 * two would push each other out for ever. A job that needs no Mac needs no room. */
export function toSend(list, room = WAITING) {
  const again = (x) => x.state === "network" && x.tries <= AGAIN;
  const line = list.filter((x) => x.state === "waiting"), sent = [];
  for (const x of list.filter((x) => x.state === "no-mac" || (x.mac && again(x)))) {
    if (line.length + sent.length >= room) break;
    if (!x.pushed || !(line.length + sent.length)) sent.push(x);
  }
  return [...sent, ...list.filter((x) => !x.mac && again(x))];
}

const SAYS = {
  waiting: "waits for a Mac", running: "runs on a Mac", passed: "✓ passed", "no-mac": "no Mac was free",
  stopped: "stopped by hand", broken: "✗ failed on the Mac: needs repair",
  network: "the line to the internet broke",
};
export function table(list, sent) {
  const open = list.filter((x) => x.state !== "passed").length;
  return [`### iPhone jobs and broken lines: ${open ? `${open} of ${list.length} not through yet` : "all through"}`, "", "| For | Job | State | Try |", "|---|---|---|---|",
    ...list.map((x) => `| ${x.where.replace(/[|<>\r\n]/g, " ")} | [${x.name}](${x.url}) | ${sent.includes(x) ? "sent again" : SAYS[x.state]} | ${x.tries} |`), ""].join("\n");
}

async function main() {
  const repo = process.env.GITHUB_REPOSITORY ?? "CapitaMoney/capita-money", dry = process.argv.includes("--dry");
  const api = async (path, method = "GET", body) => {
    const r = await fetch(`https://api.github.com/repos/${repo}/${path}`, {
      method, body: body && JSON.stringify(body), signal: AbortSignal.timeout(30000),
      headers: { accept: "application/vnd.github+json", ...(process.env.GITHUB_TOKEN && { authorization: `Bearer ${process.env.GITHUB_TOKEN}` }) },
    });
    if (!r.ok) throw new Error(`${method} ${path}: ${r.status} ${(await r.text()).slice(0, 200)}`);
    return method !== "GET" ? null : /\/logs$/.test(path) ? r.text() : r.json();
  };
  const places = (await api("pulls?state=open&sort=created&direction=asc&per_page=50"))
    .filter((p) => p.head.repo?.full_name === repo)
    .map((p) => ({ where: `PR ${p.number}: ${p.title}`, runs: [`head_sha=${p.head.sha}`], branch: p.head.ref }));
  // On main a workflow may run only when its part changed: its newest run counts, however old.
  places.push({ where: "main", runs: ["branch=main&event=push", "branch=main&event=workflow_dispatch"], branch: "main" });

  const list = [];
  for (const { where, runs, branch } of places) {
    const found = [];
    for (const which of runs) found.push(...(await api(`actions/runs?${which}&per_page=100`)).workflow_runs);
    const jobs = [];
    for (const run of newest(found)) {
      for (const job of (await api(`actions/runs/${run.id}/jobs?filter=latest&per_page=100`)).jobs.filter((j) => onMac(j) || j.conclusion === "failure")) jobs.push({ job, run, id: run.id, kind: `${run.workflow_id} ${job.name}` });
    }
    for (const { job, run } of newest(jobs, (x) => x.kind)) {
      const notes = job.conclusion && job.conclusion !== "success" ? (await api(`check-runs/${job.id}/annotations`)).map((n) => n.message ?? "") : [];
      const mac = onMac(job);
      let state = stateOf(job, notes);
      // A log that is not there says nothing: the job stays broken.
      if (state === "broken" && job.conclusion === "failure" && lineBroke(await api(`actions/jobs/${job.id}/logs`).catch(() => ""))) state = "network";
      if (!mac && state !== "network") continue; // needs repair, and shows red where it stands
      list.push({ mac, where, name: job.name, id: job.id, url: job.html_url, state, pushed: !notes.some((n) => NO_MAC.test(n)), tries: job.run_attempt, since: run.created_at, workflow: run.workflow_id, branch });
    }
  }
  if (process.argv.includes("--json")) return console.log(JSON.stringify({ at: new Date().toISOString(), jobs: list.map(({ where, name, url, state }) => ({ where, name, url, state })) }));
  const sent = [];
  for (const job of toSend(list)) {
    // Refused while other jobs of the same run still work: then the next round sends it.
    try {
      if (!dry) await (usedUp(job) ? api(`actions/workflows/${job.workflow}/dispatches`, "POST", { ref: job.branch }) : api(`actions/jobs/${job.id}/rerun`, "POST"));
      sent.push(job);
    } catch (e) { console.log(`later: ${job.where} ${job.name} – ${e.message}`); }
  }
  const text = table(list, sent);
  console.log(text);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, text);
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) await main();
