use aac_status::produce::graphics::{self, GraphicsCard};
use serde_json::{Map, Value as Json, json};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone)]
pub(crate) struct BrowserState {
    pub caps: Json,
    pub browsers: Vec<Json>,
    pub records: Vec<Json>,
    pub graphics: Option<Vec<GraphicsCard>>,
    pub mem_gb: Option<f64>,
    pub display_problem: Option<String>,
    pub p1000: bool,
    pub intel: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn read_browser_state(
    config_path: &std::path::Path,
    browser_dir: &std::path::Path,
    record_dir: Option<&std::path::Path>,
    browser_prefix: &str,
    record_prefix: Option<&str>,
    mem_gb: Option<f64>,
    graphics: Option<Vec<GraphicsCard>>,
    display_problem: Option<String>,
) -> Result<BrowserState, String> {
    let caps = read_json(config_path, "browser-check caps")?;
    let browsers = read_session_registry(browser_dir, "browser-check browsers", browser_prefix)?;
    let records = match (record_dir, record_prefix) {
        (Some(path), Some(prefix)) => {
            read_session_registry(path, "browser-check recordings", prefix)?
        }
        _ => Vec::new(),
    };
    Ok(BrowserState {
        caps,
        browsers,
        records,
        graphics,
        mem_gb,
        display_problem,
        p1000: config_path.ends_with("p1000-agent.json"),
        intel: config_path.ends_with("intel-agent.json"),
    })
}

fn read_json(path: &std::path::Path, what: &str) -> Result<Json, String> {
    let bytes = std::fs::read(path).map_err(|error| {
        format!(
            "{what} state file {} is unreadable: {error}",
            path.display()
        )
    })?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err(format!(
            "{what} state file {} is too large.",
            path.display()
        ));
    }
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("{what} state file {} is damaged: {error}", path.display()))
}

fn read_session_registry(
    dir: &std::path::Path,
    what: &str,
    prefix: &str,
) -> Result<Vec<Json>, String> {
    let entries = std::fs::read_dir(dir).map_err(|error| {
        format!(
            "{what} state directory {} is unreadable: {error}",
            dir.display()
        )
    })?;
    let mut rows = Vec::new();
    let mut bytes = 0usize;
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!(
                "{what} state directory {} is unreadable: {error}",
                dir.display()
            )
        })?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json")
            || !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(prefix))
        {
            continue;
        }
        let mut row = read_json(&path, what)?;
        if row.is_object() {
            bytes += path.metadata().map_or(0, |meta| meta.len() as usize);
            if bytes > 16 * 1024 * 1024 {
                return Err(format!(
                    "{what} state directory {} is too large.",
                    dir.display()
                ));
            }
            if let Some(object) = row.as_object_mut() {
                object.insert(
                    "_mtime".to_owned(),
                    path.metadata()
                        .ok()
                        .and_then(|meta| meta.modified().ok())
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(Json::Null, |time| Json::from(time.as_secs_f64())),
                );
            }
            rows.push(row);
        }
    }
    rows.sort_by(|a, b| {
        let a = a["id"].as_str().unwrap_or("");
        let b = b["id"].as_str().unwrap_or("");
        a.cmp(b)
    });
    Ok(rows)
}
const TERMINAL: &[&str] = &[
    "complete",
    "completed",
    "stopped",
    "failed",
    "error",
    "expired",
    "crashed",
    "gone",
];

fn live(row: &Json) -> bool {
    row.get("status")
        .and_then(Json::as_str)
        .is_none_or(|status| !TERMINAL.contains(&status.to_ascii_lowercase().as_str()))
}

fn number(value: &Json) -> Option<f64> {
    value.as_f64().filter(|number| number.is_finite())
}

fn rounded(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn owner(row: &Json) -> Option<String> {
    match row.get("owner") {
        Some(Json::Object(owner)) => {
            let parts: Vec<&str> = ["thread", "tool"]
                .iter()
                .filter_map(|key| owner.get(*key).and_then(Json::as_str))
                .collect();
            (!parts.is_empty()).then(|| parts.join(" · "))
        }
        Some(Json::String(owner)) if !owner.is_empty() => Some(owner.clone()),
        _ => None,
    }
}

fn started_at(row: &Json) -> Option<f64> {
    [
        "created",
        "created_at",
        "started_at",
        "record_started",
        "record_started_at",
        "_mtime",
    ]
    .iter()
    .find_map(|key| {
        number(&row[*key]).and_then(|value| {
            (value > 0.0).then(|| if value > 1e12 { value / 1000.0 } else { value })
        })
    })
}

fn recorded(row: &Json) -> bool {
    row.get("record_output")
        .is_some_and(|value| !value.is_null())
        || row.get("recording_active") == Some(&Json::Bool(true))
        || row.get("recording").is_some_and(|recording| {
            recording
                .get("status")
                .and_then(Json::as_str)
                .is_none_or(|status| !TERMINAL.contains(&status))
        })
}

fn weight(row: &Json) -> i64 {
    ["recording_weight", "encoder_weight"]
        .iter()
        .find_map(|key| number(&row[*key]))
        .and_then(|value| value.is_finite().then(|| value.round() as i64))
        .filter(|value| *value > 0)
        .unwrap_or(1)
}

pub(crate) fn fleet_computer(machine: &Json) -> Option<&'static str> {
    let names = machine["hostnames"].as_array().into_iter().flatten();
    std::iter::once(&machine["name"])
        .chain(names)
        .filter_map(Json::as_str)
        .find_map(aac_status::computers::exact_computer)
}

fn phone_rows(simlock: Option<&Json>, local: &str) -> BTreeMap<String, Json> {
    let mut rows = BTreeMap::new();
    let Some(simlock) = simlock else {
        return rows;
    };
    if let Some(workers) = simlock["workers"].as_array() {
        for worker in workers {
            let Some(label) = worker["label"].as_str() else {
                continue;
            };
            let Some(machine) = aac_status::computers::exact_computer(label) else {
                continue;
            };
            if let Some(phones) = phone_capacity(worker.get("capacity")) {
                rows.insert(machine.to_owned(), phones);
            }
        }
    }
    if !local.is_empty()
        && !rows.contains_key(local)
        && let Some(phones) = phone_capacity(simlock.get("capacity"))
    {
        rows.insert(local.to_owned(), phones);
    }
    rows
}

fn phone_capacity(capacity: Option<&Json>) -> Option<Json> {
    let capacity = capacity?.as_object()?;
    let mut phones = Map::new();
    for platform in ["ios", "android"] {
        let value = capacity.get(platform)?;
        let running = int(value.get("running")?)?;
        let reserved = int(value.get("reserved")?)?;
        let max = int(value.get("maxRunning")?)?;
        phones.insert(
            platform.to_owned(),
            json!({"running": running + reserved, "max": max}),
        );
    }
    Some(Json::Object(phones))
}

fn first_card_busy(cards: Option<&[GraphicsCard]>) -> Option<i64> {
    cards?.first()?.busy_percent
}

