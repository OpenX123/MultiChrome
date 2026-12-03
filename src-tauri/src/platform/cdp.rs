use super::{Instance, OwnedHandle, process_creation};
use serde_json::{Value, json};
use std::fs::File;
use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::os::windows::fs::MetadataExt;
use std::time::{Duration, Instant};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket, client::client_with_config};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const TIMEOUT: Duration = Duration::from_secs(2);
const PATH_PREFIX: &str = "/devtools/browser/";

pub(super) fn parse_endpoint(raw: &str) -> Option<(u16, &str)> {
    let mut lines = raw.lines();
    let port = lines
        .next()?
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)?;
    let path = lines.next()?;
    let uuid = path.strip_prefix(PATH_PREFIX)?;
    if lines.next().is_some() || uuid.len() != 36 {
        return None;
    }
    let valid = uuid.bytes().enumerate().all(|(index, value)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            value == b'-'
        } else {
            value.is_ascii_hexdigit()
        }
    });
    valid.then_some((port, path))
}

fn listener_rows<Row: Copy>(family: u32) -> Option<Vec<Row>> {
    let mut size = 0u32;
    let status = unsafe {
        GetExtendedTcpTable(
            None,
            &mut size,
            false,
            family,
            TCP_TABLE_OWNER_PID_LISTENER,
            0,
        )
    };
    if status != ERROR_INSUFFICIENT_BUFFER.0 {
        return None;
    }
    for _ in 0..3 {
        if size < 4 || size > 32 * 1024 * 1024 {
            return None;
        }
        let mut buffer = vec![0u32; (size as usize).div_ceil(4)];
        let status = unsafe {
            GetExtendedTcpTable(
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
                false,
                family,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER.0 {
            continue;
        }
        if status != 0 || size < 4 {
            return None;
        }
        let count = *buffer.first()? as usize;
        if count > ((size - 4) as usize) / std::mem::size_of::<Row>() {
            return None;
        }
        // The native table begins with a DWORD count followed by records with DWORD alignment.
        let data = unsafe { buffer.as_ptr().add(1).cast::<Row>() };
        return Some(unsafe { std::slice::from_raw_parts(data, count) }.to_vec());
    }
    None
}

fn port_matches(encoded: u32, port: u16) -> bool {
    u16::from_be(encoded as u16) == port
}

fn owned_loopback(port: u16, pid: u32) -> bool {
    let Some(v4) = listener_rows::<MIB_TCPROW_OWNER_PID>(u32::from(AF_INET.0)) else {
        return false;
    };
    let Some(v6) = listener_rows::<MIB_TCP6ROW_OWNER_PID>(u32::from(AF_INET6.0)) else {
        return false;
    };
    // The listener table already selects listening endpoints. Windows can leave dwState unset.
    let mut listeners = v4.iter().filter(|row| port_matches(row.dwLocalPort, port));
    let Some(row) = listeners.next() else {
        return false;
    };
    row.dwOwningPid == pid
        && row.dwLocalAddr.to_ne_bytes() == Ipv4Addr::LOCALHOST.octets()
        && listeners.next().is_none()
        && v6
            .iter()
            .filter(|row| port_matches(row.dwLocalPort, port))
            .all(|row| {
                row.dwOwningPid == pid && row.ucLocalAddr == std::net::Ipv6Addr::LOCALHOST.octets()
            })
}

struct BrowserSocket {
    socket: WebSocket<TcpStream>,
    next_id: u32,
    port: u16,
}

impl BrowserSocket {
    fn connect(instance: &Instance, process: &OwnedHandle) -> Result<Self, String> {
        let created = process_creation(process.0)?;
        let root = instance.root.as_ref().ok_or("Chrome 数据目录归属未确认")?;
        let port_path = root.join("DevToolsActivePort");
        let metadata =
            std::fs::symlink_metadata(&port_path).map_err(|_| "此 Chrome 没有发布当前调试端点")?;
        if !metadata.is_file()
            || metadata.len() > 512
            || metadata.last_write_time() < created
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        {
            return Err("Chrome 调试端点文件早于当前进程，或文件类型不受支持".into());
        }
        let mut content = String::new();
        File::open(&port_path)
            .map_err(|_| "无法打开 Chrome 调试端点文件")?
            .take(513)
            .read_to_string(&mut content)
            .map_err(|_| "无法读取 Chrome 调试端点文件")?;
        let (port, path) = parse_endpoint(&content).ok_or("Chrome 调试端点格式无效")?;
        if !owned_loopback(port, instance.pid) {
            return Err("无法核实 Chrome 调试端口属于此进程的本机监听".into());
        }
        let address: SocketAddr = (Ipv4Addr::LOCALHOST, port).into();
        let stream = TcpStream::connect_timeout(&address, TIMEOUT)
            .map_err(|_| "无法连接已核验的 Chrome 调试端口")?;
        stream
            .set_read_timeout(Some(TIMEOUT))
            .map_err(|_| "无法设置 Chrome 调试端口读取超时")?;
        stream
            .set_write_timeout(Some(TIMEOUT))
            .map_err(|_| "无法设置 Chrome 调试端口写入超时")?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(8 * 1024 * 1024))
            .max_frame_size(Some(8 * 1024 * 1024));
        let (socket, _) = client_with_config(format!("ws://{address}{path}"), stream, Some(config))
            .map_err(|_| "已核验的 Chrome 调试端口未完成 WebSocket 握手")?;
        if process_creation(process.0)? != created || !owned_loopback(port, instance.pid) {
            return Err("Chrome 调试端点归属已改变".into());
        }
        let mut browser = Self {
            socket,
            next_id: 1,
            port,
        };
        let version = browser
            .send("Browser.getVersion", true)?
            .ok_or("Chrome 没有返回浏览器版本")?;
        let product = version
            .get("product")
            .and_then(Value::as_str)
            .ok_or("Chrome 返回的浏览器版本无效")?;
        if product.starts_with("Chrome/") || product.starts_with("HeadlessChrome/") {
            Ok(browser)
        } else {
            Err("调试端点返回的产品类型不属于 Chrome".into())
        }
    }

    fn send(&mut self, method: &str, wait: bool) -> Result<Option<Value>, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.socket
            .send(Message::Text(
                json!({ "id": id, "method": method }).to_string().into(),
            ))
            .map_err(|error| format!("无法向已验证的 Chrome 调试端点发送请求：{error}"))?;
        if !wait {
            return Ok(None);
        }
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("Chrome 调试端点响应超时".into());
            }
            self.socket
                .get_mut()
                .set_read_timeout(Some(remaining))
                .map_err(|error| format!("无法设置 Chrome 响应超时：{error}"))?;
            let message = self
                .socket
                .read()
                .map_err(|error| format!("Chrome 调试连接已关闭或超时：{error}"))?;
            let Message::Text(content) = message else {
                if matches!(message, Message::Close(_)) {
                    return Err("Chrome 已关闭调试连接".into());
                }
                continue;
            };
            let mut value: Value = serde_json::from_str(content.as_str())
                .map_err(|_| "Chrome 调试响应不是有效 JSON")?;
            if value["id"].as_u64() != Some(u64::from(id)) {
                continue;
            }
            if value.get("error").is_some() {
                return Err(format!("Chrome 拒绝了 {method} 请求"));
            }
            return Ok(Some(value["result"].take()));
        }
    }
}

pub(super) fn close(instance: &Instance, process: &OwnedHandle) -> Result<bool, String> {
    let Ok(mut browser) = BrowserSocket::connect(instance, process) else {
        return Ok(false);
    };
    process_creation(process.0)?;
    if !owned_loopback(browser.port, instance.pid) {
        return Ok(false);
    }
    browser.send("Browser.close", false)?;
    Ok(true)
}

pub(super) fn page_targets(
    instance: &Instance,
    process: &OwnedHandle,
) -> Result<Vec<String>, String> {
    let mut browser = BrowserSocket::connect(instance, process)?;
    let response = browser
        .send("Target.getTargets", true)?
        .ok_or("Chrome 没有返回页面列表")?;
    let targets = response["targetInfos"]
        .as_array()
        .ok_or("Chrome 返回了无效的页面列表")?;
    let mut pages = targets
        .iter()
        .filter(|target| target["type"] == "page")
        .filter_map(|target| target["url"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    pages.sort();
    Ok(pages)
}
