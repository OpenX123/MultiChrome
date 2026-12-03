#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, assets: Vec<Value>) -> Value {
        json!({"tag_name":tag,"draft":false,"prerelease":false,"assets":assets})
    }

    fn portable(tag: &str) -> Value {
        json!({
            "name": PORTABLE_ASSET,
            "state": "uploaded",
            "browser_download_url": format!("{DOWNLOAD_BASE}/{tag}/{PORTABLE_ASSET}"),
            "digest": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "size": 128
        })
    }

    #[test]
    fn only_accepts_a_newer_stable_portable_release() {
        let update = parse_release(
            release("v0.2.2", vec![portable("v0.2.2")]),
            "0.2.1",
            Kind::Portable,
        )
        .unwrap()
        .unwrap();
        assert_eq!(update.version, "0.2.2");
        assert!(
            parse_release(release("v0.2.1", vec![]), "0.2.2", Kind::Portable)
                .unwrap()
                .is_none()
        );
        assert!(parse_release(release("v0.2.3-beta.1", vec![]), "0.2.2", Kind::Portable).is_err());
    }

    #[test]
    fn rejects_untrusted_release_assets() {
        let valid = portable("v0.2.2");
        for (name, change) in [
            ("digest", Value::Null),
            ("size", json!(MAX_ASSET_BYTES + 1)),
            (
                "browser_download_url",
                json!("https://github.com.attacker.example/file.zip"),
            ),
            (
                "browser_download_url",
                json!(format!("{DOWNLOAD_BASE}/v0.2.1/{PORTABLE_ASSET}")),
            ),
        ] {
            let mut forged = valid.clone();
            forged[name] = change;
            assert!(
                parse_release(release("v0.2.2", vec![forged]), "0.2.1", Kind::Portable).is_err(),
                "{name}"
            );
        }
        assert!(
            parse_release(
                release("v0.2.2", vec![valid.clone(), valid]),
                "0.2.1",
                Kind::Portable
            )
            .is_err()
        );
    }

    #[test]
    fn release_download_redirects_require_https_and_exact_asset_hosts() {
        assert!(
            redirect_target("https://release-assets.githubusercontent.com/file?signature=abc")
                .is_ok()
        );
        assert!(
            redirect_target("https://release-assets.githubusercontent.com.attacker.example/file")
                .is_err()
        );
        assert!(redirect_target("http://release-assets.githubusercontent.com/file").is_err());
        assert!(
            redirect_target("https://example.com@release-assets.githubusercontent.com/file")
                .is_err()
        );
    }

    #[test]
    fn verifies_exact_download_size_and_digest() {
        let bytes = b"MultiChrome release data";
        let mut update = AvailableUpdate {
            version: "0.2.3".into(),
            kind: Kind::Installed,
            size: bytes.len() as u64,
            sha256: Sha256::digest(bytes).into(),
        };
        let mut output = Vec::new();
        verify_and_copy(&bytes[..], &mut output, &update).unwrap();
        assert_eq!(output, bytes);
        assert!(verify_and_copy(&bytes[..bytes.len() - 1], io::sink(), &update).is_err());
        update.size -= 1;
        assert!(verify_and_copy(&bytes[..], io::sink(), &update).is_err());
        update.size += 1;
        update.sha256[0] ^= 1;
        assert!(verify_and_copy(&bytes[..], io::sink(), &update).is_err());
    }

    #[test]
    #[ignore = "requires internet access"]
    fn github_latest_smoke_test() {
        let response = request(RELEASE_API, "application/vnd.github+json", false).unwrap();
        response.require_ok().unwrap();
        let metadata: Value = serde_json::from_reader(response.take(MAX_METADATA_BYTES)).unwrap();
        let tag = metadata["tag_name"].as_str().unwrap();
        assert!(!tag.is_empty());
        let asset = metadata["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|asset| {
                asset["name"]
                    .as_str()
                    .is_some_and(|name| name.ends_with(".exe"))
            })
            .unwrap();
        let href = asset["browser_download_url"].as_str().unwrap();
        assert!(href.starts_with(&format!("{DOWNLOAD_BASE}/{tag}/")));
        let mut package = request(href, "application/octet-stream", true).unwrap();
        package.require_ok().unwrap();
        let mut header = [0; 2];
        package.read_exact(&mut header).unwrap();
        assert_eq!(&header, b"MZ");
    }
}
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::c_void,
    fs::File,
    io::{self, Read, Write},
    os::windows::ffi::OsStrExt,
    ptr,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use url::Url;