fn browser_state_json(state: &BrowserState, now: f64, phones: Option<&Json>) -> Json {
    let browsers: Vec<&Json> = state.browsers.iter().filter(|row| live(row)).collect();
    let records: Vec<&Json> = state.records.iter().filter(|row| live(row)).collect();
    let attached: HashSet<&str> = records
        .iter()
        .filter_map(|row| row["browser_id"].as_str())
        .collect();
    let outputs: HashSet<&str> = records
        .iter()
        .filter_map(|row| row["output"].as_str())
        .collect();
    let recorded_browsers: Vec<&Json> = browsers
        .iter()
        .copied()
        .filter(|row| {
            recorded(row)
                && !row["id"].as_str().is_some_and(|id| attached.contains(id))
                && !row["record_output"]
                    .as_str()
                    .is_some_and(|output| outputs.contains(output))
        })
        .collect();
    let recording_count = records.len() + recorded_browsers.len();
    let recording_weight: i64 = records.iter().map(|row| weight(row)).sum::<i64>()
        + recorded_browsers.iter().map(|row| weight(row)).sum::<i64>();
    let sessions: Vec<Json> = browsers
        .iter()
        .map(|row| {
            let started = started_at(row);
            let age = started.map(|started| (now - started).max(0.0).round() as i64);
            let url = row["page"]["url"]
                .as_str()
                .or_else(|| row["navigation"]["url"].as_str())
                .or_else(|| row["url"].as_str())
                .unwrap_or("");
            let blank = url.is_empty()
                || url == "about:blank"
                || url == "chrome://newtab/"
                || url.starts_with("data:text/html,<title>agent-browser</title>");
            let is_recording = records.iter().any(|record| {
                record["browser_id"].as_str() == row["id"].as_str()
                    || record["output"].as_str() == row["record_output"].as_str()
            }) || recorded_browsers
                .iter()
                .any(|record| record["id"] == row["id"]);
            json!({
                "id": row["id"],
                "recording": is_recording,
                "visible": row["headless"] == Json::Bool(false)
                    || (row.get("headless").is_none() && is_recording),
                "weight": if is_recording { weight(row) } else { 0 },
                "url": url,
                "owner": owner(row),
                "started": started,
                "age_s": age,
                "idle": blank && age.is_some_and(|age| age > 600),
            })
        })
        .collect();
    let cap_keys = [
        "max_recordings",
        "max_browsers",
        "max_browsers_while_recording",
        "max_total_encoder_sessions",
        "recording_budget",
        "stream_weight",
        "reserved_sunshine_streams",
        "hevc_weight",
        "default_codec",
    ];
    let caps: Map<String, Json> = cap_keys
        .iter()
        .filter_map(|key| {
            state
                .caps
                .get(*key)
                .map(|value| ((*key).to_owned(), value.clone()))
        })
        .collect();
    let p1000 = state.p1000
        && (state.browsers.iter().any(|row| row["fps"] == 120)
            || state.records.iter().any(|row| row["fps"] == 120));
    let mut out = Map::new();
    out.insert("caps".to_owned(), Json::Object(caps));
    out.insert("browsers".to_owned(), json!(browsers.len()));
    out.insert("recordings".to_owned(), json!(recording_count));
    out.insert("recording_weight".to_owned(), json!(recording_weight));
    out.insert("inventory".to_owned(), json!({"state":"fresh","retries":0}));
    out.insert("inventory_trace".to_owned(), json!([]));
    out.insert(
        "gpu_util".to_owned(),
        json!(first_card_busy(state.graphics.as_deref())),
    );
    out.insert("graphics".to_owned(), json!(state.graphics));
    out.insert("mem_gb".to_owned(), json!(state.mem_gb));
    out.insert("display_problem".to_owned(), json!(state.display_problem));
    out.insert("snapshot".to_owned(), Json::Null);
    out.insert(
        "exclusive".to_owned(),
        json!(
            state
                .browsers
                .iter()
                .chain(state.records.iter())
                .any(|row| row["exclusive_gpu"] == true)
                || p1000
        ),
    );
    out.insert(
        "hevc_alone".to_owned(),
        json!(state.intel && records.iter().any(|row| row["codec"] == "hevc")),
    );
    if let Some(phones) = phones {
        out.insert("phones".to_owned(), phones.clone());
    }
    out.insert("sessions".to_owned(), Json::Array(sessions));
    Json::Object(out)
}

pub(crate) fn browser_fleet_path() -> std::path::PathBuf {
    if let Some(path) = std::env::var_os("T3SP_OPS_FLEET") {
        return std::path::PathBuf::from(path);
    }
    let share = std::env::var_os("GPU_BROWSER_SHARE").map_or_else(
        || {
            if cfg!(windows) {
                std::path::PathBuf::from(r"\\TRUENAS\Cursor")
            } else if cfg!(target_os = "macos") {
                std::path::PathBuf::from("/Volumes/Cursor")
            } else {
                std::path::PathBuf::from("/mnt/Cursor")
            }
        },
        std::path::PathBuf::from,
    );
    share.join("Tools/t3sp-ops-fleet.json")
}
pub(crate) fn read_browser_fleet_at(path: &std::path::Path) -> Result<Json, String> {
    read_json(path, "browser-check fleet")
}

pub(crate) fn fallback_browser_fleet() -> Json {
    let machines: Vec<Json> = aac_status::computers::machine_ids()
        .into_iter()
        .filter_map(|machine| {
            let row = aac_status::computers::computer(machine)?;
            Some(json!({
                "name": row["machineId"],
                "label": row["machineLabel"],
                "hostnames": row["names"],
            }))
        })
        .collect();
    json!({"machines": machines})
}

pub(crate) fn browser_slots_json(
    fleet: &Json,
    local: &str,
    states: BTreeMap<String, Result<BrowserState, String>>,
    simlock: Option<&Json>,
    now: f64,
) -> Json {
    let phones = phone_rows(simlock, local);
    let rows: Vec<Json> = fleet["machines"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|machine| {
            let computer = fleet_computer(machine)?;
            let state = match states.get(computer) {
                Some(Ok(state)) => browser_state_json(state, now, phones.get(computer)),
                Some(Err(reason)) => json!({"error": reason}),
                None => json!({"error": "browser-check state was not read for this machine."}),
            };
            Some(json!({
                "machine": machine,
                "self": computer == local,
                "state": state,
            }))
        })
        .collect();
    json!({"here": local, "rows": rows})
}

struct LocalBackend {
    config: std::path::PathBuf,
    browsers: std::path::PathBuf,
    records: Option<std::path::PathBuf>,
    browser_prefix: &'static str,
    record_prefix: Option<&'static str>,
}

fn local_backend(machine: &Json) -> Result<LocalBackend, String> {
    use std::path::{Path, PathBuf};
    let home = std::env::home_dir().ok_or("The home directory is unavailable.")?;
    let backend = machine["backend"].as_str().unwrap_or("desktop");
    if cfg!(target_os = "linux")
        && (backend == "p1000"
            || backend == "intel"
            || backend == "local"
            || Path::new("/etc/p1000-agent.json").exists()
            || Path::new("/etc/intel-agent.json").exists())
    {
        let kind = if backend == "intel"
            || (!Path::new("/etc/p1000-agent.json").exists()
                && Path::new("/etc/intel-agent.json").exists())
        {
            "intel"
        } else {
            "p1000"
        };
        let config = Path::new(&format!("/etc/{kind}-agent.json")).to_path_buf();
        #[cfg(unix)]
        let user_runtime = || Path::new("/run/user").join(aac_files::path::uid().to_string());
        #[cfg(not(unix))]
        let user_runtime = || PathBuf::from("/run/user");
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(user_runtime, PathBuf::from);
        let base = runtime.join(format!("{kind}-agent"));
        return Ok(LocalBackend {
            config,
            browsers: base.clone(),
            records: Some(base),
            browser_prefix: "browser-",
            record_prefix: Some("record-"),
        });
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map_or_else(
            || home.join("AppData/Local/agent-browser"),
            |path| PathBuf::from(path).join("agent-browser"),
        )
    } else {
        home.join(".agent-browser")
    };
    Ok(LocalBackend {
        config: base.join("config.json"),
        browsers: base.join("sessions"),
        records: None,
        browser_prefix: "",
        record_prefix: None,
    })
}

pub(crate) async fn read_local_browser_state(machine: &Json) -> Result<BrowserState, String> {
    let backend = local_backend(machine)?;
    read_local_browser_state_with(
        &backend,
        local_mem_gb,
        local_graphics,
        local_display_problem,
    )
    .await
}

async fn read_local_browser_state_with<FM, FG, FD, FutM, FutG, FutD>(
    backend: &LocalBackend,
    mem_gb: FM,
    graphics: FG,
    display_problem: FD,
) -> Result<BrowserState, String>
where
    FM: FnOnce() -> FutM,
    FG: FnOnce() -> FutG,
    FD: FnOnce() -> FutD,
    FutM: std::future::Future<Output = Option<f64>>,
    FutG: std::future::Future<Output = Option<Vec<GraphicsCard>>>,
    FutD: std::future::Future<Output = Option<String>>,
{
    let mut state = read_browser_state(
        &backend.config,
        &backend.browsers,
        backend.records.as_deref(),
        backend.browser_prefix,
        backend.record_prefix,
        None,
        None,
        None,
    )?;
    state.mem_gb = mem_gb().await;
    state.graphics = graphics().await;
    state.display_problem = display_problem().await;
    Ok(state)
}

