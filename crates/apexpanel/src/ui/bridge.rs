//! Ayar penceresi ile boru arasındaki köprü: tek G/Ç iş parçacığı, sıralı işler, boşta durum yoklaması.
//! Geri çağrılar köprü iş parçacığında çalışır; olay döngüsüne taşımak çağıranın işidir.

use super::client::{ClientError, PipeClient};
use crate::ipc::{PipeRequest, PipeResponse, StatusData};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type Done = Box<dyn FnOnce(Result<PipeResponse, ClientError>) + Send>;

enum Msg {
    Job(PipeRequest, Done),
    Stop,
}

pub struct Bridge {
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
}

fn request(
    conn: &mut Option<PipeClient>,
    name: &str,
    req: &PipeRequest,
) -> Result<PipeResponse, ClientError> {
    if conn.is_none() {
        *conn = Some(PipeClient::connect(name)?);
    }
    let r = conn.as_mut().expect("bağlantı kuruldu").request(req);
    // Her hatadan sonra bağlantı düşer: satır ortasında kalan (çok uzun, bozuk) bir cevabın
    // kuyruğu sonraki cevap sanılıp akışı kaydırmasın.
    if r.is_err() {
        *conn = None;
    }
    r
}

/// `status` cevabını çözer; bağlantı hataları olduğu gibi kalır, yalnızca hatalı cevap ve çözme
/// hataları `Protocol` olur.
pub fn status_from(res: Result<PipeResponse, ClientError>) -> Result<StatusData, ClientError> {
    let resp = res?;
    if !resp.ok {
        return Err(ClientError::Protocol(resp.error.unwrap_or_default()));
    }
    serde_json::from_value(resp.data.unwrap_or_default())
        .map_err(|e| ClientError::Protocol(e.to_string()))
}

fn status(conn: &mut Option<PipeClient>, name: &str) -> Result<StatusData, ClientError> {
    status_from(request(conn, name, &PipeRequest::Status))
}

