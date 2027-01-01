//! Port manager: which process listens on which TCP port, what project it belongs
//! to, and stopping it. No UI code.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Belongs to a project, or is a known dev server.
    Dev,
    /// Databases, caches, web servers, containers.
    Service,
    App,
    /// Part of the operating system: listed, never stopped.
    System,
}

/// One process listening on one TCP port (IPv4 and IPv6 are merged).
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub port: u16,
    pub pid: u32,
    pub name: String,
    /// "Vite", "PostgreSQL", ... or the process name.
    pub what: String,
    pub kind: Kind,
    pub exe: String,
    pub command: String,
    pub project: Option<PathBuf>,
    /// Listens on more than loopback, so other devices may reach it.
    pub exposed: bool,
    pub memory: u64,
    /// Unix seconds; 0 when the OS won't say. Also guards against a reused pid.
    pub started: u64,
    /// The processes that launched it, nearest first.
    pub parents: Vec<String>,
    /// Names of the processes it launched, which stop with it.
    pub children: Vec<String>,
}

fn snapshot() -> Result<System, String> {
    let mut sys = System::new().map_err(|e| format!("couldn't list processes: {e}"))?;
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().without_tasks());
    Ok(sys)
}

/// Every listening TCP port. Processes the OS hides from this user are missing on
/// macOS and Linux, so an absent port isn't proof that it's free: see `is_free`.
pub fn list() -> Result<Vec<Port>, String> {
    let all = listeners::get_all().map_err(|e| format!("couldn't list ports: {e}"))?;
    let mut merged: HashMap<(u16, u32), (String, String, Vec<IpAddr>)> = HashMap::new();
    for l in all {
        if l.protocol != listeners::Protocol::TCP || l.state != listeners::SocketState::Listen {
            continue;
        }
        merged.entry((l.socket.port(), l.process.pid)).or_insert_with(|| (l.process.name, l.process.path, Vec::new())).2.push(l.socket.ip());
    }

    let mut sys = snapshot()?;
    let pids: Vec<Pid> = merged.keys().map(|k| Pid::from_u32(k.1)).collect::<HashSet<_>>().into_iter().collect();
    let details = ProcessRefreshKind::nothing()
        .without_tasks()
        .with_memory()
        .with_cmd(UpdateKind::Always)
        .with_cwd(UpdateKind::Always)
        .with_exe(UpdateKind::Always);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&pids), false, details);

    let mut projects: HashMap<u32, Option<PathBuf>> = HashMap::new();
    let mut out: Vec<Port> = merged
        .into_iter()
        .map(|((port, pid), (name, exe, addrs))| {
            let p = sys.process(Pid::from_u32(pid));
            let args: Vec<String> = p.map(|p| p.cmd().iter().map(|a| a.to_string_lossy().to_string()).collect()).unwrap_or_default();
            let project = projects.entry(pid).or_insert_with(|| project_of(p.and_then(|p| p.cwd()), &args)).clone();
            let (what, kind) = identify(&name, &args.join(" "), project.is_some(), pid);
            Port {
                port,
                pid,
                what,
                kind,
                exe,
                command: args.join(" "),
                project,
                exposed: addrs.iter().any(|a| !is_loopback(a)),
                memory: p.map_or(0, |p| p.memory()),
                started: p.map_or(0, |p| p.start_time()),
                parents: parents(&sys, pid),
                children: tree(&sys, pid).iter().skip(1).filter_map(|c| sys.process(*c)).map(|c| c.name().to_string_lossy().to_string()).collect(),
                name,
            }
        })
        .collect();
    out.sort_by_key(|p| (p.port, p.pid));
    Ok(out)
}

fn is_loopback(a: &IpAddr) -> bool {
    match a {
        IpAddr::V4(v) => v.is_loopback(),
        IpAddr::V6(v) => v.is_loopback() || v.to_ipv4_mapped().is_some_and(|v| v.is_loopback()),
    }
}

/// Can a program bind this port right now? Tries loopback only, which never
/// triggers a firewall prompt.
pub fn is_free(port: u16) -> bool {
    use std::net::{Ipv4Addr, Ipv6Addr, TcpListener};
    let taken = |r: std::io::Result<TcpListener>| r.is_err_and(|e| e.kind() != std::io::ErrorKind::AddrNotAvailable);
    // IPv6 may be switched off; only "in use" counts there.
    let v6 = TcpListener::bind((Ipv6Addr::LOCALHOST, port)).is_err_and(|e| e.kind() == std::io::ErrorKind::AddrInUse);
    port != 0 && !v6 && !taken(TcpListener::bind((Ipv4Addr::LOCALHOST, port)))
}