async fn local_mem_gb() -> Option<f64> {
    if cfg!(windows) {
        let script = "$ErrorActionPreference='Stop'; $os=Get-CimInstance Win32_OperatingSystem; [math]::Round($os.FreePhysicalMemory/1MB,1)";
        let encoded = {
            use base64::Engine;
            let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
            base64::engine::general_purpose::STANDARD.encode(bytes)
        };
        let result = crate::status_run::run(
            std::path::Path::new("powershell.exe"),
            &[
                "-NoProfile".to_owned(),
                "-NonInteractive".to_owned(),
                "-EncodedCommand".to_owned(),
                encoded,
            ],
            8_000,
            4096,
        )
        .await;
        return result.stdout.trim().parse().ok();
    }
    if cfg!(target_os = "macos") {
        let result = crate::status_run::run(
            std::path::Path::new("/bin/sh"),
            &["-c".to_owned(), VM_STAT_MEMORY_COMMAND.to_owned()],
            8_000,
            4096,
        )
        .await;
        return result.stdout.trim().parse().ok();
    }
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kib = text.lines().find_map(|line| {
        let rest = line.strip_prefix("MemAvailable:")?;
        rest.split_whitespace().next()?.parse::<f64>().ok()
    })?;
    Some(rounded(kib / 1024.0 / 1024.0))
}

async fn local_graphics_with(
    program: &std::path::Path,
    device_paths: &[&std::path::Path],
) -> Option<Vec<GraphicsCard>> {
    if cfg!(target_os = "macos") {
        return None;
    }
    if cfg!(target_os = "linux") && !device_paths.iter().any(|path| path.exists()) {
        return None;
    }
    let result = crate::status_run::run(
        program,
        &graphics::QUERY_ARGS.map(str::to_owned),
        4_000,
        4096,
    )
    .await;
    (result.code == Some(0))
        .then(|| graphics::parse_cards(&result.stdout))
        .flatten()
}

const GPU_READING_INTERVAL: std::time::Duration = std::time::Duration::from_secs(60);
const VM_STAT_MEMORY_COMMAND: &str = r#"out=$(vm_stat) || out=; printf '%s\n' "$out" | awk '/page size of/{p=$8} /Pages free:/{f=$3} /Pages inactive:/{i=$3} /Pages speculative:/{s=$3} END{if (p ~ /^[0-9]+$/ && f != "" && i != "" && s != "") printf "%.1f\n",(f+i+s)*p/1073741824}'"#;

struct GpuReading {
    taken_at: std::time::Instant,
    cards: Option<Vec<GraphicsCard>>,
}

static GPU_READING: tokio::sync::Mutex<Option<GpuReading>> = tokio::sync::Mutex::const_new(None);

async fn local_graphics() -> Option<Vec<GraphicsCard>> {
    local_graphics_cached(
        &GPU_READING,
        std::path::Path::new("nvidia-smi"),
        &[
            std::path::Path::new("/dev/nvidiactl"),
            std::path::Path::new("/dev/dxg"),
        ],
        std::time::Instant::now(),
    )
    .await
}

async fn local_graphics_cached(
    reading: &tokio::sync::Mutex<Option<GpuReading>>,
    program: &std::path::Path,
    device_paths: &[&std::path::Path],
    now: std::time::Instant,
) -> Option<Vec<GraphicsCard>> {
    let mut reading = reading.lock().await;
    if let Some(kept) = reading.as_ref()
        && now.duration_since(kept.taken_at) < GPU_READING_INTERVAL
    {
        return kept.cards.clone();
    }
    let cards = local_graphics_with(program, device_paths).await;
    *reading = Some(GpuReading {
        taken_at: now,
        cards: cards.clone(),
    });
    cards
}

async fn local_display_problem() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    if !std::path::Path::new("/etc/p1000-agent.json").is_file()
        && !std::path::Path::new("/etc/intel-agent.json").is_file()
    {
        return None;
    }
    let script = "export DISPLAY=:0 XAUTHORITY=\"${XAUTHORITY:-$HOME/.Xauthority}\"; if ! xset q >/dev/null 2>&1; then printf 'cannot open X display :0 using %s\\n' \"$XAUTHORITY\"; exit 0; fi; if ! xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -Eq 'window id # 0x[1-9a-f][0-9a-f]*'; then printf 'no window manager on :0; the X server may be at the lightdm greeter; restore its login session in an idle window\\n'; fi";
    let result = crate::status_run::run(
        std::path::Path::new("/bin/sh"),
        &["-c".to_owned(), script.to_owned()],
        8_000,
        4096,
    )
    .await;
    (!result.stdout.trim().is_empty()).then(|| result.stdout.trim().to_owned())
}

pub(crate) async fn read_remote_browser_state(
    host: aac_status::produce::machines::HostOs,
    alias: &str,
) -> Result<BrowserState, String> {
    let command = remote_browser_command(host);
    let result = crate::status_run::run(
        std::path::Path::new("ssh"),
        &crate::status_run::ssh_argv(alias, &command, Some((5, 2))),
        30_000,
        4 * 1024 * 1024,
    )
    .await;
    if result.code != Some(0) {
        return Err("browser-check state files could not be read over ssh.".to_owned());
    }
    let raw: Json = serde_json::from_str(&result.stdout)
        .map_err(|_| "browser-check state files answered in an unknown shape.".to_owned())?;
    Ok(BrowserState {
        caps: raw["caps"].clone(),
        browsers: raw["browsers"].as_array().cloned().unwrap_or_default(),
        records: raw["records"].as_array().cloned().unwrap_or_default(),
        graphics: raw["graphics"].as_str().and_then(graphics::parse_cards),
        mem_gb: raw["mem_gb"].as_f64(),
        display_problem: raw["display_problem"].as_str().map(str::to_owned),
        intel: raw["intel"] == true,
        p1000: raw["p1000"] == true,
    })
}