use windows::{
    Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    },
    core::PCWSTR,
};

#[path = "update_apply.rs"]
mod transaction;
pub(crate) use transaction::{apply, mark_ready};

const RELEASE_API: &str = "https://api.github.com/repos/OpenX123/MultiChrome/releases/latest";
const DOWNLOAD_BASE: &str = "https://github.com/OpenX123/MultiChrome/releases/download";
const INSTALLER_ASSET: &str = "MultiChrome-win-x64-setup.exe";
const PORTABLE_ASSET: &str = "MultiChrome-win-x64-portable.zip";
const MAX_METADATA_BYTES: u64 = 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;
const IO_BUFFER_BYTES: usize = 64 * 1024;
const STAGING_PREFIX: &str = "MultiChrome-update-";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum Kind {
    Installed,
    Portable,
}

impl Kind {
    fn asset_name(self) -> &'static str {
        match self {
            Self::Installed => INSTALLER_ASSET,
            Self::Portable => PORTABLE_ASSET,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct AvailableUpdate {
    pub(crate) version: String,
    kind: Kind,
    size: u64,
    sha256: [u8; 32],
}

impl AvailableUpdate {
    fn download_url(&self) -> String {
        format!(
            "{DOWNLOAD_BASE}/v{}/{}",
            self.version,
            self.kind.asset_name()
        )
    }

    fn validate(&self) -> Result<(), String> {
        if stable_version(&self.version)? <= stable_version(env!("CARGO_PKG_VERSION"))? {
            return Err("更新版本必须高于当前版本".into());
        }
        validate_size(self.size)
    }
}

pub(crate) struct PreparedUpdate {
    stage: TempDir,
    update: AvailableUpdate,
}

pub(crate) fn check() -> Result<Option<AvailableUpdate>, String> {
    let target = env::current_exe().map_err(|e| format!("读取 MultiChrome 路径失败：{e}"))?;
    let kind = transaction::install_kind(&target)?;
    let response = request(RELEASE_API, "application/vnd.github+json", false)?;
    if response.status()? == 404 {
        return Ok(None);
    }
    response.require_ok()?;
    let mut metadata = Vec::new();
    response
        .take(MAX_METADATA_BYTES + 1)
        .read_to_end(&mut metadata)
        .map_err(|e| format!("读取 GitHub 发布信息失败：{e}"))?;
    if metadata.len() as u64 > MAX_METADATA_BYTES {
        return Err("GitHub 发布信息超出大小限制".into());
    }
    let release =
        serde_json::from_slice(&metadata).map_err(|e| format!("GitHub 发布信息格式无效：{e}"))?;
    parse_release(release, env!("CARGO_PKG_VERSION"), kind)
}

pub(crate) fn prepare(update: AvailableUpdate) -> Result<PreparedUpdate, String> {
    update.validate()?;
    let stage = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir()
        .map_err(|e| format!("创建更新临时目录失败：{e}"))?;
    let path = stage.path().join(update.kind.asset_name());
    let mut output = File::create_new(path).map_err(|e| format!("创建更新包失败：{e}"))?;
    let response = request(&update.download_url(), "application/octet-stream", true)?;
    response.require_ok()?;
    verify_and_copy(response, &mut output, &update)?;
    output
        .sync_all()
        .map_err(|e| format!("保存更新包失败：{e}"))?;
    Ok(PreparedUpdate { stage, update })
}

fn stable_version(version: &str) -> Result<[u64; 3], String> {
    let mut components = version.split('.');
    let mut numeric = [0; 3];
    for part in &mut numeric {
        *part = components
            .next()
            .filter(|p| {
                !p.is_empty()
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && (p.len() == 1 || !p.starts_with('0'))
            })
            .and_then(|p| p.parse().ok())
            .ok_or("发布版本必须使用 X.Y.Z 格式")?;
    }
    if components.next().is_some() {
        return Err("发布版本必须使用 X.Y.Z 格式".into());
    }
    Ok(numeric)
}

fn validate_size(size: u64) -> Result<(), String> {
    if !(1..=MAX_ASSET_BYTES).contains(&size) {
        return Err("更新包大小超出允许范围".into());
    }
    Ok(())
}

fn parse_release(
    release: Value,
    current: &str,
    kind: Kind,
) -> Result<Option<AvailableUpdate>, String> {
    if release["draft"].as_bool() != Some(false) || release["prerelease"].as_bool() != Some(false) {
        return Err("GitHub 发布项必须是已发布的正式版本".into());
    }
    let version = release["tag_name"]
        .as_str()
        .and_then(|tag| tag.strip_prefix('v'))
        .ok_or("正式发布标签必须使用 vX.Y.Z 格式")?;
    if stable_version(version)? <= stable_version(current)? {
        return Ok(None);
    }
    let assets = release["assets"]
        .as_array()
        .ok_or("GitHub 发布信息缺少安装包列表")?;
    let name = kind.asset_name();
    let mut matches = assets
        .iter()
        .filter(|asset| asset["name"].as_str() == Some(name));
    let asset = matches
        .next()
        .ok_or_else(|| format!("GitHub 发布项缺少 {name}"))?;
    if matches.next().is_some() || asset["state"].as_str() != Some("uploaded") {
        return Err(format!("GitHub 发布项中的 {name} 重复或上传未完成"));
    }
    let size = asset["size"]
        .as_u64()
        .ok_or("GitHub 发布项缺少更新包大小")?;
    validate_size(size)?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("GitHub 发布项缺少有效的 SHA-256 摘要")?;
    let mut sha256 = [0; 32];
    for (index, byte) in sha256.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&digest[2 * index..2 * index + 2], 16)
            .map_err(|_| "GitHub 发布项的 SHA-256 摘要无效")?;
    }
    let update = AvailableUpdate {
        version: version.into(),
        kind,
        size,
        sha256,
    };
    if asset["browser_download_url"].as_str() != Some(update.download_url().as_str()) {
        return Err("更新包链接与 MultiChrome 官方发布地址不匹配".into());
    }
    Ok(Some(update))
}

