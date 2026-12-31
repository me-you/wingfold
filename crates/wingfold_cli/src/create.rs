//! `wingfold create <dir>`: a new Wingfold Kit app — routes, a component, an endpoint,
//! settings, package.json / tsconfig.json, and the files an AI assistant reads
//! (AGENTS.md, CLAUDE.md, the wingfold-kit skill with its reference).

use std::path::Path;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// (path in the new app, contents). `{{name}}` and `{{version}}` are filled in.
const FILES: &[(&str, &str)] = &[
    ("package.json", include_str!("../template/package.json")),
    ("tsconfig.json", include_str!("../template/tsconfig.json")),
    (".gitignore", include_str!("../template/gitignore")),
    ("README.md", include_str!("../template/README.md")),
    ("README.ja.md", include_str!("../template/README.ja.md")),
    ("app/wf.json", include_str!("../template/app/wf.json")),
    (
        "app/routes/+layout.ts",
        include_str!("../template/app/routes/+layout.ts"),
    ),
    (
        "app/routes/+layout.wf",
        include_str!("../template/app/routes/+layout.wf"),
    ),
    (
        "app/routes/+page.ts",
        include_str!("../template/app/routes/+page.ts"),
    ),
    (
        "app/routes/+page.wf",
        include_str!("../template/app/routes/+page.wf"),
    ),
    (
        "app/routes/+error.wf",
        include_str!("../template/app/routes/+error.wf"),
    ),
    (
        "app/routes/api/hello/+server.ts",
        include_str!("../template/app/routes/api/hello/+server.ts"),
    ),
    (
        "app/lib/Counter.wf",
        include_str!("../template/app/lib/Counter.wf"),
    ),
    (
        "app/static/favicon.svg",
        include_str!("../template/app/static/favicon.svg"),
    ),
    (
        "tests/app.test.ts",
        include_str!("../template/tests/app.test.ts"),
    ),
    (
        "tests/tsconfig.json",
        include_str!("../template/tests/tsconfig.json"),
    ),
];

/// `wingfold create --db sqlite`: Drizzle over libSQL (SQLite file, or Turso), migrations, a page
/// backed by the database and its tests. package.json, wf.json, .gitignore and the READMEs get
/// the lines in `add_db`.
const DB_FILES: &[(&str, &str)] = &[
    (
        "drizzle.config.ts",
        include_str!("../template-db/drizzle.config.ts"),
    ),
    (
        "app/lib/db.server.ts",
        include_str!("../template-db/app/lib/db.server.ts"),
    ),
    (
        "app/lib/db/schema.ts",
        include_str!("../template-db/app/lib/db/schema.ts"),
    ),
    (
        "app/routes/todos/+page.ts",
        include_str!("../template-db/app/routes/todos/+page.ts"),
    ),
    (
        "app/routes/todos/+page.wf",
        include_str!("../template-db/app/routes/todos/+page.wf"),
    ),
    (
        "db/migrations/0000_init.sql",
        include_str!("../template-db/db/migrations/0000_init.sql"),
    ),
    (
        "db/migrations/meta/_journal.json",
        include_str!("../template-db/db/migrations/meta/_journal.json"),
    ),
    (
        "db/migrations/meta/0000_snapshot.json",
        include_str!("../template-db/db/migrations/meta/0000_snapshot.json"),
    ),
    (
        "tests/db.test.ts",
        include_str!("../template-db/tests/db.test.ts"),
    ),
];

/// `--db postgres`: Drizzle over postgres.js.
const DB_PG_FILES: &[(&str, &str)] = &[
    (
        "drizzle.config.ts",
        include_str!("../template-db-pg/drizzle.config.ts"),
    ),
    (
        "app/lib/db.server.ts",
        include_str!("../template-db-pg/app/lib/db.server.ts"),
    ),
    (
        "app/lib/db/schema.ts",
        include_str!("../template-db-pg/app/lib/db/schema.ts"),
    ),
    (
        "app/routes/todos/+page.ts",
        include_str!("../template-db/app/routes/todos/+page.ts"),
    ),
    (
        "app/routes/todos/+page.wf",
        include_str!("../template-db/app/routes/todos/+page.wf"),
    ),
    (
        "db/migrations/0000_init.sql",
        include_str!("../template-db-pg/db/migrations/0000_init.sql"),
    ),
    (
        "db/migrations/meta/_journal.json",
        include_str!("../template-db-pg/db/migrations/meta/_journal.json"),
    ),
    (
        "db/migrations/meta/0000_snapshot.json",
        include_str!("../template-db-pg/db/migrations/meta/0000_snapshot.json"),
    ),
    (
        "tests/db.test.ts",
        include_str!("../template-db-pg/tests/db.test.ts"),
    ),
];