impl Bridge {
    pub fn start(
        name: String,
        on_status: impl Fn(Result<StatusData, ClientError>) + Send + 'static,
    ) -> Bridge {
        let (tx, rx) = mpsc::channel::<Msg>();
        let thread = std::thread::spawn(move || {
            let mut conn: Option<PipeClient> = None;
            // Sık gelen işler (yükleme ilerlemesi) durum yoklamasını ertelemesin: süre sabit.
            let period = Duration::from_secs(1);
            let mut due = Instant::now() + period;
            loop {
                match rx.recv_timeout(due.saturating_duration_since(Instant::now())) {
                    Ok(Msg::Job(req, done)) => done(request(&mut conn, &name, &req)),
                    Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                if Instant::now() >= due {
                    on_status(status(&mut conn, &name));
                    due = Instant::now() + period;
                }
            }
        });
        Bridge {
            tx,
            thread: Some(thread),
        }
    }

    pub fn send(
        &self,
        req: PipeRequest,
        done: impl FnOnce(Result<PipeResponse, ClientError>) + Send + 'static,
    ) {
        // Köprü durmuşsa iş sessizce düşer; yalnızca Drop sırasında olur.
        let _ = self.tx.send(Msg::Job(req, Box::new(done)));
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipe::spawn;
    use std::sync::{Arc, Mutex};

    type Seen0 = Result<StatusData, ClientError>;
    type Seen = Vec<Seen0>;

    fn st_resp(battery: u8) -> PipeResponse {
        PipeResponse::from_data(Ok(StatusData {
            connected: true,
            battery: Some(battery),
            ..Default::default()
        }))
    }

    #[test]
    fn bridge_runs_jobs_in_order() {
        let name = format!(r"\\.\pipe\ApexPanel-bridge-order-{}", std::process::id());
        let mut srv = spawn(&name, |req| match req {
            PipeRequest::Pin { name } => PipeResponse::from_data(Ok(name)),
            _ => st_resp(1),
        })
        .unwrap();
        let bridge = Bridge::start(name.clone(), |_| {});
        let (tx, rx) = mpsc::channel();
        for i in 0..5 {
            let tx = tx.clone();
            bridge.send(
                PipeRequest::Pin {
                    name: Some(i.to_string()),
                },
                move |r| tx.send(r).unwrap(),
            );
        }
        for i in 0..5 {
            let r = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
            assert_eq!(r.data.unwrap(), serde_json::json!(i.to_string()));
        }
        drop(bridge);
        srv.stop();
    }

    #[test]
    fn bridge_polls_status_despite_frequent_jobs() {
        let name = format!(r"\\.\pipe\ApexPanel-bridge-busy-{}", std::process::id());
        let mut srv = spawn(&name, |_| st_resp(5)).unwrap();
        let (tx, rx) = mpsc::channel();
        let bridge = Bridge::start(name.clone(), move |s| {
            let _ = tx.send(s);
        });
        // Yükleme ilerlemesi sorulurken olduğu gibi: saniyede birden sık iş.
        let got = (0..20).any(|_| {
            bridge.send(PipeRequest::ScreenStatus, |_| {});
            rx.recv_timeout(Duration::from_millis(200)).is_ok()
        });
        assert!(got);
        drop(bridge);
        srv.stop();
    }

    #[test]
    fn bridge_polls_status() {
        let name = format!(r"\\.\pipe\ApexPanel-bridge-poll-{}", std::process::id());
        let mut srv = spawn(&name, |_| st_resp(77)).unwrap();
        let (tx, rx) = mpsc::channel();
        let bridge = Bridge::start(name.clone(), move |s| {
            let _ = tx.send(s);
        });
        let s = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(s.battery, Some(77));
        drop(bridge);
        srv.stop();
    }

    #[test]
    fn bridge_reconnects_after_server_restart() {
        let name = format!(r"\\.\pipe\ApexPanel-bridge-re-{}", std::process::id());
        let mut srv = spawn(&name, |_| st_resp(10)).unwrap();
        let seen: Arc<Mutex<Seen>> = Arc::default();
        let seen2 = seen.clone();
        let bridge = Bridge::start(name.clone(), move |s| seen2.lock().unwrap().push(s));
        let wait = |pred: &dyn Fn(&[Seen0]) -> bool| {
            for _ in 0..100 {
                if pred(&seen.lock().unwrap()) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            panic!("beklenen durum gelmedi");
        };
        wait(&|v| v.iter().any(|r| r.is_ok()));
        srv.stop();
        drop(srv);
        wait(&|v| v.iter().any(|r| r.is_err()));
        let n = seen.lock().unwrap().len();
        let mut srv2 = spawn(&name, |_| st_resp(20)).unwrap();
        wait(&|v| {
            v[n..]
                .iter()
                .any(|r| matches!(r, Ok(s) if s.battery == Some(20)))
        });
        drop(bridge);
        srv2.stop();
    }

    #[test]
    fn bridge_drops_connection_after_any_error() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let name = format!(r"\\.\pipe\ApexPanel-bridge-drop-{}", std::process::id());
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        let mut srv = spawn(&name, move |_| {
            if n2.fetch_add(1, Ordering::SeqCst) == 0 {
                // Satır sınırını aşan cevap: istemci `Protocol("satır çok uzun")` görür.
                PipeResponse::err("x".repeat(crate::pipe::MAX_LINE + 100))
            } else {
                st_resp(5)
            }
        })
        .unwrap();
        let mut conn = None;
        let r = request(&mut conn, &name, &PipeRequest::Status);
        assert!(matches!(r, Err(ClientError::Protocol(_))), "{r:?}");
        assert!(conn.is_none(), "hata sonrası bağlantı düşmeli");
        let st = status(&mut conn, &name).unwrap();
        assert_eq!(st.battery, Some(5));
        assert!(conn.is_some());
        srv.stop();
    }

    #[test]
    fn status_from_keeps_client_errors() {
        assert_eq!(
            status_from(Err(ClientError::NoServer)),
            Err(ClientError::NoServer)
        );
        assert!(matches!(
            status_from(Ok(PipeResponse::err("kötü"))),
            Err(ClientError::Protocol(m)) if m == "kötü"
        ));
        let st = status_from(st_resp_ok()).unwrap();
        assert_eq!(st.battery, Some(9));
    }

    fn st_resp_ok() -> Result<PipeResponse, ClientError> {
        Ok(st_resp(9))
    }
}