fn remote_browser_command(host: aac_status::produce::machines::HostOs) -> String {
    use aac_status::produce::machines::HostOs;
    if host == HostOs::Windows {
        let script = r#"$ErrorActionPreference='Stop'; $ProgressPreference='SilentlyContinue'; $base=Join-Path $env:LOCALAPPDATA 'agent-browser'; $cfg=Get-Content -LiteralPath (Join-Path $base 'config.json') -Raw | ConvertFrom-Json; $dead='complete','completed','stopped','failed','error','expired','crashed','gone'; $rows=@(Get-ChildItem -LiteralPath (Join-Path $base 'sessions') -Filter *.json | ForEach-Object { Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json } | Where-Object { $dead -notcontains $_.status }); $caps=@{}; foreach($k in 'max_recordings','max_browsers','max_browsers_while_recording','max_total_encoder_sessions','recording_budget','stream_weight','reserved_sunshine_streams','hevc_weight','default_codec'){ if($null -ne $cfg.$k){$caps[$k]=$cfg.$k} }; $graphics=$null; try{$cards=@(nvidia-smi @graphics_query@); if($LASTEXITCODE -eq 0){$graphics=$cards -join "`n"}}catch{}; $os=Get-CimInstance Win32_OperatingSystem; [ordered]@{caps=$caps;browsers=$rows;records=@();graphics=$graphics;mem_gb=[math]::Round($os.FreePhysicalMemory/1MB,1);display_problem=$null;intel=$false;p1000=$false} | ConvertTo-Json -Depth 8 -Compress"#
            .replace("@graphics_query@", &graphics::quoted_query());
        let encoded = {
            use base64::Engine;
            let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
            base64::engine::general_purpose::STANDARD.encode(bytes)
        };
        return format!("powershell.exe -NoProfile -NonInteractive -EncodedCommand {encoded}");
    }
    r#"set -eu
home=$HOME
uid=$(id -u)
if [ -f /etc/p1000-agent.json ]; then cfg=/etc/p1000-agent.json; base=/run/user/$uid/p1000-agent; intel=false; p1000=true; prefix=browser-; rprefix=record-
elif [ -f /etc/intel-agent.json ]; then cfg=/etc/intel-agent.json; base=/run/user/$uid/intel-agent; intel=true; p1000=false; prefix=browser-; rprefix=record-
else cfg=$home/.agent-browser/config.json; base=$home/.agent-browser/sessions; intel=false; p1000=false; prefix=; rprefix=
fi
caps=$(jq -c '{max_recordings,max_browsers,max_browsers_while_recording,max_total_encoder_sessions,recording_budget,stream_weight,reserved_sunshine_streams,hevc_weight,default_codec} | with_entries(select(.value != null))' "$cfg")
read_registry(){ p=$1; set -- "$base"/"$p"*.json; if [ ! -e "$1" ]; then printf '[]'; return; fi; jq -s -c 'map(select((.status // "") | test("^(complete|completed|stopped|failed|error|expired|crashed|gone)$";"i") | not))' "$@"; }
browsers=$(read_registry "$prefix")
if [ -n "$rprefix" ]; then records=$(read_registry "$rprefix"); else records='[]'; fi
@read_graphics@
if [ "$(uname -s)" = Darwin ]; then mem=$(@vm_stat_memory@); mem=${mem:-null}; display='null'
else mem=$(awk '/^MemAvailable:/{printf "%.1f",$2/1048576}' /proc/meminfo); display='null'; if [ -f /etc/p1000-agent.json ] || [ -f /etc/intel-agent.json ]; then export DISPLAY=:0 XAUTHORITY="${XAUTHORITY:-$home/.Xauthority}"; if ! xset q >/dev/null 2>&1; then display=$(jq -nc --arg v "cannot open X display :0 using $XAUTHORITY" '$v'); elif ! xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -Eq 'window id # 0x[1-9a-f][0-9a-f]*'; then display=$(jq -nc --arg v 'no window manager on :0; the X server may be at the lightdm greeter; restore its login session in an idle window' '$v'); fi; fi
fi
jq -nc --argjson caps "$caps" --argjson browsers "$browsers" --argjson records "$records" --argjson graphics "$graphics" --argjson mem "$mem" --argjson display "$display" --argjson intel "$intel" --argjson p1000 "$p1000" '{caps:$caps,browsers:$browsers,records:$records,graphics:$graphics,mem_gb:$mem,display_problem:$display,intel:$intel,p1000:$p1000}'
"#
    .replace("@read_graphics@", &unix_graphics_command())
    .replace("@vm_stat_memory@", VM_STAT_MEMORY_COMMAND)
}

fn unix_graphics_command() -> String {
    format!(
        "graphics='null'; if command -v nvidia-smi >/dev/null 2>&1 && cards=$(nvidia-smi {} 2>/dev/null); then graphics=$(jq -nc --arg cards \"$cards\" '$cards'); fi",
        graphics::quoted_query()
    )
}

pub(crate) fn read_simlock_worker(
    state_path: &std::path::Path,
    config_path: &std::path::Path,
    daemon_running: bool,
) -> Result<Json, String> {
    if !state_path.is_file() {
        return Err(format!(
            "Simlock state file {} is missing.",
            state_path.display()
        ));
    }
    let config = read_json(config_path, "Simlock config")?;
    let connection = rusqlite::Connection::open_with_flags(
        state_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|error| {
        format!(
            "Simlock state file {} is damaged: {error}",
            state_path.display()
        )
    })?;
    connection
        .pragma_update(None, "query_only", true)
        .map_err(|error| {
            format!(
                "Simlock state file {} is unreadable: {error}",
                state_path.display()
            )
        })?;
    let mut devices = Vec::new();
    {
        let mut statement = connection
            .prepare("SELECT id, platform, model, os_version, state, mode, physical FROM devices WHERE deleted_at IS NULL ORDER BY id")
            .map_err(|error| format!("Simlock state file {} is damaged: {error}", state_path.display()))?;
        let rows = statement
            .query_map([], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "platform": row.get::<_, String>(1)?,
                    "model": row.get::<_, String>(2)?,
                    "osVersion": row.get::<_, String>(3)?,
                    "state": row.get::<_, String>(4)?,
                    "mode": row.get::<_, Option<String>>(5)?,
                    "physical": row.get::<_, i64>(6)? != 0,
                }))
            })
            .map_err(|error| {
                format!(
                    "Simlock state file {} is damaged: {error}",
                    state_path.display()
                )
            })?;
        for row in rows {
            devices.push(row.map_err(|error| {
                format!(
                    "Simlock state file {} is damaged: {error}",
                    state_path.display()
                )
            })?);
        }
    }
    let mut leases = Vec::new();
    {
        let mut statement = connection
            .prepare("SELECT id, device_id, requester_id, granted_at, ttl_deadline FROM leases ORDER BY granted_at, id")
            .map_err(|error| format!("Simlock state file {} is damaged: {error}", state_path.display()))?;
        let rows = statement
            .query_map([], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "deviceId": row.get::<_, String>(1)?,
                    "requesterId": row.get::<_, String>(2)?,
                    "grantedAt": row.get::<_, i64>(3)?,
                    "ttlDeadline": row.get::<_, f64>(4)?,
                }))
            })
            .map_err(|error| {
                format!(
                    "Simlock state file {} is damaged: {error}",
                    state_path.display()
                )
            })?;
        for row in rows {
            leases.push(row.map_err(|error| {
                format!(
                    "Simlock state file {} is damaged: {error}",
                    state_path.display()
                )
            })?);
        }
    }
    let devices: Vec<Json> = devices
        .into_iter()
        .map(|device| {
            let spec = json!({
                "physical": device["physical"],
                "platform": device["platform"],
                "model": device["model"],
                "osVersion": device["osVersion"],
            });
            json!({
                "id": device["id"],
                "spec": spec,
                "state": device["state"],
                "physical": device["physical"],
                "mode": device["mode"],
            })
        })
        .collect();
    let capacity = worker_capacity(&config, &devices);
    Ok(json!({
        "daemon": {"health": if daemon_running { "running" } else { "failed" }, "mode": "worker"},
        "capacity": capacity,
        "devices": devices,
        "leases": leases,
        "workers": Json::Null,
    }))
}

fn worker_capacity(config: &Json, devices: &[Json]) -> Json {
    let fixed = &config["capacity"]["config"];
    let global_max = int(&fixed["maxRunning"])
        .or_else(|| int(&fixed["limits"]["maxRunning"]))
        .unwrap_or(0);
    let platform_max = |platform: &str| {
        int(&fixed[platform]["maxRunning"])
            .or_else(|| int(&fixed["limits"][platform]["maxRunning"]))
            .unwrap_or(global_max)
    };
    let entry = |platform: Option<&str>| {
        let running = devices
            .iter()
            .filter(|device| {
                platform.is_none_or(|want| device["spec"]["platform"] == want)
                    && matches!(
                        device["state"].as_str(),
                        Some("ready" | "leased" | "reclaiming" | "quarantined")
                    )
            })
            .count() as i64;
        let max = platform.map_or(global_max, platform_max);
        json!({"running": running, "maxRunning": max, "reserved": Json::Null, "overLimit": Json::Null})
    };
    json!({"ios": entry(Some("ios")), "android": entry(Some("android")), "global": entry(None)})
}

pub(crate) fn read_simlock_gateway(
    config_path: &std::path::Path,
    token_path: &std::path::Path,
) -> Result<Json, String> {
    read_simlock_gateway_from(
        config_path,
        token_path,
        std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .ok()
            .as_deref(),
    )
}