/// `--db mysql`: Drizzle over mysql2.
const DB_MYSQL_FILES: &[(&str, &str)] = &[
    (
        "drizzle.config.ts",
        include_str!("../template-db-mysql/drizzle.config.ts"),
    ),
    (
        "app/lib/db.server.ts",
        include_str!("../template-db-mysql/app/lib/db.server.ts"),
    ),
    (
        "app/lib/db/schema.ts",
        include_str!("../template-db-mysql/app/lib/db/schema.ts"),
    ),
    (
        "app/routes/todos/+page.ts",
        include_str!("../template-db-mysql/app/routes/todos/+page.ts"),
    ),
    (
        "app/routes/todos/+page.wf",
        include_str!("../template-db/app/routes/todos/+page.wf"),
    ),
    (
        "db/migrations/0000_init.sql",
        include_str!("../template-db-mysql/db/migrations/0000_init.sql"),
    ),
    (
        "db/migrations/meta/_journal.json",
        include_str!("../template-db-mysql/db/migrations/meta/_journal.json"),
    ),
    (
        "db/migrations/meta/0000_snapshot.json",
        include_str!("../template-db-mysql/db/migrations/meta/0000_snapshot.json"),
    ),
    (
        "tests/db.test.ts",
        include_str!("../template-db-mysql/tests/db.test.ts"),
    ),
];

/// `--orm prisma`: the files every database shares.
const PRISMA_FILES: &[(&str, &str)] = &[
    (
        "app/routes/todos/+page.ts",
        include_str!("../template-prisma/app/routes/todos/+page.ts"),
    ),
    (
        "app/routes/todos/+page.wf",
        include_str!("../template-prisma/app/routes/todos/+page.wf"),
    ),
];

macro_rules! prisma_db {
    ($dir:literal) => {
        &[
            (
                "prisma.config.ts",
                include_str!(concat!("../template-prisma/", $dir, "/prisma.config.ts")),
            ),
            (
                "prisma/schema.prisma",
                include_str!(concat!("../template-prisma/", $dir, "/schema.prisma")),
            ),
            (
                "prisma/migrations/migration_lock.toml",
                include_str!(concat!(
                    "../template-prisma/",
                    $dir,
                    "/migrations/migration_lock.toml"
                )),
            ),
            (
                "prisma/migrations/0_init/migration.sql",
                include_str!(concat!(
                    "../template-prisma/",
                    $dir,
                    "/migrations/0_init/migration.sql"
                )),
            ),
            (
                "app/lib/db.server.ts",
                include_str!(concat!("../template-prisma/", $dir, "/db.server.ts")),
            ),
            (
                "tests/db.test.ts",
                include_str!(concat!("../template-prisma/", $dir, "/db.test.ts")),
            ),
        ]
    };
}
const PRISMA_SQLITE: &[(&str, &str)] = prisma_db!("sqlite");
const PRISMA_PG: &[(&str, &str)] = prisma_db!("postgres");
const PRISMA_MYSQL: &[(&str, &str)] = prisma_db!("mysql");

/// The database a new app starts with (`--db`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Db {
    Sqlite,
    Postgres,
    Mysql,
}

impl Db {
    /// `--db <name>`.
    pub fn parse(s: &str) -> Option<Db> {
        match s {
            "sqlite" => Some(Db::Sqlite),
            "postgres" | "postgresql" | "pg" => Some(Db::Postgres),
            "mysql" => Some(Db::Mysql),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Db::Sqlite => "SQLite",
            Db::Postgres => "PostgreSQL",
            Db::Mysql => "MySQL",
        }
    }

    /// DATABASE_URL when nothing is set (the app, drizzle-kit, prisma.config.ts).
    fn default_url(self, rust: bool) -> &'static str {
        match (self, rust) {
            (Db::Sqlite, false) => "file:local.db",
            (Db::Sqlite, true) => "sqlite:local.db",
            (Db::Postgres, _) => "postgres://postgres:postgres@localhost:5432/app",
            // MySQL 8's passwords without TLS: mysql2 and mariadb ask to allow it. Only for this computer.
            (Db::Mysql, false) => {
                "mysql://root:root@localhost:3306/app?allowPublicKeyRetrieval=true"
            }
            (Db::Mysql, true) => "mysql://root:root@localhost:3306/app",
        }
    }
}

/// How a TypeScript app talks to the database (`--orm`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Orm {
    Drizzle,
    Prisma,
}