/// The project a process works on: from its working folder, else from paths in its arguments.
fn project_of(cwd: Option<&Path>, args: &[String]) -> Option<PathBuf> {
    let home = dirs::home_dir();
    let find = |start: &Path| -> Option<PathBuf> {
        // A tool installed in a project: .../app/node_modules/vite/bin/vite.js → .../app
        let start = start.ancestors().filter(|a| a.file_name().is_some_and(|n| n == "node_modules")).last().and_then(Path::parent).unwrap_or(start);
        start
            .ancestors()
            .take(6)
            .take_while(|d| d.parent().is_some() && home.as_deref() != Some(*d))
            .find(|d| crate::inspect::storage::project_kind_of(d).is_some())
            .map(Path::to_path_buf)
    };
    let installed = |p: &Path| p.components().any(|c| {
        let c = c.as_os_str().to_string_lossy();
        matches!(c.as_ref(), "AppData" | "Program Files" | "Program Files (x86)" | "ProgramData" | "Windows" | "Applications" | "Library" | "site-packages") || (c.len() > 1 && c.starts_with('.'))
    });
    cwd.filter(|c| !installed(c)).and_then(find).or_else(|| {
        args.iter().map(Path::new).filter(|p| p.is_absolute() && !installed(p) && p.exists()).find_map(find)
    })
}

/// Never stopped, whatever the user picks: ending these takes the session or the machine down.
fn protected(name: &str, pid: u32) -> bool {
    const NAMES: &[&str] = &[
        "system", "system idle process", "registry", "smss", "csrss", "wininit", "winlogon", "services", "lsass", "lsaiso", "svchost", "explorer",
        "dwm", "spoolsv", "memory compression", "launchd", "kernel_task", "windowserver", "loginwindow", "systemd", "init", "systemd-resolved",
        "systemd-resolve", "rapportd", "controlcenter", "mdnsresponder",
    ];
    pid <= 4 || NAMES.contains(&stem(name).as_str())
}

fn stem(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    n.strip_suffix(".exe").unwrap_or(&n).to_string()
}

/// A readable name and group for a process.
fn identify(name: &str, command: &str, in_project: bool, pid: u32) -> (String, Kind) {
    if protected(name, pid) {
        return (name.to_string(), Kind::System);
    }
    let exe = stem(name);
    const SERVICES: &[(&str, &str)] = &[
        ("postgres", "PostgreSQL"), ("mysqld", "MySQL"), ("mariadbd", "MariaDB"), ("mongod", "MongoDB"), ("redis-server", "Redis"),
        ("memurai", "Memurai"), ("sqlservr", "SQL Server"), ("com.docker.backend", "Docker"), ("com.docker", "Docker"), ("docker-proxy", "Docker"),
        ("dockerd", "Docker"), ("wslrelay", "WSL"), ("nginx", "nginx"), ("httpd", "Apache"), ("caddy", "Caddy"), ("ollama", "Ollama"),
        ("elasticsearch", "Elasticsearch"), ("rabbitmq", "RabbitMQ"), ("memcached", "Memcached"),
    ];
    if let Some(s) = SERVICES.iter().find(|s| exe == s.0) {
        return (s.1.into(), Kind::Service);
    }
    const RUNTIMES: &[(&str, &str)] = &[
        ("node", "Node.js"), ("bun", "Bun"), ("deno", "Deno"), ("python", "Python"), ("ruby", "Ruby"), ("php", "PHP"), ("java", "Java"),
        ("dotnet", ".NET"), ("workerd", "Cloudflare Workers"), ("beam.smp", "Elixir"), ("erl", "Elixir"),
    ];
    // "python3.12" and "pythonw" are Python too.
    let runtime = RUNTIMES.iter().find(|r| exe == r.0 || r.0 == "python" && exe.starts_with("python"));
    if let Some(r) = runtime {
        const TOOLS: &[(&str, &str)] = &[
            ("vite", "Vite"), ("next", "Next.js"), ("nuxt", "Nuxt"), ("nuxi", "Nuxt"), ("astro", "Astro"), ("storybook", "Storybook"),
            ("react-scripts", "Create React App"), ("webpack", "webpack"), ("webpack-dev-server", "webpack"), ("ng", "Angular"), ("@angular", "Angular"),
            ("wrangler", "Wrangler"), ("expo", "Expo"), ("metro", "Metro"), ("remix", "Remix"), ("parcel", "Parcel"), ("gatsby", "Gatsby"),
            ("manage.py", "Django"), ("flask", "Flask"), ("uvicorn", "Uvicorn"), ("gunicorn", "Gunicorn"), ("jupyter", "Jupyter"),
            ("jupyter-lab", "Jupyter"), ("http.server", "Python http.server"), ("rails", "Rails"), ("puma", "Puma"), ("artisan", "Laravel"),
        ];
        let words: HashSet<String> = command
            .split(|c: char| c == '/' || c == '\\' || c.is_whitespace() || c == '"')
            .map(|w| w.trim_end_matches(".js").trim_end_matches(".mjs").trim_end_matches(".cmd").trim_end_matches(".exe").to_ascii_lowercase())
            .collect();
        let tool = TOOLS.iter().find(|t| words.contains(t.0));
        let known = in_project || tool.is_some();
        return (tool.map_or(r.1, |t| t.1).into(), if known { Kind::Dev } else { Kind::App });
    }
    (name.strip_suffix(".exe").unwrap_or(name).to_string(), if in_project { Kind::Dev } else { Kind::App })
}

