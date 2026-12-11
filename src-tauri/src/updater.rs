//! 更新中心（GitHub Releases）
//!
//! 流程：check_update 拉 GitHub 最新 Release → 比较版本 → 命中则前端展示新版本卡片
//! → download_update 流式下载（`update-progress` 事件推进度）→ install_update
//! 按扩展名安装（MSI 提权 `/passive`；NSIS `/S /R /UPDATE`）后退出应用。

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use tauri::{AppHandle, Emitter, Manager};

const RELEASE_API: &str = "https://api.github.com/repos/luxdong/dragonfly/releases/latest";

/// 检测到的本机可用代理（懒加载缓存一次）
static PROXY_ADDR: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

/// 探测本机代理：环境变量优先，其次常见本地代理端口（Clash/v2rayN 等）
fn detect_proxy() -> Option<String> {
    PROXY_ADDR
        .get_or_init(|| {
            let mut candidates: Vec<String> = Vec::new();
            for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
                if let Ok(p) = std::env::var(key) {
                    if !p.trim().is_empty() {
                        candidates.push(p.trim().trim_end_matches('/').to_string());
                    }
                }
            }
            for port in [7890u16, 7897, 10809, 1080, 33210, 8888] {
                candidates.push(format!("http://127.0.0.1:{port}"));
            }
            for addr in candidates {
                let socket: SocketAddr = match addr
                    .trim_start_matches("http://")
                    .to_socket_addrs_ok()
                {
                    Some(s) => s,
                    None => continue,
                };
                if TcpStream::connect_timeout(&socket, std::time::Duration::from_millis(400)).is_ok()
                {
                    eprintln!("[updater] using local proxy: {addr}");
                    return Some(addr);
                }
            }
            None
        })
        .clone()
}

/// host:port → SocketAddr 的轻量解析（失败返回 None）
trait ToSocketAddrsOk {
    fn to_socket_addrs_ok(&self) -> Option<SocketAddr>;
}
impl ToSocketAddrsOk for str {
    fn to_socket_addrs_ok(&self) -> Option<SocketAddr> {
        use std::net::ToSocketAddrs;
        self.to_socket_addrs().ok()?.next()
    }
}

fn direct_client() -> reqwest::Client {
    reqwest::Client::new()
}

fn proxied_client(addr: &str) -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("dragonfly-updater")
        .proxy(reqwest::Proxy::all(addr).expect("valid proxy addr"))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// GET：先直连，网络失败时自动换本机代理重试
async fn http_get(url: &str) -> Result<reqwest::Response, String> {
    let direct = direct_client()
        .get(url)
        .header("User-Agent", "dragonfly-updater")
        .send()
        .await;
    match direct {
        Ok(r) => Ok(r),
        Err(direct_err) => {
            let Some(addr) = detect_proxy() else {
                return Err(format!("direct: {direct_err}（且未检测到本机代理）"));
            };
            let via_proxy = proxied_client(&addr)
                .get(url)
                .header("User-Agent", "dragonfly-updater")
                .send()
                .await
                .map_err(|e| format!("direct: {direct_err}; proxy({addr}): {e}"))?;
            Ok(via_proxy)
        }
    }
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub notes: String,
    pub asset_name: String,
    pub download_url: String,
    pub asset_size: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DownloadProgress {
    received: u64,
    total: u64,
}

/// "v1.2.3" → "1.2.3"
fn parse_version(tag: &str) -> String {
    tag.trim().trim_start_matches(['v', 'V']).to_string()
}

/// 分段数值比较（各段缺失按 0 处理）：1.2.10 > 1.2.9
fn is_newer(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.split('.')
            .map(|p| p.trim().parse::<u64>().unwrap_or(0))
            .collect()
    };
    let l = parse(latest);
    let c = parse(current);
    for i in 0..l.len().max(c.len()) {
        let li = l.get(i).copied().unwrap_or(0);
        let ci = c.get(i).copied().unwrap_or(0);
        if li != ci {
            return li > ci;
        }
    }
    false
}

/// 当前应用版本（来自 `tauri.conf.json`，无更新时也用于界面展示）。
#[tauri::command]
pub fn current_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