impl Orm {
    pub fn parse(s: &str) -> Option<Orm> {
        match s {
            "drizzle" => Some(Orm::Drizzle),
            "prisma" => Some(Orm::Prisma),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Orm::Drizzle => "Drizzle",
            Orm::Prisma => "Prisma",
        }
    }
}

fn db_files(db: Db, orm: Orm) -> Vec<(&'static str, &'static str)> {
    match orm {
        Orm::Drizzle => match db {
            Db::Sqlite => DB_FILES,
            Db::Postgres => DB_PG_FILES,
            Db::Mysql => DB_MYSQL_FILES,
        }
        .to_vec(),
        Orm::Prisma => PRISMA_FILES
            .iter()
            .chain(match db {
                Db::Sqlite => PRISMA_SQLITE,
                Db::Postgres => PRISMA_PG,
                Db::Mysql => PRISMA_MYSQL,
            })
            .copied()
            .collect(),
    }
}

/// The npm packages of the database (dependencies, devDependencies).
fn db_packages(db: Db, orm: Orm) -> (&'static str, &'static str) {
    match (orm, db) {
        (Orm::Drizzle, Db::Sqlite) => (
            "    \"@libsql/client\": \"^0.18.0\",\n    \"drizzle-orm\": \"^0.45.0\"\n",
            "    \"drizzle-kit\": \"^0.31.0\",\n",
        ),
        (Orm::Drizzle, Db::Postgres) => (
            "    \"drizzle-orm\": \"^0.45.0\",\n    \"postgres\": \"^3.4.7\"\n",
            "    \"drizzle-kit\": \"^0.31.0\",\n",
        ),
        (Orm::Drizzle, Db::Mysql) => (
            "    \"drizzle-orm\": \"^0.45.0\",\n    \"mysql2\": \"^3.15.0\"\n",
            "    \"drizzle-kit\": \"^0.31.0\",\n",
        ),
        (Orm::Prisma, Db::Sqlite) => (
            "    \"@prisma/adapter-libsql\": \"^7.10.1\",\n    \"@prisma/client\": \"^7.10.1\"\n",
            "    \"prisma\": \"^7.10.1\",\n",
        ),
        (Orm::Prisma, Db::Postgres) => (
            "    \"@prisma/adapter-pg\": \"^7.10.1\",\n    \"@prisma/client\": \"^7.10.1\"\n",
            "    \"prisma\": \"^7.10.1\",\n",
        ),
        (Orm::Prisma, Db::Mysql) => (
            "    \"@prisma/adapter-mariadb\": \"^7.10.1\",\n    \"@prisma/client\": \"^7.10.1\"\n",
            "    \"prisma\": \"^7.10.1\",\n",
        ),
    }
}

