//! Verification: install, typecheck, build and test a checkout in a Docker sandbox.
//!
//! A change set is judged against a *baseline*: the same checks on the
//! unmodified code. It passes if every check that passed before still passes.
//! A check that already failed (a test needing a database, a broken build)
//! can't count for or against a change.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MARK: &str = "__SCUPPER_CHECK__";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub language: String,
    pub image: String,
    /// Run the install in this image instead (then the checks in `image`, on the same files).
    #[serde(default)]
    pub install_image: Option<String>,
    pub install: String,
    /// Check name -> command, in order.
    pub checks: Vec<(String, String)>,
    pub env: BTreeMap<String, String>,
    /// Named Docker volumes for package caches.
    pub caches: BTreeMap<String, String>,
    /// Containers the checks need (a database), started fresh for every run.
    #[serde(default)]
    pub services: Vec<Service>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Service {
    pub image: String,
    /// Host names the checks reach it by.
    pub aliases: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// `<env name="X" value="Y"/>` entries of a phpunit.xml.
fn phpunit_env(root: &Path) -> BTreeMap<String, String> {
    let text = ["phpunit.xml", "phpunit.xml.dist"]
        .iter()
        .find_map(|f| std::fs::read_to_string(root.join(f)).ok())
        .unwrap_or_default();
    let re = Regex::new(r#"<(?:env|server)\s+name="([A-Z_]+)"\s+value="([^"]*)""#).unwrap();
    re.captures_iter(&text).map(|c| (c[1].to_string(), c[2].to_string())).collect()
}

/// `KEY=value` lines of a dotenv file.
fn dotenv(path: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches('"').to_string()))
        .collect()
}

/// The database a Laravel test suite needs: the container, the app's environment, and the
/// shell to run before the tests (the PDO driver, then wait until the database answers).
pub struct Database {
    pub service: Service,
    pub env: BTreeMap<String, String>,
    pub setup: String,
}

