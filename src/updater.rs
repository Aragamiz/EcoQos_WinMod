//! Native WinHTTP client for GitHub Releases update checks and remote Mod registry pulls.

use std::ffi::c_void;

use serde::Deserialize;
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts, INTERNET_DEFAULT_HTTPS_PORT,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

pub const REPO_OWNER: &str = "Aragamiz";
pub const REPO_NAME: &str = "EcoQos_WinMod";
pub const REPO_URL: &str = "https://github.com/Aragamiz/EcoQos_WinMod";
pub const RELEASES_URL: &str = "https://github.com/Aragamiz/EcoQos_WinMod/releases";

const MAX_RESPONSE_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub html_url: String,
    pub published_at: String,
    pub body: String,
    pub is_newer: bool,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    body: String,
}

pub fn check_latest(current_version: &str) -> Result<ReleaseInfo, String> {
    let path = format!("/repos/{REPO_OWNER}/{REPO_NAME}/releases/latest");
    let raw = https_get("api.github.com", &path, true)?;
    let release: GitHubRelease =
        serde_json::from_slice(&raw).map_err(|e| format!("解析 GitHub 响应失败：{e}"))?;

    let is_newer = is_newer_version(&release.tag_name, current_version);
    Ok(ReleaseInfo {
        tag_name: release.tag_name,
        html_url: release.html_url,
        published_at: release
            .published_at
            .split('T')
            .next()
            .unwrap_or("")
            .to_string(),
        body: release.body,
        is_newer,
    })
}

/// Fetch an arbitrary `https://host/path` resource (used by the Mod registry client).
pub fn https_get_url(url: &str) -> Result<Vec<u8>, String> {
    let rest = url
        .trim()
        .strip_prefix("https://")
        .ok_or_else(|| "仅支持 https:// 地址".to_string())?;
    let (host, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host.is_empty() {
        return Err("无效的 URL 主机名".to_string());
    }
    https_get(host, path, false)
}

pub fn open_url(url: &str) {
    let verb = crate::win::wide("open");
    let target = crate::win::wide(url);
    unsafe {
        let _ = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn https_get(host: &str, path: &str, github_api: bool) -> Result<Vec<u8>, String> {
    unsafe {
        let agent = crate::win::wide(&format!("EcoQoS_WinMod/{}", env!("CARGO_PKG_VERSION")));
        let session = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("初始化 WinHTTP 会话失败".to_string());
        }

        let host_w = crate::win::wide(host);
        let connect = WinHttpConnect(
            session,
            PCWSTR(host_w.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        );
        if connect.is_null() {
            let _ = WinHttpCloseHandle(session);
            return Err(format!("连接 {host} 失败"));
        }

        let path_w = crate::win::wide(path);
        let request = WinHttpOpenRequest(
            connect,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err("创建 HTTPS 请求失败".to_string());
        }

        let _ = WinHttpSetTimeouts(request, 6000, 6000, 8000, 8000);
        if github_api {
            let headers = crate::win::wide(
                "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n",
            );
            let _ = WinHttpAddRequestHeaders(
                request,
                &headers[..headers.len().saturating_sub(1)],
                WINHTTP_ADDREQ_FLAG_ADD,
            );
        }

        let send_ok = WinHttpSendRequest(request, None, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(request, std::ptr::null_mut()).is_ok();
        if !send_ok {
            let _ = WinHttpCloseHandle(request);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err(format!("请求 {host} 失败（请检查网络或代理）"));
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        );
        if status != 200 {
            let _ = WinHttpCloseHandle(request);
            let _ = WinHttpCloseHandle(connect);
            let _ = WinHttpCloseHandle(session);
            return Err(format!("服务器返回状态码 HTTP {status}"));
        }

        let mut body = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(request, &mut avail).is_err() || avail == 0 {
                break;
            }
            let remaining = MAX_RESPONSE_BYTES.saturating_sub(body.len());
            if remaining == 0 {
                break;
            }
            let to_read = (avail as usize).min(remaining);
            let start = body.len();
            body.resize(start + to_read, 0);
            let mut read: u32 = 0;
            if WinHttpReadData(
                request,
                body[start..].as_mut_ptr() as *mut c_void,
                to_read as u32,
                &mut read,
            )
            .is_err()
            {
                body.truncate(start);
                break;
            }
            body.truncate(start + read as usize);
            if read == 0 {
                break;
            }
        }

        let _ = WinHttpCloseHandle(request);
        let _ = WinHttpCloseHandle(connect);
        let _ = WinHttpCloseHandle(session);
        Ok(body)
    }
}

pub fn is_newer_version(candidate: &str, current: &str) -> bool {
    let parse = |s: &str| -> ((u32, u32, u32), bool, String) {
        let trimmed = s.trim().trim_start_matches(['v', 'V']);
        let (core, pre) = match trimmed.split_once('-') {
            Some((c, p)) => (c, p.to_string()),
            None => (trimmed, String::new()),
        };
        let mut nums = core.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
        let major = nums.next().unwrap_or(0);
        let minor = nums.next().unwrap_or(0);
        let patch = nums.next().unwrap_or(0);
        ((major, minor, patch), pre.is_empty(), pre)
    };
    parse(candidate) > parse(current)
}

#[cfg(test)]
mod tests {
    use super::is_newer_version;

    #[test]
    fn compares_semver_versions() {
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(is_newer_version("0.1.1", "0.1.0"));
        assert!(!is_newer_version("v0.1.0", "0.1.0"));
    }
}
