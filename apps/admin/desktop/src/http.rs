//! Embedded user HTTP service. No runtime Node.js or web asset files required.
#[path = "download.rs"]
pub(crate) mod download;
use crate::backend::Backend;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use tiny_http::{Header, Request, Response, Server, StatusCode};

pub struct Service {
    backend: Arc<Backend>,
    servers: Mutex<Option<Vec<Arc<Server>>>>,
    stopping: Arc<AtomicBool>,
    threads: Mutex<Option<Vec<JoinHandle<()>>>>,
}

/// How many fresh ephemeral ports to try when an address selected for LAN access
/// happens to be unavailable on the port assigned to the loopback listener.
const MAX_DYNAMIC_BIND_ATTEMPTS: usize = 32;

/// Bind all service addresses on one OS-assigned free port.
///
/// The loopback listener claims an ephemeral port first. LAN listeners are then
/// attached to the same port so every URL shown by the app stays consistent.
/// If a selected LAN address rejects that port, all listeners are dropped and a
/// fresh ephemeral port is requested instead of failing application startup.
fn bind_servers(ips: &[Ipv4Addr]) -> Result<Vec<Arc<Server>>, String> {
    let mut last_error = None;
    for _ in 0..MAX_DYNAMIC_BIND_ATTEMPTS {
        let loopback = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|error| format!("本机回环地址无法分配动态端口: {error}"))?;
        let port = loopback
            .local_addr()
            .map_err(|error| format!("无法读取动态分配的端口: {error}"))?
            .port();
        let mut servers = vec![Arc::new(
            Server::from_listener(loopback, None)
                .map_err(|error| format!("无法启动本机回环地址上的用户 Web 服务: {error}"))?,
        )];
        let mut retry = false;
        for ip in ips.iter().filter(|ip| !ip.is_loopback()) {
            let address = SocketAddr::from((*ip, port));
            match TcpListener::bind(address) {
                Ok(listener) => match Server::from_listener(listener, None) {
                    Ok(server) => servers.push(Arc::new(server)),
                    Err(error) => {
                        last_error = Some(format!("{address}: {error}"));
                        retry = true;
                        break;
                    }
                },
                Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                    last_error = Some(format!("{address}: {error}"));
                    retry = true;
                    break;
                }
                Err(error) => return Err(format!("无法监听 {address}: {error}")),
            }
        }
        if !retry {
            return Ok(servers);
        }
        // Dropping `servers` releases both the loopback and any LAN listeners
        // before the next ephemeral port is requested.
    }
    Err(format!(
        "连续 {MAX_DYNAMIC_BIND_ATTEMPTS} 次未能为所有监听地址分配同一个空闲端口（最后一次: {}）",
        last_error.unwrap_or_else(|| "未知错误".into())
    ))
}