/// The lines the database adds to files every app has.
fn add_db(path: &str, text: String, db: Db, orm: Orm) -> String {
    let label = format!("{} and {}", orm.label(), db.label());
    let url = db.default_url(false);
    let server = db != Db::Sqlite;
    match path {
        "package.json" => {
            let scripts = match orm {
                Orm::Drizzle => "\"test\": \"wingfold test\",\n    \"predev\": \"drizzle-kit migrate\",\n    \"db:generate\": \"drizzle-kit generate\",\n    \"db:migrate\": \"drizzle-kit migrate\",\n    \"db:studio\": \"drizzle-kit studio\"",
                Orm::Prisma => "\"test\": \"wingfold test\",\n    \"postinstall\": \"prisma generate\",\n    \"predev\": \"prisma migrate deploy\",\n    \"db:migrate\": \"prisma migrate dev\",\n    \"db:deploy\": \"prisma migrate deploy\",\n    \"db:studio\": \"prisma studio\"",
            };
            let (deps, dev) = db_packages(db, orm);
            text.replace("\"test\": \"wingfold test\"", scripts)
                .replace(
                    "  \"devDependencies\": {\n",
                    &format!(
                        "  \"dependencies\": {{\n{deps}  }},\n  \"devDependencies\": {{\n{dev}"
                    ),
                )
        }
        "app/wf.json" => {
            let token = if db == Db::Sqlite {
                "    \"DATABASE_AUTH_TOKEN\": { \"optional\": true },\n"
            } else {
                ""
            };
            text.replace(
                "  \"env\": {\n",
                &format!("  \"env\": {{\n    \"DATABASE_URL\": {{ \"type\": \"url\", \"default\": \"{url}\" }},\n{token}"),
            )
        }
        ".gitignore" => {
            let mut t = text;
            if db == Db::Sqlite {
                t += "# The SQLite database of wingfold kit dev (npm run db:migrate makes it)\nlocal.db\nlocal.db-*\n";
            }
            if orm == Orm::Prisma {
                t += "# Written by prisma generate (npm install runs it)\napp/lib/generated/\n";
            }
            t
        }
        "README.md" => {
            let cmds = match orm {
                Orm::Drizzle => "npm run db:migrate    # applies db/migrations to the database (also before npm run dev)\nnpm run db:generate   # after changing app/lib/db/schema.ts, writes a migration\nnpm run db:studio     # browse the data\n",
                Orm::Prisma => "npm run db:migrate    # after changing prisma/schema.prisma: writes a migration, applies it, regenerates the client\nnpm run db:deploy     # applies prisma/migrations (also before npm run dev)\nnpm run db:studio     # browse the data\n",
            };
            let conn = match db {
                Db::Sqlite => "`DATABASE_URL` (default `file:local.db`; for Turso, `libsql://…` and `DATABASE_AUTH_TOKEN`)".to_string(),
                _ => format!("`DATABASE_URL` (default `{url}`). Start a database first; with Docker, see \"Databases\" in the docs"),
            };
            let tests = if server {
                "Tests: `tests/db.test.ts` uses `TEST_DATABASE_URL` (a database only for tests; its tables are emptied) and is skipped without it"
            } else {
                "Tests: `tests/db.test.ts` applies the migrations to a fresh database file every time"
            };
            text + &format!("\n## Database ({label})\n\n```sh\n{cmds}```\n\n- Use `import {{ db }} from \"../lib/db.server.ts\"` in `load`, actions and `+server.ts` (it cannot be imported from the browser). See `app/routes/todos`\n- Connection: {conn}\n- {tests}\n")
        }
        "README.ja.md" => {
            let label = format!("{} と {}", orm.label(), db.label());
            let cmds = match orm {
                Orm::Drizzle => "npm run db:migrate    # db/migrations をデータベースに当てる（npm run dev の前にも自動で）\nnpm run db:generate   # app/lib/db/schema.ts を変えたら、マイグレーションを作る\nnpm run db:studio     # 中身を見る\n",
                Orm::Prisma => "npm run db:migrate    # prisma/schema.prisma を変えたら：マイグレーションを作って当て、クライアントを作り直す\nnpm run db:deploy     # prisma/migrations を当てる（npm run dev の前にも自動で）\nnpm run db:studio     # 中身を見る\n",
            };
            let conn = match db {
                Db::Sqlite => "`DATABASE_URL`（既定は `file:local.db`。Turso なら `libsql://…` と `DATABASE_AUTH_TOKEN`）".to_string(),
                _ => format!("`DATABASE_URL`（既定は `{url}`）。先にデータベースを起動しておく（Docker での起動はドキュメントの「データベース」）"),
            };
            let tests = if server {
                "テスト：`tests/db.test.ts` は `TEST_DATABASE_URL`（テスト専用のデータベース。表は空にされる）を使い、ないときは飛ばす"
            } else {
                "テスト：`tests/db.test.ts` は毎回新しい DB ファイルにマイグレーションを当ててから使う"
            };
            text + &format!("\n## データベース（{label}）\n\n```sh\n{cmds}```\n\n- 使い方：`import {{ db }} from \"../lib/db.server.ts\"` を `load`・アクション・`+server.ts` で（ブラウザ側からは読み込めない）。例は `app/routes/todos`\n- 接続先：{conn}\n- {tests}\n")
        }
        _ => text,
    }
}

/// For AI assistants (left out with `--no-ai`).
const AI_FILES: &[(&str, &str)] = &[
    ("AGENTS.md", include_str!("../template/AGENTS.md")),
    ("CLAUDE.md", include_str!("../template/CLAUDE.md")),
    (
        ".claude/skills/wingfold-kit/SKILL.md",
        include_str!("../assets/SKILL.md"),
    ),
    (
        ".claude/skills/wingfold-kit/references/llms-full.txt",
        include_str!("../assets/llms-full.txt"),
    ),
];

