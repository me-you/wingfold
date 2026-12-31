// wingfold create --db sqlite: an app with a database works as made.
// - TypeScript: Drizzle over libSQL. npm install (the Wingfold packages from this checkout,
//   the rest from the registry), the migrations, npm test (tests/db.test.ts with a
//   database of its own), npm run check (types), npm run build, and the server writes.
// - Rust: SQLx over SQLite, migrations applied at start, cargo test (in memory).
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
// e2e/.env (not in git): this computer's settings, such as WF_TEST_POSTGRES_URL. The environment goes first.
if (existsSync(join(import.meta.dirname, ".env"))) process.loadEnvFile(join(import.meta.dirname, ".env"));
const wf = process.env.WINGFOLD_BIN ?? join(root, "target/debug/wingfold");
const env = { ...process.env, PATH: join(wf, "..") + delimiter + process.env.PATH };

test("wingfold create --db sqlite (TypeScript): migrate, test, check, build, serve", { timeout: 900_000 }, async () => {
  const dir = join(mkdtempSync(join(tmpdir(), "wf-db-")), "app");
  const made = spawnSync(wf, ["create", dir, "--db", "sqlite"], { encoding: "utf8" });
  assert.equal(made.status, 0, made.stderr);
  for (const f of ["drizzle.config.ts", "app/lib/db.server.ts", "app/lib/db/schema.ts", "app/routes/todos/+page.ts", "db/migrations/0000_init.sql", "db/migrations/meta/_journal.json", "tests/db.test.ts"]) {
    assert.ok(existsSync(join(dir, f)), f);
  }
  const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  assert.equal(pkg.scripts["db:migrate"], "drizzle-kit migrate");
  assert.ok(pkg.dependencies["drizzle-orm"] && pkg.dependencies["@libsql/client"]);
  assert.match(readFileSync(join(dir, ".gitignore"), "utf8"), /^local\.db$/m);
  // This checkout's packages (the launcher @wingfold/cli is replaced by target/debug on the PATH).
  delete pkg.devDependencies["@wingfold/cli"];
  pkg.devDependencies["@wingfold/kit"] = "file:" + join(root, "packages/kit");
  pkg.devDependencies["@wingfold/runtime"] = "file:" + join(root, "packages/runtime");
  writeFileSync(join(dir, "package.json"), JSON.stringify(pkg, null, 2));
  const run = (...a) => {
    const r = spawnSync("npm", [...a, "--no-audit", "--no-fund", "--loglevel=error"], { cwd: dir, env, encoding: "utf8" });
    assert.equal(r.status, 0, `npm ${a.join(" ")}\n${r.stdout}\n${r.stderr}`);
    return r.stdout;
  };
  run("install");
  run("run", "db:migrate");
  assert.ok(existsSync(join(dir, "local.db")));
  run("test"); // tests/app.test.ts and tests/db.test.ts (exit code 0: all passed)
  run("run", "build");
  run("run", "check"); // after a build: app/$api.ts is one of its outputs
  const server = spawn(process.execPath, ["dist/server/node.js"], { cwd: dir, env: { ...env, PORT: "3231" }, stdio: "ignore" });
  try {
    let res;
    for (let i = 0; i < 40 && !res; i++) {
      await new Promise((ok) => setTimeout(ok, 250));
      res = await fetch("http://127.0.0.1:3231/todos", {
        method: "POST",
        headers: { "content-type": "application/x-www-form-urlencoded", origin: "http://127.0.0.1:3231" },
        body: "title=from-e2e",
      }).catch(() => undefined);
    }
    assert.equal(res?.status, 200);
    assert.match(await (await fetch("http://127.0.0.1:3231/todos")).text(), />from-e2e<\/span>/);
  } finally {
    server.kill();
  }
});

