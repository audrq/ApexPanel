//! Ayar penceresinin boru istemcisi: `\\.\pipe\ApexPanel` sunucusuna satır başına bir JSON konuşur.

use crate::ipc::{PipeRequest, PipeResponse};
use crate::pipe::{read_line, Line};
use std::fmt;
use std::fs::File;
use std::io::Write;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY};
use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

#[derive(Debug, Clone, PartialEq)]
pub enum ClientError {
    NoServer,
    Busy,
    Io(String),
    Protocol(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::i18n::{locale, pick, Locale};
        match self {
            ClientError::NoServer => write!(
                f,
                "{}",
                pick("Background service is not running", "后台服务未运行", "Arka plan çalışmıyor")
            ),
            ClientError::Busy => write!(f, "{}", pick("IPC pipe is busy", "通信管道繁忙", "Boru meşgul")),
            ClientError::Io(e) => match locale() {
                Locale::En => write!(f, "Connection error: {e}"),
                Locale::ZhCn => write!(f, "连接错误：{e}"),
                Locale::Tr => write!(f, "Bağlantı hatası: {e}"),
            },
            ClientError::Protocol(e) => match locale() {
                Locale::En => write!(f, "Unexpected response: {e}"),
                Locale::ZhCn => write!(f, "响应格式异常：{e}"),
                Locale::Tr => write!(f, "Beklenmeyen cevap: {e}"),
            },
        }
    }
}

pub struct PipeClient {
    file: File,
    buf: Vec<u8>,
}

fn open(name: &str) -> std::io::Result<File> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(name)
}

impl PipeClient {
    pub fn connect(name: &str) -> Result<PipeClient, ClientError> {
        let file = match open(name) {
            Ok(f) => f,
            Err(e) => match e.raw_os_error().map(|c| c as u32) {
                Some(ERROR_FILE_NOT_FOUND) => return Err(ClientError::NoServer),
                Some(ERROR_PIPE_BUSY) => {
                    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
                    // SAFETY: ad sıfır sonlandırmalı ve çağrı boyunca yaşıyor.
                    unsafe { WaitNamedPipeW(wide.as_ptr(), 2000) };
                    open(name).map_err(|e2| match e2.raw_os_error().map(|c| c as u32) {
                        Some(ERROR_FILE_NOT_FOUND) => ClientError::NoServer,
                        Some(ERROR_PIPE_BUSY) => ClientError::Busy,
                        _ => ClientError::Io(e2.to_string()),
                    })?
                }
                _ => return Err(ClientError::Io(e.to_string())),
            },
        };
        Ok(PipeClient {
            file,
            buf: Vec::new(),
        })
    }

    pub fn request(&mut self, req: &PipeRequest) -> Result<PipeResponse, ClientError> {
        let mut line = serde_json::to_vec(req).map_err(|e| ClientError::Protocol(e.to_string()))?;
        line.push(b'\n');
        self.file
            .write_all(&line)
            .and_then(|_| self.file.flush())
            .map_err(|e| ClientError::Io(e.to_string()))?;
        match read_line(&mut self.file, &mut self.buf) {
            Line::Got(bytes) => {
                serde_json::from_slice(&bytes).map_err(|e| ClientError::Protocol(e.to_string()))
            }
            Line::TooLong => Err(ClientError::Protocol("satır çok uzun".into())),
            Line::Eof => Err(ClientError::Io("bağlantı kapandı".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::StatusData;
    use crate::pipe::spawn;

    #[test]
    fn client_roundtrip_status() {
        let name = format!(r"\\.\pipe\ApexPanel-client-rt-{}", std::process::id());
        let mut srv = spawn(&name, |_| {
            PipeResponse::from_data(Ok(StatusData {
                connected: true,
                battery: Some(55),
                ..Default::default()
            }))
        })
        .unwrap();
        let mut c = PipeClient::connect(&name).unwrap();
        for _ in 0..2 {
            let resp = c.request(&PipeRequest::Status).unwrap();
            assert!(resp.ok);
            let st: StatusData = serde_json::from_value(resp.data.unwrap()).unwrap();
            assert_eq!(st.battery, Some(55));
        }
        drop(c);
        srv.stop();
    }

    #[test]
    fn client_reports_missing_server() {
        let name = format!(r"\\.\pipe\ApexPanel-client-none-{}", std::process::id());
        assert!(matches!(
            PipeClient::connect(&name),
            Err(ClientError::NoServer)
        ));
    }
}