fn verify_and_copy(
    input: impl Read,
    mut output: impl Write,
    update: &AvailableUpdate,
) -> Result<(), String> {
    validate_size(update.size)?;
    let mut input = input.take(update.size + 1);
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; IO_BUFFER_BYTES];
    let mut total = 0;
    loop {
        let bytes = input
            .read(&mut buffer)
            .map_err(|e| format!("读取更新包失败：{e}"))?;
        if bytes == 0 {
            break;
        }
        total += bytes as u64;
        if total > update.size {
            return Err("更新包比 GitHub 发布信息中的大小更大".into());
        }
        hash.update(&buffer[..bytes]);
        output
            .write_all(&buffer[..bytes])
            .map_err(|e| format!("写入更新包失败：{e}"))?;
    }
    if total != update.size {
        return Err("更新包下载不完整".into());
    }
    if hash.finalize().as_slice() != update.sha256 {
        return Err("更新包 SHA-256 校验失败".into());
    }
    Ok(())
}

fn secure_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|_| "更新服务器返回了无效链接")?;
    if !raw.starts_with("https://")
        || url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.port().is_some()
        || url.host_str().is_none()
    {
        return Err("更新链接必须使用 HTTPS 和可信主机".into());
    }
    Ok(url)
}

fn redirect_target(raw: &str) -> Result<Url, String> {
    let url = secure_url(raw)?;
    match url.host_str() {
        Some(
            "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com"
            | "github-releases.githubusercontent.com",
        ) => Ok(url),
        _ => Err("GitHub 更新包重定向到了未经允许的主机".into()),
    }
}