/// The MySQL or Postgres a Laravel test suite expects, if it expects one: credentials from
/// phpunit.xml (which may force them), host names from phpunit.xml and the env files.
pub fn laravel_database(root: &Path) -> Option<Database> {
    let unit = phpunit_env(root);
    let testing = dotenv(&root.join(".env.testing"));
    let example = dotenv(&root.join(".env.example"));
    let connection = unit
        .get("DB_CONNECTION")
        .or(testing.get("DB_CONNECTION"))
        .or(example.get("DB_CONNECTION"))
        .cloned()
        .unwrap_or_else(|| "mysql".into());
    // Custom connection names (`mysql_testing`) name their driver; sqlite needs nothing.
    let postgres = connection.contains("pgsql") || connection.contains("postgres");
    if !(postgres || connection.contains("mysql") || connection.contains("mariadb")) {
        return None;
    }
    let database = unit.get("DB_DATABASE").cloned().unwrap_or_else(|| "testing".into());
    let default_user = if postgres { "scupper" } else { "root" };
    let user = unit.get("DB_USERNAME").cloned().unwrap_or_else(|| default_user.into());
    let password = unit.get("DB_PASSWORD").cloned().unwrap_or_else(|| "scupper".into());
    let host = unit.get("DB_HOST").cloned().unwrap_or_else(|| "scupper-db".into());
    let mut aliases: Vec<String> = ["scupper-db".to_string(), host.clone()]
        .into_iter()
        .chain([testing.get("DB_HOST"), example.get("DB_HOST")].into_iter().flatten().cloned())
        .filter(|h| !h.is_empty() && h != "127.0.0.1" && h != "localhost")
        .collect();
    aliases.sort();
    aliases.dedup();
    let (image, port, db_env, driver, dsn) = if postgres {
        // pgvector's image is Postgres 16 with the vector extension; contrib ones (pg_trgm) come with it.
        (
            "pgvector/pgvector:pg16",
            "5432",
            map(&[("POSTGRES_DB", &database), ("POSTGRES_USER", &user), ("POSTGRES_PASSWORD", &password)]),
            "pgsql",
            format!("pgsql:host={host};port=5432;dbname={database}"),
        )
    } else {
        let mut env = map(&[("MYSQL_DATABASE", &database)]);
        if user == "root" {
            env.insert("MYSQL_ROOT_PASSWORD".into(), password.clone());
        } else {
            env.insert("MYSQL_ROOT_PASSWORD".into(), "scupper-root".into());
            env.insert("MYSQL_USER".into(), user.clone());
            env.insert("MYSQL_PASSWORD".into(), password.clone());
        }
        ("mysql:8.0", "3306", env, "mysql", format!("mysql:host={host};port=3306"))
    };
    let app_env = map(&[
        ("DB_CONNECTION", driver),
        ("DB_HOST", &host),
        ("DB_PORT", port),
        ("DB_DATABASE", &database),
        ("DB_USERNAME", &user),
        ("DB_PASSWORD", &password),
    ]);
    // pdo_mysql builds from the php image's bundled sources; pdo_pgsql needs libpq's headers first.
    let install = if postgres {
        "(php -m | grep -qi pdo_pgsql || ((apt-get update -qq && apt-get install -y -qq libpq-dev) >/dev/null 2>&1 && docker-php-ext-install pdo_pgsql >/dev/null 2>&1))"
    } else {
        "(php -m | grep -qi pdo_mysql || docker-php-ext-install pdo_mysql >/dev/null 2>&1)"
    };
    let setup = format!(
        "{install} && for i in $(seq 1 60); do php -r 'try {{ new PDO(\"{dsn}\", \"{user}\", \"{password}\"); exit(0); }} catch (Throwable $e) {{ exit(1); }}' && break; sleep 2; done; "
    );
    Some(Database { service: Service { image: image.into(), aliases, env: db_env }, env: app_env, setup })
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Outcome {
    pub language: String,
    pub install_ok: bool,
    pub checks: BTreeMap<String, bool>,
    pub timed_out: bool,
    pub log_tail: String,
    /// Per-test results of test checks that report them (JUnit), by check name.
    #[serde(default)]
    pub tests: BTreeMap<String, TestRun>,
}

/// One test suite run: how many tests ran, and which failed.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct TestRun {
    pub total: u64,
    pub failed: std::collections::BTreeSet<String>,
}

impl TestRun {
    pub fn passed(&self) -> u64 {
        self.total.saturating_sub(self.failed.len() as u64)
    }
}

/// Summarise a JUnit report into `__SCUPPER_TESTS__`/`__SCUPPER_FAILED__` lines, with PHP itself.
const JUNIT_SUMMARY: &str = r#"php -r '$x = @simplexml_load_file("/tmp/junit.xml"); if (!$x) exit(0); $n = 0; $f = []; foreach ($x->xpath("//testcase") as $t) { $n++; if (isset($t->failure) || isset($t->error)) { $f[] = $t["class"] . "::" . $t["name"]; } } echo "__SCUPPER_TESTS__ test $n " . count($f) . "
"; foreach ($f as $id) { echo "__SCUPPER_FAILED__ test $id
"; }'"#;

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());

fn node_major(root: &Path, pkg: &Value) -> u64 {
    for f in [".nvmrc", ".node-version"] {
        if let Ok(t) = std::fs::read_to_string(root.join(f))
            && let Some(m) = DIGITS.find(&t)
        {
            return m.as_str().parse().unwrap_or(22);
        }
    }
    pkg.pointer("/engines/node")
        .and_then(Value::as_str)
        .and_then(|s| DIGITS.find(s))
        .and_then(|m| m.as_str().parse::<u64>().ok())
        .map(|n| n.max(18))
        .unwrap_or(22)
}

fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