/// `wingfold create --rust`: a Cargo project whose build.rs calls wingfold_build.
const RUST_FILES: &[(&str, &str)] = &[
    ("Cargo.toml", include_str!("../template-rs/Cargo.toml.tmpl")),
    ("build.rs", include_str!("../template-rs/build.rs")),
    (".gitignore", include_str!("../template-rs/gitignore")),
    ("package.json", include_str!("../template-rs/package.json")),
    (
        "tests/counter.test.ts",
        include_str!("../template-rs/tests/counter.test.ts"),
    ),
    (".dockerignore", include_str!("../template-rs/dockerignore")),
    ("Dockerfile", include_str!("../template-rs/Dockerfile")),
    ("README.md", include_str!("../template-rs/README.md")),
    ("README.ja.md", include_str!("../template-rs/README.ja.md")),
    ("app/wf.json", include_str!("../template-rs/app/wf.json")),
    (
        "app/routes/+layout.rs",
        include_str!("../template-rs/app/routes/+layout.rs"),
    ),
    (
        "app/routes/+layout.wf",
        include_str!("../template-rs/app/routes/+layout.wf"),
    ),
    (
        "app/routes/+page.rs",
        include_str!("../template-rs/app/routes/+page.rs"),
    ),
    (
        "app/routes/+page.wf",
        include_str!("../template-rs/app/routes/+page.wf"),
    ),
    (
        "app/routes/+error.wf",
        include_str!("../template-rs/app/routes/+error.wf"),
    ),
    (
        "app/routes/api/hello/+server.rs",
        include_str!("../template-rs/app/routes/api/hello/+server.rs"),
    ),
    (
        "app/lib/Counter.wf",
        include_str!("../template-rs/app/lib/Counter.wf"),
    ),
    (
        "app/static/favicon.svg",
        include_str!("../template-rs/app/static/favicon.svg"),
    ),
];
const RUST_MAIN: &str = include_str!("../template-rs/src/main.rs");
const RUST_TESTS: &str = include_str!("../template-rs/src/tests.rs");
const RUST_MAIN_SHUTTLE: &str = include_str!("../template-rs/src/main-shuttle.rs");
const RUST_AI_FILES: &[(&str, &str)] = &[
    ("AGENTS.md", include_str!("../template-rs/AGENTS.md")),
    ("CLAUDE.md", include_str!("../template-rs/CLAUDE.md")),
    (
        ".claude/skills/wingfold-kit/SKILL.md",
        include_str!("../assets/SKILL.md"),
    ),
    (
        ".claude/skills/wingfold-kit/references/llms-full.txt",
        include_str!("../assets/llms-full.txt"),
    ),
];

/// Where a Rust app gets wingfold_server and wingfold_build.
pub enum WfSource {
    /// A checkout of Wingfold (`--wingfold-path`).
    Path(std::path::PathBuf),
    /// A git repository (`--wingfold-git` or `WF_GIT`).
    Git(String),
    /// crates.io: `--wingfold-version`, or by default the version of this command.
    Version(String),
}

/// The Rust options of `wingfold create`.
pub struct RustApp {
    pub shuttle: bool,
    pub source: WfSource,
    pub db: Option<Db>,
}

/// `wingfold create --rust --db sqlite`: SQLx over SQLite, migrations applied at start, a page
/// backed by the database. Cargo.toml, main.rs, tests.rs and the rest get the lines in `add_rust_db`.
const RUST_DB_FILES: &[(&str, &str)] = &[
    ("src/db.rs", include_str!("../template-rs-db/src/db.rs")),
    (
        "db/migrations/0001_todos.sql",
        include_str!("../template-rs-db/db/migrations/0001_todos.sql"),
    ),
    (
        "app/routes/todos/+page.rs",
        include_str!("../template-rs-db/app/routes/todos/+page.rs"),
    ),
    (
        "app/routes/todos/+page.wf",
        include_str!("../template-rs-db/app/routes/todos/+page.wf"),
    ),
];
const RUST_DB_PG_FILES: &[(&str, &str)] = &[
    ("src/db.rs", include_str!("../template-rs-db-pg/src/db.rs")),
    (
        "db/migrations/0001_todos.sql",
        include_str!("../template-rs-db-pg/db/migrations/0001_todos.sql"),
    ),
    (
        "app/routes/todos/+page.rs",
        include_str!("../template-rs-db-pg/app/routes/todos/+page.rs"),
    ),
    (
        "app/routes/todos/+page.wf",
        include_str!("../template-rs-db-pg/app/routes/todos/+page.wf"),
    ),
];
const RUST_DB_MYSQL_FILES: &[(&str, &str)] = &[
    (
        "src/db.rs",
        include_str!("../template-rs-db-mysql/src/db.rs"),
    ),
    (
        "db/migrations/0001_todos.sql",
        include_str!("../template-rs-db-mysql/db/migrations/0001_todos.sql"),
    ),
    (
        "app/routes/todos/+page.rs",
        include_str!("../template-rs-db-mysql/app/routes/todos/+page.rs"),
    ),
    (
        "app/routes/todos/+page.wf",
        include_str!("../template-rs-db-mysql/app/routes/todos/+page.wf"),
    ),
];