struct HttpHandle(*mut c_void);

impl HttpHandle {
    fn new(raw: *mut c_void) -> io::Result<Self> {
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(raw))
    }
}

impl Drop for HttpHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

struct Response {
    request: HttpHandle,
    _connection: HttpHandle,
    _session: HttpHandle,
    deadline: Instant,
}

impl Response {
    fn status(&self) -> Result<u32, String> {
        let mut status = 0_u32;
        let mut size = size_of::<u32>() as u32;
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(ptr::from_mut(&mut status).cast()),
                &mut size,
                ptr::null_mut(),
            )
        }
        .map_err(|e| format!("获取 GitHub 响应状态失败：{e}"))?;
        Ok(status)
    }

    fn require_ok(&self) -> Result<(), String> {
        let status = self.status()?;
        if status != 200 {
            return Err(format!("GitHub 返回 HTTP {status}"));
        }
        Ok(())
    }

    fn location(&self) -> Result<String, String> {
        let mut buffer = vec![0_u16; 8192];
        let mut size = (buffer.len() * size_of::<u16>()) as u32;
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_LOCATION,
                PCWSTR::null(),
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
                ptr::null_mut(),
            )
        }
        .map_err(|e| format!("读取 GitHub 更新包跳转失败：{e}"))?;
        String::from_utf16(&buffer[..size as usize / size_of::<u16>()])
            .map_err(|_| "GitHub 更新包跳转链接编码无效".into())
    }
}

impl Read for Response {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "GitHub 请求超时"));
        }
        let mut bytes = 0;
        unsafe {
            WinHttpReadData(
                self.request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut bytes,
            )
        }
        .map_err(io::Error::other)?;
        Ok(bytes as usize)
    }
}

fn request(raw: &str, accept: &str, follow_asset_redirect: bool) -> Result<Response, String> {
    let mut url = secure_url(raw)?;
    let deadline =
        Instant::now() + Duration::from_secs(if follow_asset_redirect { 240 } else { 60 });
    for _ in 0..=4 {
        if Instant::now() >= deadline {
            return Err("GitHub 请求超时".into());
        }
        let response =
            send_request(&url, accept, deadline).map_err(|e| format!("GitHub 请求失败：{e}"))?;
        if !follow_asset_redirect || !matches!(response.status()?, 301 | 302 | 303 | 307 | 308) {
            return Ok(response);
        }
        url = redirect_target(&response.location()?)?;
    }
    Err("GitHub 更新包跳转次数超出限制".into())
}

fn send_request(url: &Url, accept: &str, deadline: Instant) -> io::Result<Response> {
    let agent = wide(concat!("MultiChrome/", env!("CARGO_PKG_VERSION")));
    let host = wide(url.host_str().expect("validated HTTPS host"));
    let verb = wide("GET");
    let object = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    };
    let object = wide(object);
    let headers = format!("Accept: {accept}\r\nX-GitHub-Api-Version: 2022-11-28\r\n")
        .encode_utf16()
        .collect::<Vec<_>>();
    // The Windows HTTP client validates the server certificate and uses the system proxy.
    unsafe {
        let session = HttpHandle::new(WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 8_000, 8_000, 15_000, 15_000)?;
        let connection = HttpHandle::new(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0))?;
        let request = HttpHandle::new(WinHttpOpenRequest(
            connection.0,
            PCWSTR(verb.as_ptr()),
            PCWSTR(object.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()),
        )?;
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, ptr::null_mut())?;
        Ok(Response {
            request,
            _connection: connection,
            _session: session,
            deadline,
        })
    }
}

fn wide(value: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    value
        .as_ref()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}