test("wingfold create --rust --db sqlite: SQLx, migrations at start, cargo test", { timeout: 1_500_000 }, () => {
  const dir = join(mkdtempSync(join(tmpdir(), "wf-db-rs-")), "app");
  const made = spawnSync(wf, ["create", dir, "--rust", "--db", "sqlite", "--wingfold-path", root], { encoding: "utf8" });
  assert.equal(made.status, 0, made.stderr);
  for (const f of ["src/db.rs", "db/migrations/0001_todos.sql", "app/routes/todos/+page.rs"]) assert.ok(existsSync(join(dir, f)), f);
  assert.match(readFileSync(join(dir, "src/main.rs"), "utf8"), /db::init\(&env\(\)\.DATABASE_URL\)/);
  const t = spawnSync("cargo", ["test", "-q"], { cwd: dir, env: { ...process.env, CARGO_TARGET_DIR: join(root, "target/create-check") }, encoding: "utf8", timeout: 1_400_000 });
  assert.equal(t.status, 0, t.stdout + t.stderr);
  assert.match(t.stdout, /3 passed/);
  // A SQLite file does not survive on Shuttle.
  const both = spawnSync(wf, ["create", join(dir, "..", "s"), "--rust", "--shuttle", "--db", "sqlite"], { encoding: "utf8" });
  assert.equal(both.status, 2);
  assert.match(both.stderr, /--db and --shuttle/);
});

// --db postgres / mysql and --orm prisma: the files each combination writes. With
// WF_TEST_POSTGRES_URL or WF_TEST_MYSQL_URL (a database for this test: its tables stay there), the Drizzle app is also
// installed, migrated, tested and served, as the SQLite one above.
test("wingfold create --db postgres|mysql [--orm prisma]: the files of each combination", () => {
  const base = mkdtempSync(join(tmpdir(), "wf-db-combo-"));
  const cases = [
    ["postgres", "drizzle", ["drizzle.config.ts", "app/lib/db/schema.ts", "db/migrations/0000_init.sql"], ["drizzle-orm", "postgres"], "postgres://"],
    ["mysql", "drizzle", ["drizzle.config.ts", "app/lib/db/schema.ts", "db/migrations/0000_init.sql"], ["drizzle-orm", "mysql2"], "mysql://"],
    ["sqlite", "prisma", ["prisma.config.ts", "prisma/schema.prisma", "prisma/migrations/0_init/migration.sql"], ["@prisma/client", "@prisma/adapter-libsql"], "file:"],
    ["postgres", "prisma", ["prisma.config.ts", "prisma/schema.prisma", "prisma/migrations/0_init/migration.sql"], ["@prisma/client", "@prisma/adapter-pg"], "postgres://"],
    ["mysql", "prisma", ["prisma.config.ts", "prisma/schema.prisma", "prisma/migrations/0_init/migration.sql"], ["@prisma/client", "@prisma/adapter-mariadb"], "mysql://"],
  ];
  for (const [db, orm, files, deps, url] of cases) {
    const dir = join(base, `${db}-${orm}`);
    const made = spawnSync(wf, ["create", dir, "--db", db, "--orm", orm, "--no-ai"], { encoding: "utf8" });
    assert.equal(made.status, 0, made.stderr);
    for (const f of [...files, "app/lib/db.server.ts", "app/routes/todos/+page.ts", "app/routes/todos/+page.wf", "tests/db.test.ts"]) {
      assert.ok(existsSync(join(dir, f)), `${db}/${orm}: ${f}`);
    }
    const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
    for (const d of deps) assert.ok(pkg.dependencies[d], `${db}/${orm}: ${d}`);
    assert.equal(pkg.scripts["db:migrate"], orm === "prisma" ? "prisma migrate dev" : "drizzle-kit migrate");
    assert.match(readFileSync(join(dir, "app/wf.json"), "utf8"), new RegExp(`"DATABASE_URL": \\{ "type": "url", "default": "${url}`));
    if (orm === "prisma") assert.match(readFileSync(join(dir, ".gitignore"), "utf8"), /^app\/lib\/generated\/$/m);
  }
  for (const [db, feature, sql] of [["postgres", "postgres", "\\$1"], ["mysql", "mysql", "last_insert_id"]]) {
    const dir = join(base, `rs-${db}`);
    const made = spawnSync(wf, ["create", dir, "--rust", "--db", db, "--no-ai"], { encoding: "utf8" });
    assert.equal(made.status, 0, made.stderr);
    assert.match(readFileSync(join(dir, "Cargo.toml"), "utf8"), new RegExp(`"${feature}", "migrate"`));
    assert.match(readFileSync(join(dir, "Cargo.toml"), "utf8"), /^wingfold_build = \{ version = "\d+\.\d+\.\d+" \}$/m, "the crates from crates.io by default");
    assert.match(readFileSync(join(dir, "app/routes/todos/+page.rs"), "utf8"), new RegExp(sql));
    assert.match(readFileSync(join(dir, "src/tests.rs"), "utf8"), /TEST_DATABASE_URL/);
  }
  const bad = (...a) => spawnSync(wf, ["create", join(base, "bad"), ...a], { encoding: "utf8" });
  assert.match(bad("--db", "oracle").stderr, /--db takes sqlite, postgres or mysql/);
  assert.match(bad("--orm", "prisma").stderr, /--orm goes with --db/);
  assert.match(bad("--db", "postgres", "--orm", "sequelize").stderr, /--orm takes drizzle or prisma/);
  assert.match(bad("--rust", "--db", "postgres", "--orm", "prisma").stderr, /--orm is for TypeScript apps/);
});