pub fn ts_plan(root: &Path) -> Option<Plan> {
    let pkg = read_json(&root.join("package.json"));
    if pkg.is_null() {
        return None;
    }
    let scripts = pkg.get("scripts").and_then(Value::as_object).cloned().unwrap_or_default();
    let has_dep =
        |n: &str| ["dependencies", "devDependencies"].iter().any(|k| pkg.get(*k).and_then(|d| d.get(n)).is_some());
    let (install, run) = if root.join("pnpm-lock.yaml").exists() {
        ("corepack enable >/dev/null 2>&1; pnpm install --frozen-lockfile", "pnpm run")
    } else if root.join("yarn.lock").exists() {
        ("yarn install --frozen-lockfile --non-interactive", "yarn run")
    } else if root.join("package-lock.json").exists() {
        ("npm ci --no-audit --no-fund", "npm run")
    } else {
        ("npm install --no-audit --no-fund", "npm run")
    };
    let mut checks = Vec::new();
    if let Some(name) = ["typecheck", "type-check", "check-types", "types"].iter().find(|n| scripts.contains_key(**n)) {
        checks.push(("typecheck".into(), format!("{run} {name}")));
    } else if root.join("tsconfig.json").exists() && has_dep("typescript") && !has_dep("nuxt") {
        checks.push(("typecheck".into(), "npx --no-install tsc --noEmit -p .".into()));
    }
    if scripts.contains_key("build") {
        checks.push(("build".into(), format!("{run} build")));
    }
    let test = scripts.get("test").and_then(Value::as_str).unwrap_or("");
    if !test.is_empty() && !test.contains("no test specified") {
        checks.push(("test".into(), format!("{run} test")));
    }
    Some(Plan {
        language: "ts".into(),
        image: format!("node:{}-bookworm", node_major(root, &pkg)),
        install_image: None,
        install: install.into(),
        checks,
        env: map(&[("CI", "true"), ("NODE_OPTIONS", "--max-old-space-size=3072")]),
        caches: map(&[("scupper-cache-npm", "/root/.npm"), ("scupper-cache-yarn", "/usr/local/share/.cache/yarn")]),
        services: Vec::new(),
    })
}

/// The PHP version a project runs on: from the locked Laravel version, else the
/// highest base version in `require.php` (`^7.3|^8.0` -> 8.0), else 8.3.
/// Running an old app on the newest PHP fails on deprecations, not on our edits.
pub fn php_version(composer: &Value, lock: &Value) -> String {
    let laravel = lock
        .get("packages")
        .and_then(Value::as_array)
        .and_then(|ps| ps.iter().find(|p| p["name"] == "laravel/framework"))
        .and_then(|p| p["version"].as_str())
        .and_then(|v| DIGITS.find(v))
        .and_then(|m| m.as_str().parse::<u32>().ok());
    if let Some(major) = laravel {
        return match major {
            0..=7 => "7.4",
            8 => "8.0",
            9 => "8.1",
            10 => "8.2",
            11 => "8.3",
            _ => "8.4",
        }
        .into();
    }
    let constraint = composer.pointer("/require/php").and_then(Value::as_str).unwrap_or("");
    static BASE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)\.(\d+)").unwrap());
    BASE.captures_iter(constraint)
        .filter_map(|c| Some((c[1].parse::<u32>().ok()?, c[2].parse::<u32>().ok()?)))
        .max()
        .map(|(a, b)| if (a, b) < (7, 4) { "7.4".to_string() } else { format!("{a}.{b}") })
        .unwrap_or_else(|| "8.3".into())
}