fn rust_db_files(db: Db) -> &'static [(&'static str, &'static str)] {
    match db {
        Db::Sqlite => RUST_DB_FILES,
        Db::Postgres => RUST_DB_PG_FILES,
        Db::Mysql => RUST_DB_MYSQL_FILES,
    }
}

/// The database test of src/tests.rs: SQLite in memory; PostgreSQL and MySQL on TEST_DATABASE_URL
/// (skipped without it; the table is emptied first).
const RUST_DB_TEST_SQLITE: &str = "\n/// The database in a test: in memory, with the migrations applied (one test: the pool is the process's).\n#[tokio::test]\nasync fn todos() {\n    crate::db::init(\"sqlite::memory:\").await.unwrap();\n    let t = TestApp::new(crate::app());\n    assert_eq!(t.post_form(\"/todos\", &[(\"title\", \"Buy milk\")]).await.status, 200);\n    let r = t.get(\"/todos\").await;\n    assert!(r.text().contains(\"Buy milk\"));\n    let id = r.props()[\"data\"][\"todos\"][0][\"id\"].as_i64().unwrap().to_string();\n    t.post_form(\"/todos?/toggle\", &[(\"id\", &id)]).await;\n    assert_eq!(t.get(\"/todos\").await.props()[\"data\"][\"todos\"][0][\"done\"], true);\n    t.post_form(\"/todos?/remove\", &[(\"id\", &id)]).await;\n    assert!(!t.get(\"/todos\").await.text().contains(\"Buy milk\"));\n    assert_eq!(t.post_form(\"/todos\", &[(\"title\", \" \")]).await.status, 400);\n}\n";
const RUST_DB_TEST_SERVER: &str = "\n/// The database in a test: TEST_DATABASE_URL (a database only for tests; the table is emptied).\n/// Without it the test does nothing.\n#[tokio::test]\nasync fn todos() {\n    let Ok(url) = std::env::var(\"TEST_DATABASE_URL\") else {\n        eprintln!(\"todos: skipped (TEST_DATABASE_URL is not set)\");\n        return;\n    };\n    crate::db::init(&url).await.unwrap();\n    sqlx::query(\"TRUNCATE_SQL\").execute(crate::db::pool()).await.unwrap();\n    let t = TestApp::new(crate::app());\n    assert_eq!(t.post_form(\"/todos\", &[(\"title\", \"Buy milk\")]).await.status, 200);\n    let r = t.get(\"/todos\").await;\n    assert!(r.text().contains(\"Buy milk\"));\n    let id = r.props()[\"data\"][\"todos\"][0][\"id\"].as_i64().unwrap().to_string();\n    t.post_form(\"/todos?/toggle\", &[(\"id\", &id)]).await;\n    assert_eq!(t.get(\"/todos\").await.props()[\"data\"][\"todos\"][0][\"done\"], true);\n    t.post_form(\"/todos?/remove\", &[(\"id\", &id)]).await;\n    assert!(!t.get(\"/todos\").await.text().contains(\"Buy milk\"));\n    assert_eq!(t.post_form(\"/todos\", &[(\"title\", \" \")]).await.status, 400);\n}\n";