/// 检查最新 Release。返回 None 表示已是最新；Err 为网络/数据问题。
#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<UpdateInfo>, String> {
    let current = app.package_info().version.to_string();
    let resp = http_get(RELEASE_API).await?;
    if !resp.status().is_success() {
        match resp.status().as_u16() {
            403 => return Err("GitHub 匿名请求被限流(403)：请稍后再试（限额 60 次/小时）".into()),
            404 => {
                // 404 常见三种：仓库不存在（改名/拼写）、仓库私有、还没有任何 Release
                return Err(format!(
                    "github API 404: {RELEASE_API} 不存在或没有 Release（仓库未改名/私有/未发版）"
                ))
            }
            s => return Err(format!("github api status: {s}")),
        }
    }
    let rel: GitHubRelease = resp.json().await.map_err(|e| format!("parse: {e}"))?;
    let latest = rel.tag_name.as_deref().map(parse_version).unwrap_or_default();
    if latest.is_empty() || !is_newer(&latest, &current) {
        return Ok(None);
    }
    // 现有安装包一直是 MSI（perMachine），优先 MSI 可保持升级链一致；
    // 没有 MSI 时再回退到 NSIS setup.exe / 其他 exe。
    let pick = rel
        .assets
        .iter()
        .find(|a| a.name.ends_with(".msi"))
        .or_else(|| rel.assets.iter().find(|a| a.name.ends_with("-setup.exe")))
        .or_else(|| rel.assets.iter().find(|a| a.name.ends_with(".exe")));
    match pick {
        Some(a) => Ok(Some(UpdateInfo {
            current_version: current,
            latest_version: latest,
            notes: rel.body.unwrap_or_default(),
            asset_name: a.name.clone(),
            download_url: a.browser_download_url.clone(),
            asset_size: a.size,
        })),
        None => Err("release has no Windows installer asset".into()),
    }
}

/// 单次尝试下载（供直连/代理两层重试）
async fn try_download(
    client: &reqwest::Client,
    url: &str,
    file_path: &std::path::Path,
    app: &AppHandle,
    total_hint: u64,
) -> Result<(), String> {
    let mut resp = client
        .get(url)
        .header("User-Agent", "dragonfly-updater")
        .send()
        .await
        .map_err(|e| format!("download: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("download status: {}", resp.status()));
    }
    let total = resp
        .content_length()
        .filter(|&n| n > 0)
        .unwrap_or(total_hint);

    let mut file = std::fs::File::create(file_path).map_err(|e| format!("create file: {e}"))?;
    let mut received: u64 = 0;
    let mut last_percent: u64 = 0;
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("download: {e}"))? {
        file.write_all(&chunk).map_err(|e| format!("write: {e}"))?;
        received += chunk.len() as u64;
        if total > 0 {
            let percent = (received * 100 / total).min(100);
            if percent >= last_percent + 2 || percent == 100 {
                last_percent = percent;
                let _ = app.emit(
                    "update-progress",
                    DownloadProgress {
                        received,
                        total,
                    },
                );
            }
        }
    }
    file.flush().ok();
    Ok(())
}

/// 流式下载安装包到缓存目录，进度经 `update-progress` 事件推送，返回安装包路径。
/// 直连失败（含下载中途断开）时自动换本机代理重试整个下载。
#[tauri::command]
pub async fn download_update(app: AppHandle, info: UpdateInfo) -> Result<String, String> {
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("update");
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| e.to_string())?;
    let file_path = dir.join(&info.asset_name);

    let direct_err = match try_download(&direct_client(), &info.download_url, &file_path, &app, info.asset_size.max(0) as u64).await {
        Ok(()) => {
            let _ = app.emit(
                "update-progress",
                DownloadProgress {
                    received: info.asset_size.max(0) as u64,
                    total: info.asset_size.max(0) as u64,
                },
            );
            return Ok(file_path.to_string_lossy().to_string());
        }
        Err(e) => e,
    };

    let Some(addr) = detect_proxy() else {
        return Err(format!("{direct_err}（且未检测到本机代理）"));
    };
    eprintln!("[updater] direct download failed: {direct_err}; retrying via proxy {addr}");
    try_download(&proxied_client(&addr), &info.download_url, &file_path, &app, info.asset_size.max(0) as u64)
        .await
        .map_err(|proxy_err| format!("{direct_err}; proxy({addr}): {proxy_err}"))?;

    let _ = app.emit(
        "update-progress",
        DownloadProgress {
            received: info.asset_size.max(0) as u64,
            total: info.asset_size.max(0) as u64,
        },
    );
    Ok(file_path.to_string_lossy().to_string())
}