pub fn php_plan(root: &Path) -> Option<Plan> {
    let composer = read_json(&root.join("composer.json"));
    if composer.is_null() {
        return None;
    }
    let requires =
        |n: &str| ["require", "require-dev"].iter().any(|k| composer.get(*k).and_then(|d| d.get(n)).is_some());
    let dirs: Vec<&str> =
        ["app", "src", "routes", "config", "database", "tests"].into_iter().filter(|d| root.join(d).is_dir()).collect();
    let dirs = if dirs.is_empty() { ".".to_string() } else { dirs.join(" ") };
    let mut checks = vec![(
        "php-lint".to_string(),
        format!("find {dirs} -name '*.php' -not -path '*/vendor/*' -print0 | xargs -0 -n1 -P4 php -l >/dev/null"),
    )];
    if requires("laravel/framework") {
        // Booting and listing routes are separate checks: an app whose routes need
        // secrets (a service with a required API key) still proves it boots.
        checks.push((
            "artisan-boot".into(),
            "cp -n .env.example .env 2>/dev/null; php artisan key:generate --force >/dev/null && php artisan list >/dev/null".into(),
        ));
        checks.push(("artisan-routes".into(), "php artisan route:list >/dev/null".into()));
    }
    if root.join("phpunit.xml").exists() || root.join("phpunit.xml.dist").exists() {
        let runner = if requires("pestphp/pest") { "vendor/bin/pest" } else { "vendor/bin/phpunit" };
        // Large suites exhaust PHP's default 128 MB.
        let mut test = format!("php -d memory_limit=-1 {runner}");
        if let Some(db) = laravel_database(root).filter(|_| requires("laravel/framework")) {
            test = format!("{}{test}", db.setup);
        }
        // Per-test results, so a suite that already has a few failures still counts.
        let test = format!(
            "{test} --log-junit /tmp/junit.xml; rc=$?; {JUNIT_SUMMARY} > /tmp/test.results 2>/dev/null; exit $rc"
        );
        checks.push(("test".into(), test));
    }
    let database = if requires("laravel/framework") && checks.iter().any(|(n, _)| n == "test") {
        laravel_database(root)
    } else {
        None
    };
    let mut env = map(&[("COMPOSER_CACHE_DIR", "/tmp/composer-cache"), ("APP_ENV", "testing")]);
    if let Some(db) = &database {
        env.extend(db.env.clone());
    }
    Some(Plan {
        language: "php".into(),
        image: format!("php:{}-cli", php_version(&composer, &read_json(&root.join("composer.lock")))),
        // Composer's own image installs; the checks run on the project's PHP version.
        install_image: Some("composer:2".into()),
        install: "composer install --no-interaction --no-progress --ignore-platform-reqs --no-scripts".into(),
        checks,
        env,
        caches: map(&[("scupper-cache-composer", "/tmp/composer-cache")]),
        services: database.map(|d| vec![d.service]).unwrap_or_default(),
    })
}

pub fn py_plan(root: &Path) -> Option<Plan> {
    let pyproject = root.join("pyproject.toml").exists();
    let reqs: Vec<String> = std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| n.starts_with("requirements") && n.ends_with(".txt"))
        .collect();
    if !pyproject && reqs.is_empty() {
        return None;
    }
    let install = if pyproject {
        "pip install -q -e '.[dev]' 2>/dev/null || pip install -q -e .".to_string()
    } else {
        reqs.iter().map(|r| format!("pip install -q -r {r}")).collect::<Vec<_>>().join(" && ")
    };
    let mut checks =
        vec![("compile".to_string(), "python -m compileall -q -x '/(\\.venv|venv|node_modules)/' .".to_string())];
    if root.join("tests").is_dir() || root.join("test").is_dir() {
        checks.push(("test".into(), "pip install -q pytest >/dev/null 2>&1; python -m pytest -q -x".into()));
    }
    Some(Plan {
        language: "py".into(),
        image: "python:3.12-slim".into(),
        install_image: None,
        install,
        checks,
        env: BTreeMap::new(),
        caches: map(&[("scupper-cache-pip", "/root/.cache/pip")]),
        services: Vec::new(),
    })
}

pub fn plan_for(root: &Path, language: &str) -> Option<Plan> {
    match language {
        "ts" => ts_plan(root),
        "php" => php_plan(root),
        "py" => py_plan(root),
        _ => None,
    }
}

/// The shell script the container runs: install, then each check, with markers to parse.
fn install_script(plan: &Plan) -> String {
    [
        // Links to the original repo's node_modules/vendor (used for scanning) aren't valid in here.
        "for d in node_modules vendor .venv; do [ -L \"$d\" ] && rm -f \"$d\"; done".to_string(),
        format!(
            "( {} ) > /tmp/install.log 2>&1; echo \"{MARK} install $?\"; tail -n 30 /tmp/install.log",
            plan.install
        ),
    ]
    .join("\n")
}

