// Before a release: finds the run of release.yml that was started by hand on this very
// commit and made every file. A tag then publishes those files instead of testing and
// building again. Without one (never run, failed, files expired, or GitHub does not
// answer) it prints `run=`, and the release does everything itself.
//
//   GITHUB_REPOSITORY=me-you/wingfold GH_TOKEN=… node scripts/release-run.mjs   → run=<id>
import { execFileSync } from "node:child_process";
import { realpathSync } from "node:fs";
import { resolve } from "node:path";

/** The id of that run, or null. `get(path)`: GitHub's API under the repository, as JSON. */
export async function releaseRun(sha, get) {
  const { workflow_runs } = await get(`actions/workflows/release.yml/runs?event=workflow_dispatch&status=success&head_sha=${sha}`);
  for (const run of workflow_runs) {
    // (Checked again here: a filter GitHub ignored would publish other code.)
    if (run.head_sha !== sha || run.event !== "workflow_dispatch" || run.conclusion !== "success") continue;
    const { artifacts } = await get(`actions/runs/${run.id}/artifacts?name=release`);
    if (artifacts.some((a) => a.name === "release" && !a.expired)) return run.id;
  }
  return null;
}

if (process.argv[1] && realpathSync(process.argv[1]) === import.meta.filename) {
  // The commit, also when the tag is an annotated one.
  const sha = execFileSync("git", ["rev-parse", "HEAD"], { cwd: resolve(import.meta.dirname, ".."), encoding: "utf8" }).trim();
  const get = async (path) => {
    const res = await fetch(`https://api.github.com/repos/${process.env.GITHUB_REPOSITORY}/${path}`, {
      headers: { accept: "application/vnd.github+json", authorization: `Bearer ${process.env.GH_TOKEN}` },
    });
    if (!res.ok) throw new Error(`${res.status} ${path}`);
    return res.json();
  };
  let run = null;
  try {
    run = await releaseRun(sha, get);
  } catch (e) {
    console.error(`cannot look for an earlier run: ${e.message}`);
  }
  console.error(run ? `publishing the files of run ${run} (the same commit, ${sha})` : `no run by hand made the files of ${sha}: testing and building`);
  console.log(`run=${run ?? ""}`);
}