/// 运行安装包，随后退出应用让安装器接管。
///
/// 关键点：
/// - MSI：Tauri 生成的 MSI 默认按机器安装，必须提权；用 `Start-Process -Verb RunAs`
///   触发 UAC 并等待安装结束，再重启应用
/// - NSIS：使用 `/S /UPDATE` 静默升级，等待安装结束后手动重启
/// - 重启时优先读取注册表中的安装路径，避免从 target/release 运行时重启旧 exe
/// - 等待安装器真正退出后再重启，避免旧版本文件被占用导致安装失败
/// - 失败原因写入 `%TEMP%\dragonfly-update.log`，MSI 详细日志在 `%TEMP%\dragonfly-msi.log`
#[tauri::command]
pub async fn install_update(app: AppHandle, file_path: String) -> Result<(), String> {
    let path = std::path::PathBuf::from(&file_path);
    if !path.exists() {
        return Err("installer file not found".into());
    }
    let is_msi = path
        .extension()
        .map(|e| e.eq_ignore_ascii_case("msi"))
        .unwrap_or(false);
    let relaunch = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_string();

    let script = r#"
param(
  [Parameter(Mandatory=$true)][string]$Installer,
  [Parameter(Mandatory=$true)][string]$Relaunch,
  [Parameter(Mandatory=$true)][string]$Mode
)
$ErrorActionPreference = 'Stop'
$log = Join-Path $env:TEMP 'dragonfly-update.log'
function Log($m) { "$(Get-Date -Format o) $m" | Out-File -FilePath $log -Append -Encoding utf8 }
# Prefer the newly installed exe over current_exe after install.
# Otherwise running from target/release would relaunch the old exe.
function Get-InstalledExe {
  $roots = @(
    'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall',
    'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall',
    'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall'
  )
  foreach ($root in $roots) {
    $apps = Get-ChildItem $root -ErrorAction SilentlyContinue | ForEach-Object {
      Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue
    } | Where-Object { $_.DisplayName -like 'Dragonfly*' -or $_.DisplayName -like 'MQTTXX*' }
    foreach ($app in $apps) {
      if ($app.InstallLocation) {
        $dir = $app.InstallLocation.Trim('"')
        $exe = Join-Path $dir 'Dragonfly.exe'
        if (Test-Path $exe) { return $exe }
      }
      if ($app.DisplayIcon) {
        $exe = $app.DisplayIcon
        if ($exe -match '^"([^"]+)"') { $exe = $Matches[1] }
        else { $exe = ($exe -split ',')[0].Trim() }
        if ((Split-Path $exe -Leaf) -ieq 'Dragonfly.exe' -and (Test-Path $exe)) { return $exe }
      }
    }
  }
  return $null
}
try {
  Log "waiting for app exit; mode=$Mode"
  Start-Sleep -Seconds 2
  # Wait up to 10s for the old process to exit (avoid file locks during MSI upgrade).
  $deadline = (Get-Date).AddSeconds(10)
  while ((Get-Process -Name 'dragonfly' -ErrorAction SilentlyContinue) -and (Get-Date) -lt $deadline) {
    Start-Sleep -Milliseconds 300
  }
  if ($Mode -eq 'msi') {
    Log "installing MSI (elevated): $Installer"
    $msiLog = Join-Path $env:TEMP 'dragonfly-msi.log'
    $msiArgs = @('/i', "`"$Installer`"", '/passive', '/norestart', '/L*v', "`"$msiLog`"")
    $p = Start-Process -FilePath 'msiexec.exe' -ArgumentList $msiArgs -Verb RunAs -Wait -PassThru
    $code = $null
    try { $code = $p.ExitCode } catch { Log "cannot read msiexec exit code: $_" }
    Log "msiexec exit code: $code (log: $msiLog)"
    Start-Sleep -Seconds 1
    $target = Get-InstalledExe
    if (-not $target) { $target = $Relaunch }
    Log "restarting: $target"
    Start-Process -FilePath $target -WorkingDirectory (Split-Path $target -Parent)
  } else {
    Log "installing NSIS: $Installer"
    $p = Start-Process -FilePath $Installer -ArgumentList '/S','/UPDATE' -Wait -PassThru
    $code = $null
    try { $code = $p.ExitCode } catch { Log "cannot read nsis exit code: $_" }
    Log "nsis exit code: $code"
    $target = Get-InstalledExe
    if (-not $target) { $target = $Relaunch }
    Log "restarting: $target"
    Start-Process -FilePath $target -WorkingDirectory (Split-Path $target -Parent)
  }
} catch {
  Log "install failed: $_"
  try { Start-Process -FilePath $Relaunch -WorkingDirectory (Split-Path $Relaunch -Parent) } catch { Log "restart failed: $_" }
}
"#;

    let ps1 = path
        .parent()
        .ok_or("no parent dir")?
        .join("install-update.ps1");
    std::fs::write(&ps1, script).map_err(|e| format!("write script: {e}"))?;

    // CREATE_NO_WINDOW：不弹 PowerShell 黑窗；MSI 的 UAC 提示仍会正常出现
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&ps1)
        .arg("-Installer")
        .arg(&path)
        .arg("-Relaunch")
        .arg(&relaunch)
        .arg("-Mode")
        .arg(if is_msi { "msi" } else { "nsis" })
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("launch installer: {e}"))?;

    // 先返回 Ok 让前端收到“安装已启动”，再延迟退出应用释放文件锁。
    // 脚本本身还会等 2s + 旧进程退出，因此这里 400ms 足够。
    let app_handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(400));
        app_handle.exit(0);
    });
    Ok(())
}