fn checks_script(plan: &Plan) -> String {
    let mut lines: Vec<String> = plan
        .checks
        .iter()
        .map(|(name, cmd)| {
            format!(
                "( {cmd} ) > /tmp/{name}.log 2>&1; rc=$?; echo \"{MARK} {name} $rc\"; [ -f /tmp/{name}.results ] && cat /tmp/{name}.results; [ $rc -ne 0 ] && tail -n 40 /tmp/{name}.log"
            )
        })
        .collect();
    lines.push("true".into());
    lines.join("\n")
}

pub fn script(plan: &Plan) -> String {
    format!("{}\n{}", install_script(plan), checks_script(plan))
}

/// Parse a container's output into an outcome.
pub fn parse(plan: &Plan, output: &str, timed_out: bool) -> Outcome {
    let re = Regex::new(&format!(r"{MARK} (\S+) (\d+)")).unwrap();
    let marks: BTreeMap<String, String> =
        re.captures_iter(output).map(|c| (c[1].to_string(), c[2].to_string())).collect();
    let tail: String = output.chars().rev().take(4000).collect::<Vec<_>>().into_iter().rev().collect();
    let mut tests: BTreeMap<String, TestRun> = BTreeMap::new();
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("__SCUPPER_TESTS__ ") {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if let [check, total, _] = parts.as_slice() {
                tests.entry(check.to_string()).or_default().total = total.parse().unwrap_or(0);
            }
        } else if let Some(rest) = line.strip_prefix("__SCUPPER_FAILED__ ")
            && let Some((check, id)) = rest.split_once(' ')
        {
            tests.entry(check.to_string()).or_default().failed.insert(id.trim().to_string());
        }
    }
    Outcome {
        language: plan.language.clone(),
        install_ok: marks.get("install").map(String::as_str) == Some("0"),
        checks: plan.checks.iter().map(|(n, _)| (n.clone(), marks.get(n).map(String::as_str) == Some("0"))).collect(),
        timed_out,
        log_tail: tail,
        tests,
    }
}

/// One `docker run`, killed after `timeout`. Returns its output and whether it timed out.
fn docker(
    plan: &Plan,
    image: &str,
    network: &str,
    mounts: &[String],
    script: &str,
    timeout: Duration,
) -> Result<(String, bool), String> {
    let mut cmd = Command::new("docker");
    cmd.args(["run", "--rm", "--network", network, "--memory", "6g", "--security-opt", "no-new-privileges"]);
    for (k, v) in &plan.env {
        cmd.args(["-e", &format!("{k}={v}")]);
    }
    for (name, path) in &plan.caches {
        cmd.args(["-v", &format!("{name}:{path}")]);
    }
    for m in mounts {
        cmd.args(["-v", m]);
    }
    cmd.args(["-w", "/work", image, "sh", "-c", script]);
    let child = cmd
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("docker isn't available: {e}"))?;
    let id = child.id();
    let waiter = std::thread::spawn(move || child.wait_with_output());
    let start = std::time::Instant::now();
    let mut timed_out = false;
    while !waiter.is_finished() {
        if start.elapsed() > timeout {
            let _ = Command::new("kill").arg(id.to_string()).status();
            timed_out = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let out = waiter.join().map_err(|_| "docker run panicked".to_string())?.map_err(|e| e.to_string())?;
    Ok((format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)), timed_out))
}

/// Start a plan's services on a private network. Returns the network and the containers to remove.
fn start_services(plan: &Plan, tag: &str) -> Result<(String, Vec<String>), String> {
    let network = format!("scupper-net-{tag}");
    let out = Command::new("docker").args(["network", "create", &network]).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("docker network create failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let mut started = Vec::new();
    for (i, svc) in plan.services.iter().enumerate() {
        let name = format!("scupper-svc-{tag}-{i}");
        let mut cmd = Command::new("docker");
        // No --rm: if it stops early, its exit status and logs are still there to report.
        cmd.args(["run", "-d", "--name", &name, "--network", &network, "--memory", "2g"]);
        for a in &svc.aliases {
            cmd.args(["--network-alias", a]);
        }
        for (k, v) in &svc.env {
            cmd.args(["-e", &format!("{k}={v}")]);
        }
        cmd.arg(&svc.image);
        let out = cmd.output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            stop_services(&network, &started);
            return Err(format!("couldn't start {}: {}", svc.image, String::from_utf8_lossy(&out.stderr).trim()));
        }
        started.push(name);
    }
    Ok((network, started))
}