fn parents(sys: &System, pid: u32) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = sys.process(Pid::from_u32(pid));
    while let Some(p) = cur {
        // Windows reuses pids: a "parent" younger than its child is a stranger.
        let next = p.parent().and_then(|x| sys.process(x)).filter(|q| q.pid() != p.pid() && q.start_time() <= p.start_time());
        if let Some(q) = next {
            out.push(q.name().to_string_lossy().to_string());
        }
        if out.len() >= 5 {
            break;
        }
        cur = next;
    }
    out
}

/// The process and everything it launched, itself first.
fn tree(sys: &System, pid: u32) -> Vec<Pid> {
    let mut kids: HashMap<Pid, Vec<Pid>> = HashMap::new();
    for (id, p) in sys.processes() {
        if let Some(parent) = p.parent().and_then(|x| sys.process(x)) {
            if parent.pid() != *id && parent.start_time() <= p.start_time() {
                kids.entry(parent.pid()).or_default().push(*id);
            }
        }
    }
    let mut out = vec![Pid::from_u32(pid)];
    let mut i = 0;
    while i < out.len() {
        for k in kids.remove(&out[i]).unwrap_or_default() {
            if !out.contains(&k) {
                out.push(k);
            }
        }
        i += 1;
    }
    out
}

/// Stop a process and what it launched. Asks politely first on macOS and Linux
/// (SIGTERM, then SIGKILL after 3 s); Windows has no such request for console programs.
/// `started` must match the listing, so a reused pid is never hit.
pub fn stop(pid: u32, started: u64) -> Result<(), String> {
    let sys = snapshot()?;
    let Some(root) = sys.process(Pid::from_u32(pid)).filter(|p| p.start_time() == started) else {
        return Err("it had already exited".into());
    };
    let name = root.name().to_string_lossy().to_string();
    if protected(&name, pid) {
        return Err(format!("{name} is part of the system"));
    }
    let family = tree(&sys, pid);
    if family.contains(&Pid::from_u32(std::process::id())) {
        return Err(format!("{name} started TidyDeps, so stopping it would close this app"));
    }
    // The parent goes first, so it can't start its children again.
    for (i, id) in family.iter().enumerate() {
        let Some(p) = sys.process(*id) else { continue };
        let sent = p.kill_with(sysinfo::Signal::Term).unwrap_or_else(|| p.kill());
        if i == 0 && !sent {
            return Err(format!("no permission to stop {name}. It may belong to another user or need admin rights"));
        }
    }
    let begun = Instant::now();
    let mut forced = false;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let now = snapshot()?;
        let left: Vec<_> = family
            .iter()
            .filter_map(|id| Some((sys.process(*id)?, now.process(*id)?)))
            .filter(|(old, p)| p.start_time() == old.start_time() && p.status() != ProcessStatus::Zombie)
            .collect();
        if left.is_empty() {
            return Ok(());
        }
        if !forced && begun.elapsed() > Duration::from_secs(3) {
            forced = true;
            for (_, p) in &left {
                p.kill();
            }
        } else if begun.elapsed() > Duration::from_secs(6) {
            let root_left = left.iter().any(|(_, p)| p.pid().as_u32() == pid);
            return if root_left { Err(format!("{name} didn't stop")) } else { Ok(()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn lists_own_listener() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let found = list().unwrap();
        let me = found.iter().find(|p| p.port == port).expect("own port listed");
        assert_eq!(me.pid, std::process::id());
        assert!(!me.exposed);
        assert!(me.started > 0);
        assert!(!is_free(port));
        drop(l);
        // Other tests start processes at the same time, and on macOS such a child can hold a
        // copy of the socket for a moment, so the port may be released a little later.
        let begun = Instant::now();
        while !is_free(port) {
            assert!(begun.elapsed() < Duration::from_secs(5), "port {port} still taken after closing it");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn identifies_tools() {
        let id = |n: &str, c: &str, p| identify(n, c, p, 4000);
        assert_eq!(id("node.exe", r"node D:\code\app\node_modules\vite\bin\vite.js", true), ("Vite".into(), Kind::Dev));
        assert_eq!(id("node", "node /srv/app/node_modules/.bin/next dev", false), ("Next.js".into(), Kind::Dev));
        // "next" inside another word isn't Next.js.
        assert_eq!(id("node.exe", "node nextcloud-sync.js", false), ("Node.js".into(), Kind::App));
        assert_eq!(id("python3.12", "python3.12 manage.py runserver", true), ("Django".into(), Kind::Dev));
        assert_eq!(id("postgres.exe", "", false), ("PostgreSQL".into(), Kind::Service));
        assert_eq!(id("svchost.exe", "", false).1, Kind::System);
        assert_eq!(id("my-api.exe", "", true), ("my-api".into(), Kind::Dev));
        assert_eq!(identify("anything", "", true, 4).1, Kind::System);
    }

    #[test]
    fn finds_the_project_of_a_process() {
        // Not the temp folder: on Windows that's under AppData, which holds installed tools.
        let root = std::env::current_dir().unwrap().join("target").join(format!("ports-test-{}", std::process::id()));
        let app = root.join("shop");
        let tool = app.join("node_modules").join("vite").join("bin");
        std::fs::create_dir_all(&tool).unwrap();
        std::fs::create_dir_all(app.join("src")).unwrap();
        for f in [app.join("package.json"), app.join("node_modules/vite/package.json"), tool.join("vite.js")] {
            std::fs::write(f, "{}").unwrap();
        }
        assert_eq!(project_of(Some(&app.join("src")), &[]), Some(app.clone()));
        assert_eq!(project_of(None, &["node".into(), tool.join("vite.js").to_string_lossy().to_string()]), Some(app));
        assert_eq!(project_of(dirs::home_dir().as_deref(), &[]), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stop_checks_the_start_time_and_never_hits_itself() {
        assert!(stop(std::process::id(), 1).unwrap_err().contains("already exited"));
        let sys = snapshot().unwrap();
        let me = sys.process(Pid::from_u32(std::process::id())).unwrap();
        assert!(stop(std::process::id(), me.start_time()).unwrap_err().contains("started TidyDeps"));
    }

    #[test]
    fn stops_a_process_and_its_children() {
        // A shell that runs a long ping: both have to go.
        let mut child = if cfg!(windows) {
            std::process::Command::new("cmd").args(["/c", "ping -n 60 127.0.0.1 >nul & rem"]).spawn().unwrap()
        } else {
            std::process::Command::new("sh").args(["-c", "sleep 60; true"]).spawn().unwrap()
        };
        std::thread::sleep(Duration::from_millis(700));
        let sys = snapshot().unwrap();
        let family = tree(&sys, child.id());
        assert!(family.len() >= 2, "expected a child process");
        let started = sys.process(Pid::from_u32(child.id())).unwrap().start_time();
        stop(child.id(), started).unwrap();
        let _ = child.wait();
        let now = snapshot().unwrap();
        assert!(family.iter().all(|p| now.process(*p).is_none_or(|p| p.status() == ProcessStatus::Zombie)));
    }
}