fn read_simlock_gateway_from(
    config_path: &std::path::Path,
    token_path: &std::path::Path,
    hostname: Option<&str>,
) -> Result<Json, String> {
    let config = read_json(config_path, "Simlock gateway config")?;
    let token_path = agent_token_path(token_path, hostname)?;
    let token = std::fs::read_to_string(&token_path).map_err(|error| {
        format!(
            "Simlock gateway credential {} is unreadable: {error}",
            token_path.display()
        )
    })?;
    let token = token.trim();
    if token.is_empty() {
        return Err(format!(
            "Simlock gateway credential {} is empty.",
            token_path.display()
        ));
    }
    let host = config["http"]["host"].as_str().unwrap_or("127.0.0.1");
    let host = if host == "0.0.0.0" || host == "::" {
        "127.0.0.1"
    } else {
        host
    };
    let port = config["http"]["port"].as_u64().unwrap_or(4700);
    let url = format!("http://{host}:{port}/v1/status");
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_millis(20_000))
        .no_proxy()
        .build()
        .map_err(|error| format!("Simlock gateway reader could not start: {error}"))?;
    let response = client
        .get(&url)
        .header("Accept", "application/json")
        .bearer_auth(token)
        .send()
        .map_err(|error| format!("Simlock gateway state is unreadable: {error}"))?;
    let status = response.status();
    let bytes = response
        .bytes()
        .map_err(|error| format!("Simlock gateway state is unreadable: {error}"))?;
    if bytes.len() > 4 * 1024 * 1024 {
        return Err("Simlock gateway state is too large.".to_owned());
    }
    if !status.is_success() {
        return Err(format!(
            "Simlock gateway state is unavailable (HTTP {}).",
            status.as_u16()
        ));
    }
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("Simlock gateway state is damaged: {error}"))
}

fn int(value: &Json) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|n| n.round() as i64))
}
fn agent_token_path(
    token_path: &std::path::Path,
    hostname: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    let directory = token_path
        .parent()
        .ok_or("Simlock gateway credential directory is unavailable.")?;
    let name = hostname.unwrap_or("");
    let machine = aac_status::computers::exact_computer(name).unwrap_or(name);
    let nested = directory.join("t3-tokens").join(format!("t3-{machine}"));
    if !name.is_empty() && nested.is_file() {
        return Ok(nested);
    }
    let direct = directory.join(format!("t3-{machine}"));
    if name.is_empty() || !direct.is_file() {
        return Err(format!(
            "Simlock gateway agent credential {} is missing.",
            direct.display()
        ));
    }
    Ok(direct)
}

pub(crate) fn remote_simlock_command(machine: &str) -> Result<String, String> {
    if machine.is_empty()
        || !machine
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("Simlock gateway machine id is invalid.".to_owned());
    }
    Ok(format!(
        r#"set -eu
gw="${{SIMLOCK_HOME:-$HOME/.simlock}}/gateway"
cfg="$gw/config.json"
[ -f "$cfg" ] || exit 90
tok=""
for p in "$gw/t3-tokens/t3-{machine}" "$gw/t3-{machine}"; do
  if [ -f "$p" ]; then tok=$(tr -d '\r\n' < "$p"); break; fi
done
[ -n "$tok" ] || exit 91
host=$(jq -r '.http.host // "127.0.0.1"' "$cfg")
case "$host" in ''|0.0.0.0|::) host=127.0.0.1 ;; esac
port=$(jq -r '.http.port // 4700' "$cfg")
case "$port" in ''|*[!0-9]*) exit 92 ;; esac
printf 'header = "Authorization: Bearer %s"\n' "$tok" | curl -sS --fail --max-time 15 --noproxy '*' -H 'Accept: application/json' -K - "http://${{host}}:${{port}}/v1/status""#
    ))
}

pub(crate) async fn read_remote_simlock_gateway(
    alias: &str,
    machine: &str,
) -> Result<Json, String> {
    read_remote_simlock_gateway_with(std::path::Path::new("ssh"), alias, machine).await
}