fn stop_services(network: &str, containers: &[String]) {
    for c in containers {
        let _ = Command::new("docker").args(["rm", "-f", c]).output();
    }
    let _ = Command::new("docker").args(["network", "rm", network]).output();
}

/// Run a plan against a private copy of `checkout` in Docker (the checkout is mounted read-only).
/// Services (a database) start fresh for each run, on a network only this run uses.
pub fn run(checkout: &Path, plan: &Plan, timeout: Duration) -> Result<Outcome, String> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tag = format!("{}-{nanos}", std::process::id());
    let (network, services) =
        if plan.services.is_empty() { ("bridge".to_string(), Vec::new()) } else { start_services(plan, &tag)? };
    let result = run_on(checkout, plan, timeout, &network, &tag);
    // A service that stopped during the run (a database that couldn't start, say for lack of
    // disk space) makes the results meaningless: say so instead of judging the change by them.
    let dead: Vec<String> = services
        .iter()
        .zip(&plan.services)
        .filter_map(|(name, svc)| {
            let state = Command::new("docker")
                .args(["inspect", "-f", "{{.State.Running}}", name])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            (state != "true").then(|| {
                let logs = Command::new("docker").args(["logs", "--tail", "4", name]).output().ok();
                let tail = logs
                    .map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
                    .unwrap_or_default();
                format!("{} stopped during verification: {}", svc.image, tail.trim())
            })
        })
        .collect();
    if !services.is_empty() {
        stop_services(&network, &services);
    }
    if !dead.is_empty() {
        return Err(dead.join("; "));
    }
    result
}

fn run_on(checkout: &Path, plan: &Plan, timeout: Duration, network: &str, tag: &str) -> Result<Outcome, String> {
    let src = checkout.canonicalize().map_err(|e| e.to_string())?;
    let src_mount = format!("{}:/src:ro", src.display());
    let copy = "mkdir -p /work && cp -a /src/. /work/";
    let Some(install_image) = &plan.install_image else {
        let (text, timed_out) =
            docker(plan, &plan.image, network, &[src_mount], &format!("{copy} && {}", script(plan)), timeout)?;
        return Ok(parse(plan, &text, timed_out));
    };
    // Two containers on one work volume: install (on the default network), then the checks.
    let volume = format!("scupper-work-{tag}");
    let work = format!("{volume}:/work");
    let started = std::time::Instant::now();
    let result = (|| {
        let (mut text, timed_out) = docker(
            plan,
            install_image,
            "bridge",
            &[src_mount, work.clone()],
            &format!("{copy} && {}", install_script(plan)),
            timeout,
        )?;
        if !timed_out {
            let left = timeout.saturating_sub(started.elapsed());
            let (checks, timed_out) =
                docker(plan, &plan.image, network, std::slice::from_ref(&work), &checks_script(plan), left)?;
            text.push_str(&checks);
            return Ok(parse(plan, &text, timed_out));
        }
        Ok(parse(plan, &text, true))
    })();
    let _ = Command::new("docker").args(["volume", "rm", "-f", &volume]).output();
    result
}