for (const [db, name, port] of [["postgres", "WF_TEST_POSTGRES_URL", "3233"], ["mysql", "WF_TEST_MYSQL_URL", "3219"]]) test(`wingfold create --db ${db} (TypeScript): migrate, test, build, serve on ${name}`, { skip: !process.env[name] && `${name} is not set`, timeout: 900_000 }, async () => {
  const dir = join(mkdtempSync(join(tmpdir(), `wf-db-${db}-`)), "app");
  assert.equal(spawnSync(wf, ["create", dir, "--db", db, "--no-ai"]).status, 0);
  // With the options of the new app's own default (MySQL's allowPublicKeyRetrieval).
  const url = process.env[name] + new URL(JSON.parse(readFileSync(join(dir, "app/wf.json"), "utf8")).env.DATABASE_URL.default).search;
  const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  delete pkg.devDependencies["@wingfold/cli"];
  pkg.devDependencies["@wingfold/kit"] = "file:" + join(root, "packages/kit");
  pkg.devDependencies["@wingfold/runtime"] = "file:" + join(root, "packages/runtime");
  writeFileSync(join(dir, "package.json"), JSON.stringify(pkg, null, 2));
  // (A fixed output format: Node's default one differs by version. Without this test's
  // NODE_TEST_CONTEXT, which would send the results to this runner.)
  const { NODE_TEST_CONTEXT: _, ...outer } = env;
  const penv = { ...outer, DATABASE_URL: url, TEST_DATABASE_URL: url, NODE_OPTIONS: `${env.NODE_OPTIONS ?? ""} --test-reporter=tap`.trim() };
  const run = (...a) => {
    const r = spawnSync("npm", [...a, "--no-audit", "--no-fund", "--loglevel=error"], { cwd: dir, env: penv, encoding: "utf8" });
    assert.equal(r.status, 0, `npm ${a.join(" ")}\n${r.stdout}\n${r.stderr}`);
    return r.stdout;
  };
  run("install");
  run("run", "db:migrate");
  assert.match(run("test"), /^ℹ skipped 0$/m, "the database tests ran");
  run("run", "build");
  assert.ok(!existsSync(join(dir, "dist/client/_wf/npm/drizzle-orm")), "the ORM stays on the server");
  const server = spawn(process.execPath, ["dist/server/node.js"], { cwd: dir, env: { ...penv, PORT: port }, stdio: "ignore" });
  try {
    let res;
    for (let i = 0; i < 40 && !res; i++) {
      await new Promise((ok) => setTimeout(ok, 250));
      res = await fetch(`http://127.0.0.1:${port}/todos`, {
        method: "POST",
        headers: { "content-type": "application/x-www-form-urlencoded", origin: `http://127.0.0.1:${port}` },
        body: `title=from-${db}`,
      }).catch(() => undefined);
    }
    assert.equal(res?.status, 200);
    assert.match(await (await fetch(`http://127.0.0.1:${port}/todos`)).text(), new RegExp(`>from-${db}</span>`));
  } finally {
    server.kill();
  }
});
