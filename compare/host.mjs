// What the benchmarks need from the machine they run on: Chrome, oha, CPU pinning, memory of a process.
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { cpus, platform, release } from "node:os";

/** Chrome's program: `CHROME_BIN`, or where macOS, Linux and Windows have it. */
export function chrome() {
  const found = [
    process.env.CHROME_BIN,
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
  ].find((p) => p && existsSync(p));
  if (!found) throw new Error("Chrome was not found: set CHROME_BIN to its program");
  return found;
}

/** The load generator (https://github.com/hatoo/oha): `OHA`, or `oha` on the PATH. */
export function oha() {
  const bin = process.env.OHA ?? "oha";
  if (spawnSync(bin, ["--version"]).status !== 0) throw new Error(`${bin} does not run: install oha (brew install oha, cargo install oha) or set OHA to its program`);
  return bin;
}

/** Whether a process can be kept on one CPU (`taskset`: Linux only). */
export const pinned = platform() === "linux" && spawnSync("taskset", ["--version"]).status === 0;

/** The command that runs `cmd` on CPU `cpu`, where that is possible; the pid stays the program's. */
export const onCpu = (cpu, cmd, args) => (pinned ? ["taskset", ["-c", String(cpu), cmd, ...args]] : [cmd, args]);

/** Resident memory of a process, in bytes. */
export function rss(pid) {
  if (platform() === "linux") return Number(/VmRSS:\s+(\d+)/.exec(readFileSync(`/proc/${pid}/status`, "utf8"))[1]) * 1024;
  return Number(execFileSync("ps", ["-o", "rss=", "-p", String(pid)], { encoding: "utf8" }).trim()) * 1024;
}

/** Recorded with the results: numbers of different machines do not compare. */
export const machine = {
  os: `${platform()} ${release()}`,
  cpu: cpus()[0]?.model,
  cores: cpus().length,
  node: process.version,
  date: new Date().toISOString().slice(0, 10),
  pinned,
};