/// Did anything that worked on the baseline stop working?
pub fn judge(baseline: &Outcome, after: &Outcome) -> Vec<String> {
    let mut problems = Vec::new();
    if baseline.install_ok && !after.install_ok {
        problems.push(format!("{}: install broke", after.language));
    }
    for (name, ok) in &baseline.checks {
        if *ok && !after.checks.get(name).copied().unwrap_or(false) {
            problems.push(format!("{}: `{name}` passed before and fails now", after.language));
        } else if !*ok && let Some(before) = baseline.tests.get(name).filter(|t| t.passed() > 0) {
            // The suite already had failures: compare test by test.
            match after.tests.get(name) {
                None => problems.push(format!("{}: `{name}` didn't run to the end", after.language)),
                Some(now) => {
                    let new: Vec<&String> = now.failed.difference(&before.failed).collect();
                    if !new.is_empty() {
                        let shown: Vec<&str> = new.iter().take(5).map(|s| s.as_str()).collect();
                        problems.push(format!(
                            "{}: {} test(s) that passed before fail now: {}{}",
                            after.language,
                            new.len(),
                            shown.join(", "),
                            if new.len() > 5 { ", ..." } else { "" }
                        ));
                    } else if now.total + 10 < before.total {
                        problems.push(format!(
                            "{}: `{name}` ran {} tests, {} before",
                            after.language, now.total, before.total
                        ));
                    }
                }
            }
        }
    }
    problems
}

/// Does the baseline prove anything? At least one check passed (lint needs no install), or a
/// test suite with some failures still had passing tests to compare.
pub fn comparable(baseline: &Outcome) -> bool {
    baseline.checks.values().any(|ok| *ok) || baseline.tests.values().any(|t| t.passed() > 0)
}