fn add_rust_db(path: &str, text: String, db: Db) -> String {
    let url = db.default_url(true);
    let feature = match db {
        Db::Sqlite => "sqlite",
        Db::Postgres => "postgres",
        Db::Mysql => "mysql",
    };
    match path {
        "Cargo.toml" => text.replace(
            "{{extra_deps}}",
            &format!("sqlx = {{ version = \"0.9\", default-features = false, features = [\"runtime-tokio\", \"{feature}\", \"migrate\", \"macros\"] }}\n{{{{extra_deps}}}}"),
        ),
        "src/main.rs" => text
            .replace("wingfold_server::include_app!();", "wingfold_server::include_app!();\n\nmod db;")
            .replace(
                "    wingfold_server::serve(app()).await",
                &format!("    // The database first (DATABASE_URL, {url} by default): db/migrations are applied.\n    db::init(&env().DATABASE_URL).await.map_err(std::io::Error::other)?;\n    wingfold_server::serve(app()).await"),
            ),
        "src/tests.rs" => match db {
            Db::Sqlite => text + RUST_DB_TEST_SQLITE,
            Db::Postgres => text + &RUST_DB_TEST_SERVER.replace("TRUNCATE_SQL", "TRUNCATE todos RESTART IDENTITY"),
            Db::Mysql => text + &RUST_DB_TEST_SERVER.replace("TRUNCATE_SQL", "TRUNCATE TABLE todos"),
        },
        "app/wf.json" => text.replace(
            "  \"env\": {\n",
            &format!("  \"env\": {{\n    \"DATABASE_URL\": {{ \"type\": \"url\", \"default\": \"{url}\" }},\n"),
        ),
        ".gitignore" if db == Db::Sqlite => text + "# The SQLite database (db::init makes it)\nlocal.db\nlocal.db-*\n",
        "README.md" => {
            let (conn, tests) = match db {
                Db::Sqlite => ("`DATABASE_URL` (default `sqlite:local.db`)".to_string(), "`todos` in `src/tests.rs` runs on an in-memory database (`sqlite::memory:`)"),
                _ => (format!("`DATABASE_URL` (default `{url}`). Start a database first; with Docker, see \"Databases\" in the docs"), "`todos` in `src/tests.rs` uses `TEST_DATABASE_URL` (a database only for tests; its table is emptied) and does nothing without it"),
            };
            text + &format!("\n## Database (SQLx and {})\n\n- Use `crate::db::pool()` in `load`, actions and `+server.rs` (`sqlx::query_as(…).fetch_all(db::pool())`). See `app/routes/todos/+page.rs`\n- Migrations: `db/migrations/*.sql` (in name order). They are embedded in the binary; the ones not yet applied run at start\n- Connection: {conn}\n- Tests: {tests}\n", db.label())
        }
        "README.ja.md" => {
            let (conn, tests) = match db {
                Db::Sqlite => ("`DATABASE_URL`（既定は `sqlite:local.db`）".to_string(), "`src/tests.rs` の `todos` はメモリ上の DB（`sqlite::memory:`）で動く"),
                _ => (format!("`DATABASE_URL`（既定は `{url}`）。先にデータベースを起動しておく（Docker での起動はドキュメントの「データベース」）"), "`src/tests.rs` の `todos` は `TEST_DATABASE_URL`（テスト専用のデータベース。表は空にされる）を使い、ないときは何もしない"),
            };
            text + &format!("\n## データベース（SQLx と {}）\n\n- 使い方：`crate::db::pool()` を `load`・アクション・`+server.rs` で（`sqlx::query_as(…).fetch_all(db::pool())`）。例は `app/routes/todos/+page.rs`\n- マイグレーション：`db/migrations/*.sql`（名前の順）。バイナリに埋め込まれ、起動時に当たっていないものだけ当てる\n- 接続先：{conn}\n- テスト：{tests}\n", db.label())
        }
        _ => text,
    }
}

/// A Cargo package name: lower case, `_` and `-`.
fn crate_name(dir: &Path) -> String {
    let n = package_name(dir).replace('.', "-");
    if n.starts_with(|c: char| c.is_ascii_digit()) {
        format!("app-{n}")
    } else {
        n
    }
}

/// Writes a Rust app; the list of files written.
pub fn create_rust(dir: &Path, ai: bool, opts: &RustApp) -> Result<Vec<String>, String> {
    if dir.exists()
        && std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
    {
        return Err(format!(
            "{} is not empty (choose a new folder)",
            dir.display()
        ));
    }
    let name = crate_name(dir);
    let dep = |krate: &str| match &opts.source {
        WfSource::Path(p) => format!(
            "path = {:?}",
            p.join("crates").join(krate).display().to_string()
        ),
        WfSource::Git(url) => format!("git = {url:?}"),
        WfSource::Version(v) => format!("version = {v:?}"),
    };
    let extra = if opts.shuttle {
        "shuttle-runtime = \"0.57\"\nshuttle-axum = \"0.57\"\n"
    } else {
        ""
    };
    let main = if opts.shuttle {
        RUST_MAIN_SHUTTLE
    } else {
        RUST_MAIN
    };
    let mut written = Vec::new();
    let all: Vec<(&str, &str)> = RUST_FILES
        .iter()
        .copied()
        .chain([("src/main.rs", main), ("src/tests.rs", RUST_TESTS)])
        .chain(if ai { RUST_AI_FILES } else { &[] }.iter().copied())
        .chain(opts.db.map(rust_db_files).unwrap_or(&[]).iter().copied())
        .collect();
    for (path, text) in all {
        // Shuttle builds and runs the binary itself: no Dockerfile.
        if opts.shuttle && matches!(path, "Dockerfile" | ".dockerignore") {
            continue;
        }
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let text = match opts.db {
            Some(db) => add_rust_db(path, text.to_string(), db),
            None => text.to_string(),
        };
        let text = text
            .replace("{{wf_build_dep}}", &dep("wingfold_build"))
            .replace("{{wf_dep}}", &dep("wingfold_server"))
            .replace("{{extra_deps}}", extra)
            .replace("{{name}}", &name)
            .replace("{{version}}", VERSION);
        std::fs::write(&target, text).map_err(|e| format!("{}: {e}", target.display()))?;
        written.push(path.to_string());
    }
    Ok(written)
}