impl Service {
    pub fn start(config: PathBuf, root: PathBuf) -> Result<(Service, String), Box<dyn Error>> {
        let backend = Backend::new(config, root.clone());
        let settings = backend.config();
        let ips = listen_ips(&settings)?;
        let local_addresses: HashSet<_> = local_ipv4_addresses().into_iter().collect();
        if ips
            .iter()
            .any(|ip| !ip.is_loopback() && !local_addresses.contains(ip))
        {
            return Err("所选局域网 IP 不再是本机启用中的私有 IPv4 地址，请重新选择".into());
        }
        let servers = bind_servers(&ips)?;
        let addresses: HashSet<_> = servers
            .iter()
            .filter_map(|server| server.server_addr().to_ip())
            .collect();
        let local_address = addresses
            .iter()
            .find(|address| address.ip().is_loopback())
            .copied()
            .ok_or("未能绑定本机回环地址")?;
        let base = format!("http://{local_address}");
        let stopping = Arc::new(AtomicBool::new(false));
        let state = Arc::new(State {
            backend: backend.clone(),
            root,
            addresses,
            stopping: stopping.clone(),
            active: AtomicUsize::new(0),
        });
        let mut threads = Vec::with_capacity(servers.len());
        for (index, server) in servers.iter().cloned().enumerate() {
            let listener = server.clone();
            let flag = stopping.clone();
            let state = state.clone();
            match thread::Builder::new()
                .name(format!("tbuild-http-{index}"))
                .spawn(move || {
                    while !flag.load(Ordering::Acquire) {
                        let request = match listener.recv_timeout(Duration::from_millis(200)) {
                            Ok(Some(request)) => request,
                            Ok(None) => continue,
                            Err(_) => break,
                        };
                        if state.active.fetch_add(1, Ordering::AcqRel) >= 64 {
                            state.active.fetch_sub(1, Ordering::AcqRel);
                            respond_json(request, 503, json!({"error":"连接过多，请稍后重试"}));
                            continue;
                        }
                        let state = state.clone();
                        thread::spawn(move || {
                            let _active = Active(state.clone());
                            serve(request, &state);
                        });
                    }
                }) {
                Ok(handle) => threads.push(handle),
                Err(error) => {
                    stopping.store(true, Ordering::Release);
                    for server in &servers {
                        server.unblock();
                    }
                    for handle in threads {
                        let _ = handle.join();
                    }
                    return Err(error.into());
                }
            }
        }
        Ok((
            Self {
                backend,
                servers: Mutex::new(Some(servers)),
                stopping,
                threads: Mutex::new(Some(threads)),
            },
            base,
        ))
    }
    pub fn backend(&self) -> Arc<Backend> {
        self.backend.clone()
    }
    pub fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(servers) = self
            .servers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            for server in servers {
                server.unblock();
            }
        }
        self.backend.stop();
        self.backend.wait_idle(Duration::from_secs(5));
        if let Some(threads) = self
            .threads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            for handle in threads {
                let _ = handle.join();
            }
        }
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop();
    }
}
struct State {
    backend: Arc<Backend>,
    root: PathBuf,
    addresses: HashSet<SocketAddr>,
    stopping: Arc<AtomicBool>,
    active: AtomicUsize,
}
struct Active(Arc<State>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::AcqRel);
    }
}
pub(crate) fn local_ipv4_addresses() -> Vec<Ipv4Addr> {
    #[cfg(windows)]
    {
        use std::{mem, ptr};
        use windows_sys::Win32::{
            NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
            Networking::WinSock::{IpDadStatePreferred, AF_INET, IN_ADDR, SOCKADDR_IN},
        };

        const ERROR_BUFFER_OVERFLOW: u32 = 111;
        let mut size = 15_000u32;
        let mut buffer = Vec::<u64>::new();
        let mut result = ERROR_BUFFER_OVERFLOW;
        for _ in 0..3 {
            buffer.resize((size as usize).div_ceil(mem::size_of::<u64>()), 0);
            result = unsafe {
                GetAdaptersAddresses(
                    AF_INET as u32,
                    GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER,
                    ptr::null(),
                    buffer.as_mut_ptr().cast(),
                    &mut size,
                )
            };
            if result != ERROR_BUFFER_OVERFLOW {
                break;
            }
        }
        if result != 0 || size as usize > mem::size_of_val(buffer.as_slice()) {
            return Vec::new();
        }
        let mut addresses = Vec::new();
        let mut adapter = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while !adapter.is_null() {
            let current = unsafe { &*adapter };
            if current.OperStatus == IfOperStatusUp {
                let mut unicast = current.FirstUnicastAddress;
                while !unicast.is_null() {
                    let entry = unsafe { &*unicast };
                    if entry.DadState == IpDadStatePreferred
                        && !entry.Address.lpSockaddr.is_null()
                        && entry.Address.iSockaddrLength as usize >= mem::size_of::<SOCKADDR_IN>()
                    {
                        let sockaddr = unsafe { &*entry.Address.lpSockaddr.cast::<SOCKADDR_IN>() };
                        if sockaddr.sin_family as u32 == AF_INET as u32 {
                            let address: IN_ADDR = sockaddr.sin_addr;
                            let bytes = unsafe { address.S_un.S_un_b };
                            if let Ok(ip) = format!(
                                "{}.{}.{}.{}",
                                bytes.s_b1, bytes.s_b2, bytes.s_b3, bytes.s_b4
                            )
                            .parse::<Ipv4Addr>()
                            {
                                if ip.is_private() && !addresses.contains(&ip) {
                                    addresses.push(ip);
                                }
                            }
                        }
                    }
                    unicast = entry.Next;
                }
            }
            adapter = current.Next;
        }
        addresses.sort();
        addresses
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

pub(crate) fn listen_ips(config: &Value) -> Result<Vec<Ipv4Addr>, String> {
    listen_ips_from(config, &local_ipv4_addresses())
}

fn listen_ips_from(config: &Value, available: &[Ipv4Addr]) -> Result<Vec<Ipv4Addr>, String> {
    let settings = &config["server"];
    let lan_enabled = match settings.get("lanEnabled") {
        None => false,
        Some(value) => value.as_bool().ok_or("局域网访问开关必须为布尔值")?,
    };
    let mut ips = vec![Ipv4Addr::LOCALHOST];
    if lan_enabled {
        let requested = settings["lanAddresses"]
            .as_array()
            .ok_or_else(|| "请至少选择一个本机私有 IPv4 地址".to_owned())?;
        if requested.is_empty() {
            return Err("请至少选择一个本机私有 IPv4 地址".into());
        }
        for address in requested {
            let ip = address
                .as_str()
                .and_then(|address| address.parse::<Ipv4Addr>().ok())
                .filter(|ip| ip.is_private() && available.contains(ip))
                .ok_or_else(|| "请选择本机的私有 IPv4 地址".to_owned())?;
            if !ips.contains(&ip) {
                ips.push(ip);
            }
        }
    }
    Ok(ips)
}
fn allowed_host(host: &str, addresses: &HashSet<SocketAddr>) -> bool {
    addresses.iter().any(|address| {
        let port = address.port();
        host == address.to_string()
            || (port == 80 && host == address.ip().to_string())
            || (address.ip().is_loopback()
                && (host.eq_ignore_ascii_case(&format!("localhost:{port}"))
                    || (port == 80 && host.eq_ignore_ascii_case("localhost"))))
    })
}
fn project_route(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("/api/projects/")?;
    let (slug, suffix) = rest.split_once('/')?;
    if slug.is_empty() || suffix.is_empty() {
        return None;
    }
    Some((slug, suffix))
}
fn project_page(path: &str) -> Option<(&str, bool)> {
    let rest = path.strip_prefix("/p/")?;
    let (slug, suffix) = rest.split_once('/').unwrap_or((rest, ""));
    if slug.is_empty() {
        return None;
    }
    match suffix {
        "" => Some((slug, false)),
        "workspace" | "workspace/" => Some((slug, true)),
        _ => None,
    }
}
fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid HTTP header")
}
fn req_header<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}
fn decode(input: &str, plus: bool) -> Result<String, download::Fault> {
    let mut result = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err((400, "无效 URL 编码".into()));
                }
                let h = (bytes[i + 1] as char).to_digit(16);
                let l = (bytes[i + 2] as char).to_digit(16);
                match (h, l) {
                    (Some(h), Some(l)) => result.push((h * 16 + l) as u8),
                    _ => return Err((400, "无效 URL 编码".into())),
                }
                i += 3;
            }
            b'+' if plus => {
                result.push(b' ');
                i += 1;
            }
            b => {
                result.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(result).map_err(|_| (400, "URL 必须为 UTF-8".into()))
}
fn url(raw: &str) -> Result<(String, HashMap<String, String>), download::Fault> {
    let (path, query) = raw.split_once('?').unwrap_or((raw, ""));
    let path = decode(path, false)?;
    if !path.starts_with('/') || path.contains(['\\', '\0']) || path.split('/').any(|s| s == "..") {
        return Err((403, "禁止访问此路径".into()));
    }
    let mut params = HashMap::new();
    for part in query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        let k = decode(k, true)?;
        if params.insert(k, decode(v, true)?).is_some() {
            return Err((400, "重复的查询参数".into()));
        }
    }
    Ok((path, params))
}
fn respond_json(request: Request, status: u16, value: Value) {
    let response = Response::from_string(value.to_string())
        .with_status_code(StatusCode(status))
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"))
        .with_header(header("X-Content-Type-Options", "nosniff"));
    let _ = request.respond(response);
}
fn error(request: Request, fault: download::Fault) {
    respond_json(request, fault.0, json!({"error":fault.1}));
}
fn public_route(method: &str, path: &str) -> bool {
    matches!(
        (method, path),
        (
            "GET",
            "/api/user/catalog"
                | "/api/user/status"
                | "/api/user/events"
                | "/api/user/files"
                | "/api/user/download"
                | "/api/user/download-folder"
        ) | ("POST", "/api/user/build" | "/api/user/build/stop")
    )
}
fn serve(mut request: Request, state: &State) {
    let (path, query) = match url(request.url()) {
        Ok(v) => v,
        Err(e) => {
            error(request, e);
            return;
        }
    };
    let method = request.method().as_str().to_owned();
    // Reject DNS rebinding and cross-origin mutations, including public build submissions.
    let host = req_header(&request, "host").unwrap_or("");
    if !allowed_host(host, &state.addresses) {
        error(request, (403, "无效的服务 Host".into()));
        return;
    }
    if !matches!(method.as_str(), "GET" | "HEAD")
        && req_header(&request, "origin").is_some_and(|origin| {
            !origin
                .strip_prefix("http://")
                .is_some_and(|origin_host| origin_host.eq_ignore_ascii_case(host))
        })
    {
        error(request, (403, "不允许跨站提交操作".into()));
        return;
    }
    if path == "/admin" || path.starts_with("/admin/") {
        error(request, (404, "not found".into()));
        return;
    }
    if path.starts_with("/api/") {
        let Some((slug, suffix)) = project_route(&path) else {
            error(request, (404, "请通过项目链接访问".into()));
            return;
        };
        let path = format!("/api/user/{suffix}");
        if !public_route(&method, &path) {
            error(request, (404, "用户端不提供此操作".into()));
            return;
        }
        let (id, project) = match state.backend.project_by_slug(slug) {
            Ok(value) => value,
            Err(e) => {
                error(request, e);
                return;
            }
        };
        if method == "GET" && path == "/api/user/events" {
            events(request, state, true, Some(&id), Some(slug));
            return;
        }
        if method == "GET"
            && matches!(
                path.as_str(),
                "/api/user/files" | "/api/user/download" | "/api/user/download-folder"
            )
        {
            let roots = download::roots(&project, &state.root);
            let id = query.get("root").map(String::as_str).unwrap_or("");
            let relative = query.get("path").map(String::as_str).unwrap_or("");
            if path == "/api/user/files" {
                match download::listing(&roots, id, relative) {
                    Ok(v) => respond_json(request, 200, v),
                    Err(e) => error(request, e),
                }
                return;
            }
            let result = download::select(&roots, id).and_then(|root| {
                if path == "/api/user/download" {
                    download::file(root, relative)
                } else {
                    download::folder(root, relative)
                }
            });
            match result {
                Ok(file) => {
                    let size = usize::try_from(file.size).ok();
                    let name = encode(&file.name);
                    let mime = file.mime;
                    let response = Response::new(
                        StatusCode(200),
                        vec![
                            header("Content-Type", mime),
                            header(
                                "Content-Disposition",
                                &format!(
                                    "attachment; filename=\"download\"; filename*=UTF-8''{name}"
                                ),
                            ),
                            header("X-Content-Type-Options", "nosniff"),
                            header("Cache-Control", "no-store"),
                        ],
                        file,
                        size,
                        None,
                    );
                    let _ = request.respond(response);
                }
                Err(e) => error(request, e),
            }
            return;
        }
        if req_header(&request, "content-type")
            .is_some_and(|t| t.to_ascii_lowercase().starts_with("multipart/"))
        {
            error(request, (415, "不支持文件上传".into()));
            return;
        }
        if request.body_length().is_some_and(|n| n > 2 * 1024 * 1024) {
            error(request, (413, "请求体过大".into()));
            return;
        }
        let mut bytes = Vec::new();
        if request
            .as_reader()
            .take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .is_err()
        {
            error(request, (400, "读取请求失败".into()));
            return;
        }
        if bytes.len() > 2 * 1024 * 1024 {
            error(request, (413, "请求体过大".into()));
            return;
        }
        let body = if bytes.is_empty() {
            json!({})
        } else {
            match serde_json::from_slice::<Value>(&bytes) {
                Ok(v) => v,
                Err(_) => {
                    error(request, (400, "无效 JSON 请求".into()));
                    return;
                }
            }
        };
        let result = state
            .backend
            .handle_user_project(&method, &path, body, slug);
        match result {
            Ok(v) => respond_json(request, 200, v),
            Err(e) => error(request, e),
        }
        return;
    }
    if method != "GET" {
        error(request, (405, "仅支持 GET".into()));
        return;
    }
    if matches!(path.as_str(), "/" | "/index.html") {
        let _ = request.respond(
            Response::from_string(project_directory(&state.backend.config()))
                .with_header(header("Content-Type", "text/html; charset=utf-8"))
                .with_header(header("Cache-Control", "no-store"))
                .with_header(header("X-Content-Type-Options", "nosniff"))
                .with_header(header("Referrer-Policy", "no-referrer")),
        );
        return;
    }
    if let Some((slug, workspace)) = project_page(&path) {
        if let Err(e) = state.backend.project_by_slug(slug) {
            error(request, e);
            return;
        }
        let bytes = if workspace {
            include_bytes!("../../../user/public/workspace.html").as_slice()
        } else {
            include_bytes!("../../../user/public/index.html").as_slice()
        };
        static_response(request, Some((bytes, "text/html; charset=utf-8")));
        return;
    }
    let asset = match path.as_str() {
        "/workspace" | "/workspace.html" => Some((
            include_bytes!("../../../user/public/workspace.html").as_slice(),
            "text/html; charset=utf-8",
        )),
        "/user.js" => Some((
            include_bytes!("../../../user/public/user.js").as_slice(),
            "text/javascript; charset=utf-8",
        )),
        "/user.css" => Some((
            include_bytes!("../../../user/public/user.css").as_slice(),
            "text/css; charset=utf-8",
        )),
        "/icon.png" | "/favicon.png" => {
            Some((include_bytes!("../icons/icon.png").as_slice(), "image/png"))
        }
        _ => None,
    };
    static_response(request, asset);
}
fn project_directory(config: &Value) -> String {
    let mut cards = String::new();
    for project in config["projects"].as_array().into_iter().flatten() {
        if project["enabled"] == false {
            continue;
        }
        let Some(slug) = project["slug"].as_str().filter(|slug| !slug.is_empty()) else {
            continue;
        };
        let name = project["name"].as_str().unwrap_or(slug);
        let route = format!("/p/{}", encode(slug));
        cards.push_str(&format!(
            "<li class=\"project-card panel\"><h2><a href=\"{route}\">{}</a></h2><code>{route}</code><a class=\"nav-link\" href=\"{route}/workspace\" aria-label=\"进入 {} 的工作台\">进入工作台 <span aria-hidden=\"true\">↗</span></a></li>",
            escape_html(name),
            escape_html(name)
        ));
    }
    let content = if cards.is_empty() {
        "<p class=\"empty-state panel\">暂无已启用的项目，请联系管理员。</p>".into()
    } else {
        format!("<ul class=\"project-grid\">{cards}</ul>")
    };
    include_str!("../../../user/public/projects.html").replace("{{PROJECTS}}", &content)
}
fn static_response(request: Request, asset: Option<(&'static [u8], &str)>) {
    match asset {
        Some((bytes, mime)) => {
            let response = Response::from_data(bytes)
                .with_header(header("Content-Type", mime))
                .with_header(header("Cache-Control", "no-store"))
                .with_header(header("X-Content-Type-Options", "nosniff"))
                .with_header(header("Referrer-Policy", "no-referrer"));
            let _ = request.respond(response);
        }
        None => error(request, (404, "not found".into())),
    }
}
fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn encode(name: &str) -> String {
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
fn event_matches_project(event: &Value, project_id: Option<&str>) -> bool {
    project_id.is_none_or(|id| event["projectId"].as_str() == Some(id))
}
fn public_event(event: &Value) -> Option<Value> {
    let kind = event["type"].as_str()?;
    let fields: &[&str] = match kind {
        "job-start" => &["count"],
        "profile-start" => &["index", "name", "target"],
        "progress" => &["index", "stage", "pct"],
        "profile-end" => &["index", "ok", "skipped"],
        "job-end" => &["ok", "reason"],
        "done" => &[],
        _ => return None,
    };
    let mut safe = json!({"type":kind});
    for key in ["projectId", "projectName", "taskId"] {
        if let Some(value) = event.get(key).filter(|v| v.is_string()) {
            safe[key] = value.clone();
        }
    }
    for key in fields {
        if let Some(v) = event.get(*key) {
            safe[*key] = v.clone();
        }
    }
    if kind == "done" {
        safe["end"] = if event["end"].is_object() {
            json!({"ok":event["end"]["ok"],"reason":event["end"]["reason"]})
        } else {
            Value::Null
        };
    }
    if kind == "job-end" && event.get("message").is_some() {
        safe["message"] = json!("请在管理端查看详细错误日志");
    }
    Some(safe)
}
fn events(
    request: Request,
    state: &State,
    public: bool,
    project_id: Option<&str>,
    slug: Option<&str>,
) {
    let receiver = state.backend.subscribe();
    let result = if public {
        state
            .backend
            .handle_user_project("GET", "/api/user/status", json!({}), slug.unwrap_or(""))
    } else if let Some(id) = project_id {
        state
            .backend
            .handle_admin_project("GET", "/api/status", json!({}), id)
    } else {
        state.backend.handle("GET", "/api/status", json!({}))
    };
    let status = match result {
        Ok(v) => v,
        Err(e) => {
            error(request, e);
            return;
        }
    };
    let hello = if public {
        json!({"type":"hello","projectId":project_id,"job":status["job"],"queue":status["queue"]})
    } else {
        json!({"type":"hello","projectId":project_id,"job":status["job"],"check":status["check"],"vcs":status["vcs"]})
    };
    let mut writer = request.into_writer();
    if writer.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\nX-Accel-Buffering: no\r\n\r\nretry: 3000\n\n").is_err(){return;}
    if writeln!(writer, "data: {hello}\n").is_err() || writer.flush().is_err() {
        return;
    }
    while !state.stopping.load(Ordering::Acquire) {
        let frame = match receiver.recv_timeout(Duration::from_secs(1)) {
            Ok(event) => {
                if !event_matches_project(&event, project_id) {
                    continue;
                }
                let event = if public {
                    match public_event(&event) {
                        Some(e) => e,
                        None => continue,
                    }
                } else {
                    event
                };
                format!("data: {event}\n\n")
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => ": ping\n\n".into(),
            Err(_) => break,
        };
        if writer.write_all(frame.as_bytes()).is_err() || writer.flush().is_err() {
            break;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn url_boundary() {
        assert_eq!(
            url("/api/user/download?path=%2E%2E%2Fsecret").unwrap().1["path"],
            "../secret"
        );
        assert!(url("/admin/../config.json").is_err());
        assert!(url("/api/user/files?root=a&root=b").is_err());
        assert!(url("/%zz").is_err());
    }
    #[test]
    fn loopback_routes_and_management_removed() {
        use std::net::TcpStream;
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("config.json"), json!({"schemaVersion":2,"server":{"port":0},"projects":[{"id":"alpha","slug":"alpha","name":"Alpha","enabled":true}]}).to_string()).unwrap();
        let (service, base) = Service::start(
            directory.path().join("config.json"),
            directory.path().to_owned(),
        )
        .unwrap();
        let send = |path: &str, extra: &str| {
            let host = base.trim_start_matches("http://");
            let mut stream = TcpStream::connect(host).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            write!(
                stream,
                "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{extra}\r\n"
            )
            .unwrap();
            let mut response = Vec::new();
            stream.read_to_end(&mut response).unwrap();
            String::from_utf8_lossy(&response).into_owned()
        };
        assert!(send("/", "").starts_with("HTTP/1.1 200"));
        assert!(send("/icon.png", "").contains("Content-Type: image/png"));
        assert!(send("/p/alpha", "").starts_with("HTTP/1.1 200"));
        assert!(send("/api/projects/unknown/catalog", "").starts_with("HTTP/1.1 404"));
        assert!(send("/api/config", "").starts_with("HTTP/1.1 404"));
        assert!(send("/admin/app.js", "").starts_with("HTTP/1.1 404"));
        assert!(send("/admin/?token=ignored", "").starts_with("HTTP/1.1 404"));
        assert!(send("/api/user/upload", "").starts_with("HTTP/1.1 404"));
        assert!(
            send("/api/projects/alpha/files?path=%2E%2E%2Fsecret", "").starts_with("HTTP/1.1 200")
        ); // No configured roots exposes no data.
        let before = std::fs::read(directory.path().join("config.json")).unwrap();
        assert!(send("/p/alpha/workspace", "").starts_with("HTTP/1.1 200"));
        let mut stream = TcpStream::connect(base.trim_start_matches("http://")).unwrap();
        write!(stream,"POST /api/config HTTP/1.1\r\nHost: {}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",base.trim_start_matches("http://")).unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        assert!(String::from_utf8_lossy(&response).starts_with("HTTP/1.1 404"));
        assert_eq!(
            before,
            std::fs::read(directory.path().join("config.json")).unwrap()
        );
        service.stop();
    }
    fn get(base: &str, path: &str) -> String {
        use std::net::TcpStream;
        let host = base.trim_start_matches("http://");
        let mut socket = TcpStream::connect(host).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(
            socket,
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        response
    }
    #[test]
    fn project_routes_downloads_and_dynamic_port() {
        let dir = tempfile::tempdir().unwrap();
        for (project, data) in [("a", "alpha-only"), ("b", "beta-only")] {
            std::fs::create_dir_all(dir.path().join(project).join("Builds")).unwrap();
            std::fs::write(dir.path().join(project).join("Builds/result.txt"), data).unwrap();
        }
        let config = json!({"schemaVersion":2,"server":{"host":"127.0.0.1","port":0},"projects":[
            {"id":"a","slug":"alpha","name":"A <client>","enabled":true,"projectPath":"a","outputBase":"Builds","buildNodes":[{"id":"same","name":"Alpha node","profileAssetPath":"Assets/Alpha.asset"}]},
            {"id":"b","slug":"beta","name":"B","enabled":true,"projectPath":"b","outputBase":"Builds","buildNodes":[{"id":"same","name":"Beta node","profileAssetPath":"Assets/Beta.asset"}]},
            {"id":"off","slug":"disabled","name":"Disabled","enabled":false}
        ]});
        let config_path = dir.path().join("config.json");
        std::fs::write(&config_path, config.to_string()).unwrap();
        let (service, base) = Service::start(config_path.clone(), dir.path().to_owned()).unwrap();
        let homepage = get(&base, "/");
        assert!(
            homepage.contains("/p/alpha")
                && homepage.contains("/p/beta")
                && homepage.contains("A &lt;client&gt;")
        );
        assert!(!homepage.contains("/p/disabled"));
        let alpha = get(&base, "/api/projects/alpha/catalog");
        assert!(
            alpha.starts_with("HTTP/1.1 200")
                && alpha.contains("Alpha node")
                && !alpha.contains("Beta node")
        );
        let beta = get(&base, "/api/projects/beta/catalog");
        assert!(beta.contains("Beta node") && !beta.contains("Alpha node"));
        assert!(get(
            &base,
            "/api/projects/alpha/download?root=builds&path=result.txt",
        )
        .ends_with("alpha-only"));
        assert!(get(
            &base,
            "/api/projects/beta/download?root=builds&path=result.txt",
        )
        .ends_with("beta-only"));
        assert!(get(
            &base,
            "/api/projects/alpha/download?path=../../b/Builds/result.txt",
        )
        .starts_with("HTTP/1.1 403"));
        for path in [
            "/p/unknown",
            "/p/disabled",
            "/api/projects/unknown/files",
            "/api/projects/disabled/status",
            "/api/projects/alpha/config",
            "/api/user/catalog",
        ] {
            assert!(get(&base, path).starts_with("HTTP/1.1 404"), "{path}");
        }
        assert!(get(&base, "/api/status?project=a").starts_with("HTTP/1.1 404"));
        assert!(get(&base, "/api/config?project=a").starts_with("HTTP/1.1 404"));
        let port: u16 = base.rsplit(':').next().unwrap().parse().unwrap();
        assert_ne!(port, 0);

        // Occupy a port and store it as the legacy fixed port. Startup must
        // ignore that stored value and allocate a usable ephemeral port.
        let busy = TcpListener::bind("127.0.0.1:0").unwrap();
        let busy_port = busy.local_addr().unwrap().port();
        let mut legacy = config;
        legacy["server"]["port"] = json!(busy_port);
        std::fs::write(&config_path, legacy.to_string()).unwrap();

        // A second service can run at the same time and gets its own port.
        let (second, second_base) = Service::start(config_path, dir.path().to_owned()).unwrap();
        let second_port: u16 = second_base.rsplit(':').next().unwrap().parse().unwrap();
        assert_ne!(second_port, 0);
        assert_ne!(second_port, busy_port);
        assert_ne!(second_port, port);
        assert!(second_base.starts_with("http://127.0.0.1:"));
        assert!(get(&second_base, "/").contains("/p/alpha"));
        assert!(get(&base, "/").contains("/p/alpha"));
        second.stop();
        drop(busy);
        service.stop();
    }
    #[test]
    fn address_and_event_scope() {
        assert_eq!(listen_ips(&json!({})).unwrap(), vec![Ipv4Addr::LOCALHOST]);
        // The legacy fixed port is ignored: any stored value still gets an
        // OS-assigned ephemeral port at startup.
        assert_eq!(
            listen_ips(&json!({"server":{"port":50345}})).unwrap(),
            vec![Ipv4Addr::LOCALHOST]
        );
        assert_eq!(
            listen_ips(&json!({"server":{"host":"0.0.0.0","port":65536}})).unwrap(),
            vec![Ipv4Addr::LOCALHOST]
        );
        assert_eq!(
            listen_ips_from(&json!({"server":{"lanEnabled":true,"lanAddresses":["192.168.1.24","10.0.0.7"],"port":50345}}), &["192.168.1.24".parse().unwrap(), "10.0.0.7".parse().unwrap()]).unwrap(),
            vec![
                Ipv4Addr::LOCALHOST,
                "192.168.1.24".parse::<Ipv4Addr>().unwrap(),
                "10.0.0.7".parse::<Ipv4Addr>().unwrap(),
            ]
        );
        assert!(
            listen_ips(&json!({"server":{"lanEnabled":true,"port":50345,"lanAddresses":[]}}))
                .is_err()
        );
        assert!(listen_ips(
            &json!({"server":{"lanEnabled":true,"port":50345,"lanAddresses":["8.8.8.8"]}})
        )
        .is_err());
        assert!(listen_ips(
            &json!({"server":{"lanEnabled":true,"port":50345,"lanAddresses":["127.0.0.1"]}})
        )
        .is_err());
        assert!(allowed_host(
            "192.168.1.24:50345",
            &HashSet::from([
                "127.0.0.1:50345".parse().unwrap(),
                "192.168.1.24:50345".parse().unwrap(),
            ])
        ));
        assert!(!allowed_host(
            "192.168.1.99:50345",
            &HashSet::from(["192.168.1.24:50345".parse().unwrap()])
        ));
        assert!(!allowed_host(
            "evil.example:50345",
            &HashSet::from(["192.168.1.24:50345".parse().unwrap()])
        ));
        assert!(allowed_host(
            "localhost:50345",
            &HashSet::from(["127.0.0.1:50345".parse().unwrap()])
        ));
        assert!(project_route("/api/projects/alpha/catalog").is_some());
        assert!(event_matches_project(&json!({"projectId":"a"}), Some("a")));
        assert!(!event_matches_project(&json!({"projectId":"b"}), Some("a")));
        assert!(!event_matches_project(
            &json!({"type":"job-end"}),
            Some("a")
        ));
    }
    #[test]
    fn project_directory_contains_enabled_projects_and_escapes_names() {
        let html = project_directory(&json!({"projects":[
            {"slug":"alpha","name":"Alpha <client>","enabled":true},
            {"slug":"beta","name":"Beta","enabled":true},
            {"slug":"disabled","name":"Hidden","enabled":false}
        ]}));

        assert!(html.contains("/p/alpha"));
        assert!(html.contains("/p/beta"));
        assert!(html.contains("/p/alpha/workspace"));
        assert!(html.contains("Alpha &lt;client&gt;"));
        assert!(!html.contains("<h2><a href=\"/p/alpha\">Alpha <client>"));
        assert!(!html.contains("/p/disabled"));
        assert!(!html.contains("{{PROJECTS}}"));
    }
    #[test]
    fn public_stream_omits_credentials() {
        let event = json!({"type":"profile-start","name":"x","index":0,"target":"Android","cmd":"password","output":"C:/secret","keystorePass":"secret"});
        assert_eq!(
            public_event(&event).unwrap(),
            json!({"type":"profile-start","name":"x","index":0,"target":"Android"})
        );
        assert!(public_event(&json!({"type":"line","text":"secret"})).is_none());
        assert!(!public_route("POST", "/api/user/config"));
        assert!(!public_route("POST", "/api/user/upload"));
    }
}