pub(crate) async fn read_remote_simlock_gateway_with(
    ssh_program: &std::path::Path,
    alias: &str,
    machine: &str,
) -> Result<Json, String> {
    let command = remote_simlock_command(machine)?;
    let result = crate::status_run::run(
        ssh_program,
        &crate::status_run::ssh_argv(alias, &command, Some((5, 2))),
        25_000,
        4 * 1024 * 1024,
    )
    .await;
    if result.missing {
        return Err("ssh is not installed here.".to_owned());
    }
    if result.timed_out {
        return Err(format!("Simlock gateway on {alias} timed out over ssh."));
    }
    match result.code {
        Some(0) => serde_json::from_str(&result.stdout)
            .map_err(|error| format!("Simlock gateway state from {alias} is damaged: {error}")),
        Some(90) => Err(format!(
            "Simlock gateway config state file on {alias} is missing."
        )),
        Some(91) => Err(format!(
            "Simlock gateway agent credential on {alias} is missing."
        )),
        Some(92) => Err(format!(
            "Simlock gateway config state file on {alias} is damaged."
        )),
        _ => Err(format!(
            "Simlock gateway on {alias} did not answer over ssh."
        )),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::path::Path;

    fn config(path: &Path, value: &Json) {
        std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
    }

    #[test]
    fn browser_state_missing_file_is_named() {
        let temp = tempfile::tempdir().unwrap();
        let error = read_browser_state(
            &temp.path().join("config.json"),
            &temp.path().join("sessions"),
            None,
            "browser-",
            None,
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(error.contains("config.json is unreadable"), "{error}");
    }

    #[test]
    fn browser_state_damaged_file_is_named() {
        let temp = tempfile::tempdir().unwrap();
        let sessions = temp.path().join("sessions");
        std::fs::create_dir(&sessions).unwrap();
        config(
            &temp.path().join("config.json"),
            &json!({"max_browsers": 2}),
        );
        std::fs::write(sessions.join("browser-aaaaaaaaaaaa.json"), "{").unwrap();
        let error = read_browser_state(
            &temp.path().join("config.json"),
            &sessions,
            None,
            "browser-",
            None,
            None,
            None,
            None,
        )
        .unwrap_err();
        assert!(error.contains("is damaged"), "{error}");
    }

    #[test]
    fn browser_state_normal_files_keep_counts_and_sessions() {
        let temp = tempfile::tempdir().unwrap();
        let sessions = temp.path().join("sessions");
        std::fs::create_dir(&sessions).unwrap();
        config(
            &temp.path().join("config.json"),
            &json!({"max_browsers": 2}),
        );
        config(
            &sessions.join("browser-aaaaaaaaaaaa.json"),
            &json!({"id":"aaaaaaaaaaaa","status":"ready","url":"about:blank"}),
        );
        let state = read_browser_state(
            &temp.path().join("config.json"),
            &sessions,
            None,
            "browser-",
            None,
            Some(12.3),
            graphics::parse_cards(P1000_ANSWER),
            None,
        )
        .unwrap();
        assert_eq!(state.caps["max_browsers"], 2);
        assert_eq!(state.browsers.len(), 1);
        assert_eq!(state.mem_gb, Some(12.3));
        assert_eq!(first_card_busy(state.graphics.as_deref()), Some(7));
    }

    #[test]
    fn simlock_state_missing_file_is_named() {
        let temp = tempfile::tempdir().unwrap();
        config(
            &temp.path().join("config.json"),
            &json!({"capacity":{"config":{"maxRunning":1}}}),
        );
        let error = read_simlock_worker(
            &temp.path().join("state.db"),
            &temp.path().join("config.json"),
            true,
        )
        .unwrap_err();
        assert!(error.contains("state.db is missing"), "{error}");
    }
    #[test]
    fn simlock_state_damaged_file_is_named() {
        let temp = tempfile::tempdir().unwrap();
        config(
            &temp.path().join("config.json"),
            &json!({"capacity":{"config":{"maxRunning":1}}}),
        );
        std::fs::write(temp.path().join("state.db"), "not sqlite").unwrap();
        let error = read_simlock_worker(
            &temp.path().join("state.db"),
            &temp.path().join("config.json"),
            true,
        )
        .unwrap_err();
        assert!(error.contains("state.db is damaged"), "{error}");
    }

    #[test]
    fn simlock_state_normal_file_keeps_devices_and_leases() {
        let temp = tempfile::tempdir().unwrap();
        config(
            &temp.path().join("config.json"),
            &json!({"capacity":{"strategy":"fixed","config":{"maxRunning":2,"android":{"maxRunning":1}}}}),
        );
        let connection = rusqlite::Connection::open(temp.path().join("state.db")).unwrap();
        connection.execute_batch(
            "CREATE TABLE devices (id TEXT PRIMARY KEY, platform TEXT NOT NULL, model TEXT NOT NULL, os_version TEXT NOT NULL, state TEXT NOT NULL, mode TEXT, physical INTEGER NOT NULL, deleted_at INTEGER);
             CREATE TABLE leases (id TEXT PRIMARY KEY, device_id TEXT NOT NULL, requester_id TEXT NOT NULL, granted_at INTEGER NOT NULL, ttl_deadline REAL NOT NULL);
             INSERT INTO devices VALUES ('dev_a','android','Pixel','36','leased','full',0,NULL);
             INSERT INTO leases VALUES ('lease_a','dev_a','fixture',100,200.0);",
        ).unwrap();
        drop(connection);
        let state = read_simlock_worker(
            &temp.path().join("state.db"),
            &temp.path().join("config.json"),
            true,
        )
        .unwrap();
        assert_eq!(state["capacity"]["android"]["running"], 1);
        assert_eq!(state["capacity"]["android"]["maxRunning"], 1);
        assert_eq!(state["devices"][0]["spec"]["model"], "Pixel");
        assert_eq!(state["leases"][0]["requesterId"], "fixture");
    }

    #[test]
    fn browser_rows_keep_counts_sessions_and_phone_capacity() {
        let state = BrowserState {
            caps: json!({"max_browsers": 4, "max_recordings": 2}),
            browsers: vec![json!({
                "id": "aaaaaaaaaaaa",
                "status": "ready",
                "url": "about:blank",
                "owner": {"tool": "fixture"},
                "created": 100.0,
            })],
            records: Vec::new(),
            graphics: graphics::parse_cards(P1000_ANSWER),
            mem_gb: Some(12.3),
            display_problem: None,
            p1000: false,
            intel: false,
        };
        let fleet = json!({"machines": [{
            "name": "vm",
            "label": "Ubuntu VM",
            "hostnames": ["ubuntuserver", "vm"],
        }]});
        let simlock = json!({"capacity": {
            "ios": {"running": 1, "reserved": 2, "maxRunning": 6},
            "android": {"running": 0, "reserved": 0, "maxRunning": 5},
        }});
        let raw = browser_slots_json(
            &fleet,
            "vm",
            BTreeMap::from([("vm".to_owned(), Ok(state))]),
            Some(&simlock),
            200.0,
        );
        assert_eq!(raw["rows"][0]["state"]["browsers"], 1);
        assert_eq!(raw["rows"][0]["state"]["sessions"][0]["owner"], "fixture");
        assert_eq!(raw["rows"][0]["state"]["phones"]["ios"]["running"], 3);
        let rows = aac_status::produce::browsers::parse_slots(&raw).unwrap();
        assert_eq!(rows[0].browsers.running, Some(1));
        assert_eq!(
            rows[0]
                .phones
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .ios
                .as_ref()
                .unwrap()
                .running,
            Some(3)
        );
    }

    #[test]
    fn unknown_phone_reservations_are_not_invented() {
        assert!(
            phone_capacity(Some(&json!({
                "ios": {"running": 1, "maxRunning": 6},
                "android": {"running": 0, "reserved": 0, "maxRunning": 5},
            })))
            .is_none()
        );
    }

    #[test]
    fn gateway_agent_token_uses_the_registry_machine_id() {
        let temp = tempfile::tempdir().unwrap();
        let gateway = temp.path().join("gateway");
        std::fs::create_dir_all(&gateway).unwrap();
        std::fs::write(gateway.join("t3-vm"), "fixture").unwrap();
        let path = agent_token_path(&gateway.join("admin.token"), Some("ubuntuserver")).unwrap();
        assert_eq!(path, gateway.join("t3-vm"));
    }

    #[test]
    fn gateway_agent_token_finds_t3_tokens_subdir() {
        let temp = tempfile::tempdir().unwrap();
        let tokens = temp.path().join("gateway").join("t3-tokens");
        std::fs::create_dir_all(&tokens).unwrap();
        std::fs::write(tokens.join("t3-vm"), "fixture").unwrap();
        let path = agent_token_path(
            &temp.path().join("gateway/admin.token"),
            Some("ubuntuserver"),
        )
        .unwrap();
        assert_eq!(path, tokens.join("t3-vm"));
    }

    #[test]
    fn the_1070ti_fleet_name_maps_without_a_hostname() {
        assert_eq!(
            fleet_computer(&json!({"name": "gtx1070ti"})),
            Some("1070ti")
        );
        assert_eq!(
            fleet_computer(&json!({"name": "gtx1070ti", "hostnames": ["1070ti"]})),
            Some("1070ti")
        );
    }

    #[test]
    fn fleet_maps_1070ti_and_omits_unknown_phones_without_error_tone() {
        let sample = || BrowserState {
            caps: json!({"max_browsers": 10, "max_recordings": 6}),
            browsers: Vec::new(),
            records: Vec::new(),
            graphics: Some(Vec::new()),
            mem_gb: Some(18.5),
            display_problem: None,
            p1000: false,
            intel: false,
        };
        let fleet = json!({"machines": [
            {"name": "vm", "label": "Ubuntu VM", "hostnames": ["ubuntuserver"]},
            {"name": "nas1", "label": "Nas1 VM", "hostnames": ["ubuntu-agent-nas1"]},
            {"name": "mac", "label": "MacBook Air", "hostnames": ["Jareds-MacBook-Air-3.local"]},
            {"name": "odroid", "label": "Odroid H2+", "hostnames": ["Odroid"]},
            {"name": "gtx1070ti", "label": "1070ti (GTX 1070 Ti)", "hostnames": ["1070ti"]}
        ]});
        let states = BTreeMap::from([
            ("vm".to_owned(), Ok(sample())),
            ("nas1".to_owned(), Ok(sample())),
            ("mac".to_owned(), Ok(sample())),
            ("odroid".to_owned(), Ok(sample())),
            ("1070ti".to_owned(), Ok(sample())),
        ]);

        let raw = browser_slots_json(&fleet, "", states.clone(), None, 200.0);
        let rows = aac_status::produce::browsers::parse_slots_with_workers(&raw, None).unwrap();
        let ids: Vec<&str> = rows.iter().map(|r| r.machine.as_str()).collect();
        assert_eq!(ids, vec!["vm", "nas1", "mac", "odroid", "1070ti"]);
        for row in &rows {
            assert_eq!(row.phones, None, "{} phones should be absent", row.machine);
            assert_eq!(
                row.notes.as_deref(),
                Some(&[][..]),
                "{} must not carry a phones:null error note: {:?}",
                row.machine,
                row.notes
            );
        }
        let merged = aac_status::produce::browsers::merge_rows(None, rows, 200_000);
        assert!(
            aac_status::produce::browsers::problems(&merged).is_empty(),
            "{:?}",
            aac_status::produce::browsers::problems(&merged)
        );

        let gateway = json!({
            "capacity": {
                "ios": {"running": 0, "reserved": 0, "maxRunning": 6},
                "android": {"running": 0, "reserved": 0, "maxRunning": 5}
            },
            "workers": [
                {
                    "label": "vm",
                    "capacity": {
                        "ios": {"running": 0, "reserved": 0, "maxRunning": 1},
                        "android": {"running": 0, "reserved": 0, "maxRunning": 1}
                    }
                },
                {
                    "label": "1070ti",
                    "capacity": {
                        "ios": {"running": 0, "reserved": 0, "maxRunning": 2},
                        "android": {"running": 1, "reserved": 0, "maxRunning": 2}
                    }
                }
            ]
        });
        let raw_with_gw = browser_slots_json(&fleet, "vm", states, Some(&gateway), 200.0);
        let rows_with_gw = aac_status::produce::browsers::parse_slots_with_workers(
            &raw_with_gw,
            Some(&["vm", "1070ti"]),
        )
        .unwrap();
        let by: std::collections::HashMap<_, _> = rows_with_gw
            .iter()
            .map(|r| (r.machine.as_str(), r))
            .collect();
        assert_eq!(
            by["vm"]
                .phones
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|p| p.android.as_ref())
                .and_then(|c| c.max),
            Some(1),
            "vm must keep its worker capacity (1), not fleet aggregate (5)"
        );
        assert_eq!(
            by["1070ti"]
                .phones
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|p| p.android.as_ref())
                .and_then(|c| c.running),
            Some(1)
        );
        assert_eq!(by["odroid"].phones, None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn remote_simlock_gateway_reads_json_over_ssh_without_passing_tokens() {
        let temp = tempfile::tempdir().unwrap();
        let fake_ssh = temp.path().join("fake-ssh");
        let args_out = temp.path().join("args.txt");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nprintf '%s' '{{\"daemon\":{{\"health\":\"running\",\"mode\":\"gateway\"}},\"capacity\":{{\"ios\":{{\"running\":0,\"reserved\":0,\"maxRunning\":2}},\"android\":{{\"running\":0,\"reserved\":0,\"maxRunning\":2}}}},\"workers\":[],\"devices\":[],\"leases\":[]}}'\n",
            args_out.display()
        );
        aac_test_support::write_executable(&fake_ssh, script, 0o755).unwrap();

        let raw = read_remote_simlock_gateway_with(&fake_ssh, "ubuntu-vm", "vm")
            .await
            .unwrap();
        assert_eq!(raw["daemon"]["mode"], "gateway");
        let recorded = std::fs::read_to_string(&args_out).unwrap();
        assert!(recorded.contains("BatchMode=yes"), "{recorded}");
        assert!(recorded.contains("ubuntu-vm"), "{recorded}");
        assert!(recorded.contains("t3-tokens/t3-vm"), "{recorded}");
        assert!(recorded.contains("curl -sS --fail"), "{recorded}");
        assert!(recorded.contains("-K -"), "{recorded}");

        assert!(remote_simlock_command("vm;id").is_err());

        let exit90 = temp.path().join("exit90");
        aac_test_support::write_executable(&exit90, "#!/bin/sh\nexit 90\n", 0o755).unwrap();
        let err = read_remote_simlock_gateway_with(&exit90, "ubuntu-vm", "vm")
            .await
            .unwrap_err();
        assert!(
            err.contains("config state file on ubuntu-vm is missing"),
            "{err}"
        );

        let exit22 = temp.path().join("exit22");
        aac_test_support::write_executable(&exit22, "#!/bin/sh\nexit 22\n", 0o755).unwrap();
        let err22 = read_remote_simlock_gateway_with(&exit22, "ubuntu-vm", "vm")
            .await
            .unwrap_err();
        assert!(err22.contains("did not answer over ssh"), "{err22}");
    }

    #[tokio::test]
    async fn local_browser_state_skips_helpers_when_registry_is_missing_and_reads_them_when_present()
     {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        let temp = tempfile::tempdir().unwrap();
        let cfg = temp.path().join("p1000-agent.json");
        config(&cfg, &json!({"max_browsers": 10, "max_recordings": 6}));
        let missing_dir = temp.path().join("missing-agent");
        let missing_backend = LocalBackend {
            config: cfg.clone(),
            browsers: missing_dir.clone(),
            records: Some(missing_dir),
            browser_prefix: "browser-",
            record_prefix: Some("record-"),
        };

        let calls = Arc::new(AtomicUsize::new(0));
        let c1 = Arc::clone(&calls);
        let c2 = Arc::clone(&calls);
        let c3 = Arc::clone(&calls);
        let missing = read_local_browser_state_with(
            &missing_backend,
            move || async move {
                c1.fetch_add(1, Ordering::SeqCst);
                Some(12.5)
            },
            move || async move {
                c2.fetch_add(1, Ordering::SeqCst);
                graphics::parse_cards(P1000_ANSWER)
            },
            move || async move {
                c3.fetch_add(1, Ordering::SeqCst);
                None
            },
        )
        .await;
        assert!(missing.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        let present_dir = temp.path().join("p1000-agent");
        std::fs::create_dir_all(&present_dir).unwrap();
        let present_backend = LocalBackend {
            config: cfg,
            browsers: present_dir.clone(),
            records: Some(present_dir),
            browser_prefix: "browser-",
            record_prefix: Some("record-"),
        };
        let c1 = Arc::clone(&calls);
        let c2 = Arc::clone(&calls);
        let c3 = Arc::clone(&calls);
        let state = read_local_browser_state_with(
            &present_backend,
            move || async move {
                c1.fetch_add(1, Ordering::SeqCst);
                Some(12.5)
            },
            move || async move {
                c2.fetch_add(1, Ordering::SeqCst);
                graphics::parse_cards(P1000_ANSWER)
            },
            move || async move {
                c3.fetch_add(1, Ordering::SeqCst);
                None
            },
        )
        .await
        .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(state.mem_gb, Some(12.5));
        assert_eq!(state.graphics, graphics::parse_cards(P1000_ANSWER));
        assert_eq!(state.display_problem, None);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn local_graphics_skip_the_spawn_without_a_device_and_read_every_card_when_present() {
        let temp = tempfile::tempdir().unwrap();
        let marker = temp.path().join("ran");
        let fake_smi = temp.path().join("fake-nvidia-smi");
        aac_test_support::write_executable(
            &fake_smi,
            format!(
                "#!/bin/sh\ntouch '{}'\ncat <<'CARDS'\n{P1000_ANSWER}{RTX_3090_ANSWER}CARDS\n",
                marker.display()
            ),
            0o755,
        )
        .unwrap();

        let missing_dev = temp.path().join("no-nvidiactl");
        let absent = local_graphics_with(&fake_smi, &[missing_dev.as_path()]).await;
        assert_eq!(absent, None);
        assert!(!marker.exists());

        let fake_dev = temp.path().join("nvidiactl");
        std::fs::write(&fake_dev, "").unwrap();
        let present = local_graphics_with(&fake_smi, &[fake_dev.as_path()]).await;
        assert_eq!(
            present,
            graphics::parse_cards(&format!("{P1000_ANSWER}{RTX_3090_ANSWER}"))
        );
        assert_eq!(present.map(|cards| cards.len()), Some(2));
        assert!(marker.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_recorded_vm_stat_answer_reads_the_mac_page_size_and_memory() {
        let temp = tempfile::tempdir().unwrap();
        let recorded = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               100000.\nPages active:                             200000.\nPages inactive:                           200000.\nPages speculative:                         50000.\nPages throttled:                               0.\nPages wired down:                         100000.\n";
        aac_test_support::write_executable(
            temp.path().join("vm_stat"),
            format!("#!/bin/sh\ncat <<'VM_STAT'\n{recorded}VM_STAT\n"),
            0o755,
        )
        .unwrap();
        let script = format!(
            "PATH='{}':$PATH\n{}\n",
            temp.path().display(),
            VM_STAT_MEMORY_COMMAND
        );
        let output = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .output()
            .unwrap();
        assert!(output.status.success());
        let words = String::from_utf8(output.stdout).unwrap();
        assert_eq!(words.trim(), "5.3", "{words:?}");
        assert!(
            remote_browser_command(aac_status::produce::machines::HostOs::Mac)
                .contains(VM_STAT_MEMORY_COMMAND)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_vm_stat_or_missing_page_size_reads_unknown_memory() {
        let valid = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free: 100000.\nPages active: 200000.\nPages inactive: 200000.\nPages speculative: 50000.\nPages wired down: 100000.\n";
        let cases = [
            (
                "a failed vm_stat with a page size",
                format!("#!/bin/sh\ncat <<'VM_STAT'\n{valid}VM_STAT\nexit 1\n"),
            ),
            (
                "a vm_stat with no page size",
                "#!/bin/sh\nprintf 'Pages free: 100000.\\nPages inactive: 200000.\\nPages speculative: 50000.\\n'\n".to_owned(),
            ),
        ];
        for (label, body) in cases {
            let temp = tempfile::tempdir().unwrap();
            aac_test_support::write_executable(temp.path().join("vm_stat"), body, 0o755).unwrap();
            let script = format!(
                "PATH='{}':$PATH\n{}\n",
                temp.path().display(),
                VM_STAT_MEMORY_COMMAND
            );
            let output = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(script)
                .output()
                .unwrap();
            assert!(output.status.success(), "{label} failed: {output:?}");
            let words = String::from_utf8(output.stdout).unwrap();
            assert_eq!(words.trim(), "", "{label} printed {words:?}");
            assert!(
                words.trim().parse::<f64>().is_err(),
                "{label} read a number"
            );
        }
        let remote = remote_browser_command(aac_status::produce::machines::HostOs::Mac);
        assert!(
            remote.contains("mem=${mem:-null}"),
            "the ssh Mac reading does not turn empty memory into null: {remote}"
        );
    }

    const P1000_ANSWER: &str = "Quadro P1000, 7, 4096, 3412, 44\n";
    #[cfg(target_os = "linux")]
    const RTX_3090_ANSWER: &str = "NVIDIA GeForce RTX 3090, 41, 24576, 22229, 34\n";

    #[cfg(target_os = "linux")]
    fn printing(answer: &str) -> String {
        format!("cat <<'CARDS'\n{answer}CARDS")
    }

    #[cfg(target_os = "linux")]
    fn counting_nvidia_smi(
        dir: &std::path::Path,
        answer: &str,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        let spawned = dir.join("spawned");
        let program = dir.join("fake-nvidia-smi");
        aac_test_support::write_executable(
            &program,
            format!(
                "#!/bin/sh\nprintf 'x\\n' >> '{}'\n{answer}\n",
                spawned.display()
            ),
            0o755,
        )
        .unwrap();
        (program, spawned)
    }

    #[cfg(target_os = "linux")]
    fn spawns(spawned: &std::path::Path) -> usize {
        std::fs::read_to_string(spawned)
            .map(|text| text.lines().count())
            .unwrap_or(0)
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn two_status_passes_inside_the_reading_interval_spawn_the_gpu_helper_once() {
        let temp = tempfile::tempdir().unwrap();
        let (fake_smi, spawned) = counting_nvidia_smi(temp.path(), &printing(P1000_ANSWER));
        let device = temp.path().join("nvidiactl");
        std::fs::write(&device, "").unwrap();
        let device_paths = [device.as_path()];
        let reading: tokio::sync::Mutex<Option<GpuReading>> = tokio::sync::Mutex::new(None);
        let cfg = temp.path().join("config.json");
        config(&cfg, &json!({"max_browsers": 10}));
        let browsers = temp.path().join("browsers");
        std::fs::create_dir(&browsers).unwrap();
        let backend = LocalBackend {
            config: cfg,
            browsers,
            records: None,
            browser_prefix: "browser-",
            record_prefix: None,
        };
        let start = std::time::Instant::now();

        let first = read_local_browser_state_with(
            &backend,
            || async { None },
            || local_graphics_cached(&reading, &fake_smi, &device_paths, start),
            || async { None },
        )
        .await
        .unwrap();
        let second = read_local_browser_state_with(
            &backend,
            || async { None },
            || {
                local_graphics_cached(
                    &reading,
                    &fake_smi,
                    &device_paths,
                    start + std::time::Duration::from_secs(59),
                )
            },
            || async { None },
        )
        .await
        .unwrap();

        assert_eq!(first.graphics, graphics::parse_cards(P1000_ANSWER));
        assert_eq!(second.graphics, first.graphics);
        assert_eq!(spawns(&spawned), 1);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_status_pass_after_the_reading_interval_spawns_the_gpu_helper_again() {
        let temp = tempfile::tempdir().unwrap();
        let (fake_smi, spawned) = counting_nvidia_smi(temp.path(), &printing(P1000_ANSWER));
        let device = temp.path().join("nvidiactl");
        std::fs::write(&device, "").unwrap();
        let device_paths = [device.as_path()];
        let reading: tokio::sync::Mutex<Option<GpuReading>> = tokio::sync::Mutex::new(None);
        let start = std::time::Instant::now();

        let first = local_graphics_cached(&reading, &fake_smi, &device_paths, start).await;
        let later = local_graphics_cached(
            &reading,
            &fake_smi,
            &device_paths,
            start + std::time::Duration::from_secs(60),
        )
        .await;

        assert_eq!(first, graphics::parse_cards(P1000_ANSWER));
        assert_eq!(later, first);
        assert_eq!(spawns(&spawned), 2);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_failed_gpu_helper_reads_unavailable_and_is_never_zero() {
        let temp = tempfile::tempdir().unwrap();
        let (fake_smi, spawned) =
            counting_nvidia_smi(temp.path(), "printf 'No devices were found\\n'\nexit 6");
        let device = temp.path().join("nvidiactl");
        std::fs::write(&device, "").unwrap();
        let device_paths = [device.as_path()];
        let reading: tokio::sync::Mutex<Option<GpuReading>> = tokio::sync::Mutex::new(None);
        let start = std::time::Instant::now();

        let failed = local_graphics_cached(&reading, &fake_smi, &device_paths, start).await;
        let kept = local_graphics_cached(
            &reading,
            &fake_smi,
            &device_paths,
            start + std::time::Duration::from_secs(10),
        )
        .await;

        assert_eq!((failed, kept), (None, None));
        assert_eq!(spawns(&spawned), 1);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_remote_computer_answers_with_every_card_and_a_failed_helper_is_no_reading() {
        let read = |answer: String| async move {
            let temp = tempfile::tempdir().unwrap();
            let bin = temp.path().join("bin");
            std::fs::create_dir(&bin).unwrap();
            aac_test_support::write_executable(
                bin.join("nvidia-smi"),
                format!(
                    "#!/bin/sh\n[ \"$*\" = '{}' ] || exit 9\n{answer}\n",
                    graphics::QUERY_ARGS.join(" ")
                ),
                0o755,
            )
            .unwrap();
            let script = format!(
                "set -eu\nPATH='{}':$PATH\n{}\nprintf '%s' \"$graphics\"",
                bin.display(),
                unix_graphics_command()
            );
            let result = crate::status_run::run(
                std::path::Path::new("/bin/sh"),
                &["-c".to_owned(), script],
                8_000,
                4096,
            )
            .await;
            assert_eq!(result.code, Some(0));
            serde_json::from_str::<Json>(&result.stdout).unwrap()
        };

        let two = read(printing(&format!("{P1000_ANSWER}{RTX_3090_ANSWER}"))).await;
        assert_eq!(
            two.as_str().and_then(graphics::parse_cards),
            graphics::parse_cards(&format!("{P1000_ANSWER}{RTX_3090_ANSWER}"))
        );
        let failed = read("printf 'No devices were found\\n'\nexit 6".to_owned()).await;
        assert_eq!(failed, Json::Null);
    }

    #[test]
    fn the_status_percentage_is_the_first_cards_and_every_card_reaches_the_row() {
        let cards = graphics::parse_cards(
            "Quadro P1000, 7, 4096, 3412, 44\nNVIDIA GeForce RTX 3090, 41, 24576, 22229, 34\n",
        );
        let state = |graphics| BrowserState {
            caps: json!({"max_browsers": 4}),
            browsers: Vec::new(),
            records: Vec::new(),
            graphics,
            mem_gb: None,
            display_problem: None,
            p1000: false,
            intel: false,
        };
        let fleet = json!({"machines": [
            {"name": "vm", "label": "Ubuntu VM", "hostnames": ["vm"]},
            {"name": "windows", "label": "Windows", "hostnames": ["windows"]},
            {"name": "nas1", "label": "Nas1", "hostnames": ["nas1"]},
        ]});
        let states = BTreeMap::from([
            ("vm".to_owned(), Ok(state(cards.clone()))),
            (
                "windows".to_owned(),
                Ok(state(graphics::parse_cards(
                    "NVIDIA GeForce RTX 3090, [N/A], 24576, 22229, 34",
                ))),
            ),
            ("nas1".to_owned(), Ok(state(None))),
        ]);
        let raw = browser_slots_json(&fleet, "", states, None, 200.0);
        let rows = aac_status::produce::browsers::parse_slots_with_workers(&raw, None).unwrap();
        let shown: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.machine.as_str(),
                    row.gpu_pct,
                    row.graphics.as_ref().map(Vec::len),
                )
            })
            .collect();
        assert_eq!(
            shown,
            vec![
                ("vm", Some(7), Some(2)),
                ("windows", None, Some(1)),
                ("nas1", None, None)
            ]
        );
        assert_eq!(rows[0].graphics, cards);
        assert!(
            serde_json::to_value(&rows[0])
                .unwrap()
                .get("graphics")
                .is_none()
        );
    }
}