/// The checks that prove a change, as words: `php-lint`, `test (594 of 602 tests)`.
pub fn evidence(baseline: &Outcome) -> Vec<String> {
    baseline
        .checks
        .iter()
        .filter_map(|(name, ok)| match baseline.tests.get(name) {
            Some(t) if !*ok && t.passed() > 0 => Some(format!("{name} ({} of {} tests)", t.passed(), t.total)),
            _ if *ok => Some(name.clone()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Plan {
        Plan {
            language: "php".into(),
            image: "composer:2".into(),
            install_image: None,
            install: "composer install".into(),
            checks: vec![("php-lint".into(), "true".into()), ("test".into(), "vendor/bin/phpunit".into())],
            env: BTreeMap::new(),
            caches: BTreeMap::new(),
            services: Vec::new(),
        }
    }

    #[test]
    fn outcomes_are_judged_against_the_baseline() {
        let p = plan();
        let base = parse(&p, &format!("{MARK} install 0\n{MARK} php-lint 0\n{MARK} test 1\n"), false);
        assert!(base.install_ok && base.checks["php-lint"] && !base.checks["test"] && comparable(&base));
        let same = parse(&p, &format!("{MARK} install 0\n{MARK} php-lint 0\n{MARK} test 1\n"), false);
        assert!(judge(&base, &same).is_empty()); // a test that already failed doesn't count
        let broke = parse(&p, &format!("{MARK} install 0\n{MARK} php-lint 2\n{MARK} test 0\n"), false);
        assert_eq!(judge(&base, &broke), ["php: `php-lint` passed before and fails now"]);
        let nothing = parse(&p, &format!("{MARK} install 1\n"), false);
        assert!(!comparable(&nothing));
        // A failed install still leaves lint as evidence.
        let lint_only = parse(&p, &format!("{MARK} install 1\n{MARK} php-lint 0\n{MARK} test 1\n"), false);
        assert!(comparable(&lint_only));
    }

    #[test]
    fn a_suite_with_failures_is_compared_test_by_test() {
        let p = plan();
        let run = |extra: &str| {
            parse(
                &p,
                &format!(
                    "{MARK} install 0\n{MARK} php-lint 0\n{MARK} test 1\n__SCUPPER_TESTS__ test 4 1\n__SCUPPER_FAILED__ test T::needs_secret\n{extra}"
                ),
                false,
            )
        };
        let base = run("");
        assert!(comparable(&base));
        assert_eq!(evidence(&base), ["php-lint", "test (3 of 4 tests)"]);
        assert!(judge(&base, &run("")).is_empty()); // the same test still fails: fine
        let mut worse = run("__SCUPPER_FAILED__ test T::orders\n");
        worse.tests.get_mut("test").unwrap().total = 4;
        assert_eq!(judge(&base, &worse), ["php: 1 test(s) that passed before fail now: T::orders"]);
        let crashed = parse(&p, &format!("{MARK} install 0\n{MARK} php-lint 0\n{MARK} test 255\n"), false);
        assert_eq!(judge(&base, &crashed), ["php: `test` didn't run to the end"]);
    }

    #[test]
    fn a_laravel_suite_gets_the_mysql_it_expects() {
        let dir = tempfile::tempdir().unwrap();
        // phpunit.xml forces credentials; the env files name the host the app uses.
        std::fs::write(
            dir.path().join("phpunit.xml"),
            r#"<phpunit><php><env name="DB_DATABASE" value="testing" force="true"/><env name="DB_HOST" value="db" force="true"/><env name="DB_USERNAME" value="root" force="true"/></php></phpunit>"#,
        )
        .unwrap();
        std::fs::write(dir.path().join(".env.example"), "DB_CONNECTION=mysql\nDB_HOST=mysql\nDB_DATABASE=shop\n")
            .unwrap();
        std::fs::write(dir.path().join(".env.testing"), "DB_CONNECTION=mysql_testing\n").unwrap();
        let db = laravel_database(dir.path()).unwrap();
        let (svc, env) = (db.service, db.env);
        assert_eq!(svc.image, "mysql:8.0");
        assert_eq!(svc.aliases, ["db", "mysql", "scupper-db"]);
        assert_eq!(svc.env["MYSQL_DATABASE"], "testing");
        assert_eq!(svc.env["MYSQL_ROOT_PASSWORD"], env["DB_PASSWORD"]);
        assert_eq!((env["DB_HOST"].as_str(), env["DB_USERNAME"].as_str()), ("db", "root"));
        // Postgres: the pgvector image, the suite's credentials, pdo_pgsql installed first.
        std::fs::write(
            dir.path().join("phpunit.xml"),
            r#"<env name="DB_CONNECTION" value="pgsql"/><env name="DB_HOST" value="db"/><env name="DB_USERNAME" value="sail"/><env name="DB_PASSWORD" value="password"/>"#,
        )
        .unwrap();
        let pg = laravel_database(dir.path()).unwrap();
        assert_eq!(pg.service.image, "pgvector/pgvector:pg16");
        assert_eq!(pg.service.env["POSTGRES_USER"], "sail");
        assert_eq!((pg.env["DB_CONNECTION"].as_str(), pg.env["DB_PORT"].as_str()), ("pgsql", "5432"));
        assert!(pg.setup.contains("pdo_pgsql") && pg.setup.contains("pgsql:host=db;port=5432;dbname=testing"));
        // A suite on SQLite needs nothing.
        std::fs::write(dir.path().join("phpunit.xml"), r#"<env name="DB_CONNECTION" value="sqlite"/>"#).unwrap();
        assert!(laravel_database(dir.path()).is_none());
    }

    #[test]
    fn php_runs_on_the_projects_own_version() {
        let lock = |v: &str| serde_json::json!({"packages": [{"name": "laravel/framework", "version": v}]});
        let none = Value::Null;
        assert_eq!(php_version(&none, &lock("v8.83.27")), "8.0");
        assert_eq!(php_version(&none, &lock("v11.9.0")), "8.3");
        let c = |r: &str| serde_json::json!({"require": {"php": r}});
        assert_eq!(php_version(&c("^7.3|^8.0"), &none), "8.0");
        assert_eq!(php_version(&c(">=7.1"), &none), "7.4");
        assert_eq!(php_version(&none, &none), "8.3");
    }

    #[test]
    fn plans_follow_the_project() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts": {"build": "vite build", "test": "vitest"}, "devDependencies": {"typescript": "5"}}"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("yarn.lock"), "").unwrap();
        std::fs::write(dir.path().join("tsconfig.json"), "{}").unwrap();
        std::fs::write(dir.path().join(".nvmrc"), "20\n").unwrap();
        let p = ts_plan(dir.path()).unwrap();
        assert_eq!(p.image, "node:20-bookworm");
        assert!(p.install.starts_with("yarn install"));
        let names: Vec<&str> = p.checks.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["typecheck", "build", "test"]);
        assert!(script(&p).contains(&format!("{MARK} build")));
    }
}