/// `--ci github`: `.github/workflows/test.yml`, which checks and tests the app.
pub fn write_ci(dir: &Path, rust: bool, db: Option<Db>) -> Result<String, String> {
    // The databases of tests/db.test.ts and src/tests.rs, on TEST_DATABASE_URL.
    let service = |image: &str, env: &str, port: u16, health: &str| {
        format!("    services:\n      db:\n        image: {image}\n        env:\n          {env}\n        ports: [\"{port}:{port}\"]\n        options: --health-cmd \"{health}\" --health-interval 2s --health-timeout 5s --health-retries 30\n")
    };
    let (services, url) = match db {
        Some(Db::Postgres) => (
            service(
                "postgres:17",
                "POSTGRES_PASSWORD: postgres\n          POSTGRES_DB: test",
                5432,
                "pg_isready -U postgres",
            ),
            Some("postgres://postgres:postgres@localhost:5432/test"),
        ),
        Some(Db::Mysql) => (
            service(
                "mysql:8",
                "MYSQL_ROOT_PASSWORD: root\n          MYSQL_DATABASE: test",
                3306,
                "mysqladmin ping -proot",
            ),
            Some(if rust {
                "mysql://root:root@127.0.0.1:3306/test"
            } else {
                "mysql://root:root@127.0.0.1:3306/test?allowPublicKeyRetrieval=true"
            }),
        ),
        _ => (String::new(), None),
    };
    let env = url.map_or(String::new(), |u| {
        format!("        env:\n          TEST_DATABASE_URL: {u}\n")
    });
    let steps = if rust {
        format!("      - uses: dtolnay/rust-toolchain@stable\n      - uses: Swatinem/rust-cache@v2 # most of the time is compiling\n      - run: npm ci\n      - run: npm test # components, then cargo test\n{env}")
    } else {
        format!("      - run: npm ci\n      - run: npm run build # writes the types that check reads\n      - run: npm run check\n      - run: npm test\n{env}")
    };
    let text = format!("name: test\non:\n  push:\n    branches: [main]\n  pull_request:\n\njobs:\n  test:\n    runs-on: ubuntu-latest\n{services}    steps:\n      - uses: actions/checkout@v7\n      - uses: actions/setup-node@v7\n        with:\n          node-version: 24\n          cache: npm # needs package-lock.json: npm install, and commit it\n{steps}");
    let path = ".github/workflows/test.yml";
    let to = dir.join(path);
    std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| format!("{path}: {e}"))?;
    std::fs::write(&to, text).map_err(|e| format!("{path}: {e}"))?;
    Ok(path.into())
}

/// npm package names: lower case, no spaces.
fn package_name(dir: &Path) -> String {
    let raw = dir
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_else(|| "wf-app".into());
    let name: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let name = name
        .trim_matches(|c| c == '-' || c == '.' || c == '_')
        .to_string();
    if name.is_empty() {
        "wf-app".into()
    } else {
        name
    }
}

/// Writes the app; the list of files written, or what stopped it.
pub fn create(dir: &Path, ai: bool, db: Option<(Db, Orm)>) -> Result<Vec<String>, String> {
    if dir.exists()
        && std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
    {
        return Err(format!(
            "{} is not empty (choose a new folder)",
            dir.display()
        ));
    }
    let name = package_name(dir);
    let mut written = Vec::new();
    let db_files = db.map(|(d, o)| db_files(d, o)).unwrap_or_default();
    for (path, text) in FILES
        .iter()
        .chain(if ai { AI_FILES } else { &[] })
        .chain(db_files.iter())
    {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut text = text
            .replace("{{name}}", &name)
            .replace("{{version}}", VERSION);
        if let Some((d, o)) = db {
            text = add_db(path, text, d, o);
        }
        std::fs::write(&target, text).map_err(|e| format!("{}: {e}", target.display()))?;
        written.push(path.to_string());
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_for_npm() {
        assert_eq!(
            super::package_name(std::path::Path::new("/x/My App")),
            "my-app"
        );
        assert_eq!(
            super::package_name(std::path::Path::new("/x/日本")),
            "wf-app"
        );
    }
}
