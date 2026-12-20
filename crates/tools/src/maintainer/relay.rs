use super::*;
use std::{
    io::{BufRead, BufReader, Read},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
struct Budget {
    limit: u64,
    spent: u64,
    reserved: u64,
}
impl Budget {
    fn new(limit: u64) -> Self {
        Self {
            limit,
            spent: 0,
            reserved: 0,
        }
    }
    fn hold(&mut self, n: u64) -> Result<()> {
        ensure!(
            n <= self
                .limit
                .saturating_sub(self.spent)
                .saturating_sub(self.reserved),
            "run budget of {} tokens: {} spent and {} held by requests in flight",
            self.limit,
            self.spent,
            self.reserved
        );
        self.reserved += n;
        Ok(())
    }
    fn finish(&mut self, held: u64, usage: Option<u64>) {
        self.reserved -= held;
        self.spent = usage.map_or(self.limit, |n| self.spent.saturating_add(n));
    }
}
pub(super) struct Relay {
    pub addr: SocketAddr,
    state: Arc<Mutex<Budget>>,
    stop: Arc<AtomicBool>,
}
impl Drop for Relay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
    }
}
struct Handler {
    key: String,
    token: String,
    origin: String,
    state: Arc<Mutex<Budget>>,
}
impl Relay {
    pub(super) fn start(
        bind: &str,
        key: String,
        token: String,
        origin: String,
        limit: u64,
    ) -> Result<Self> {
        let listener = TcpListener::bind(bind)?;
        let addr = listener.local_addr()?;
        let state = Arc::new(Mutex::new(Budget::new(limit)));
        let stop = Arc::new(AtomicBool::new(false));
        let handler = Arc::new(Handler {
            key,
            token,
            origin,
            state: state.clone(),
        });
        let stopping = stop.clone();
        thread::spawn(move || {
            for mut socket in listener.incoming().flatten() {
                if stopping.load(Ordering::Acquire) {
                    break;
                }
                let h = handler.clone();
                if Arc::strong_count(&h) > 34 {
                    continue;
                }
                thread::spawn(move || {
                    if let Err(e) = h.handle(&mut socket) {
                        let body = json!({"type":"error","error":{"type":"invalid_request_error","message":format!("relay: {e}")}});
                        let _ = write!(
                            socket,
                            "HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n{body}"
                        );
                    }
                });
            }
        });
        Ok(Self { addr, state, stop })
    }
    pub(super) fn spent(&self) -> u64 {
        let s = self.state.lock().unwrap();
        s.spent.saturating_add(s.reserved)
    }
}
impl Handler {
    fn handle(&self, s: &mut TcpStream) -> Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(30)))?;
        s.set_write_timeout(Some(Duration::from_secs(30)))?;
        let mut input = BufReader::new(s.take(32768));
        let mut line = String::new();
        input.read_line(&mut line)?;
        let mut parts = line.split_whitespace();
        ensure!(parts.next() == Some("POST"), "only POST");
        let path = parts.next().context("missing path")?;
        ensure!(
            matches!(
                path.strip_suffix("?beta=true").unwrap_or(path),
                "/v1/messages" | "/v1/messages/count_tokens"
            ),
            "only /v1/messages"
        );
        let mut auth = false;
        let mut len = None;
        let mut headers = vec![];
        loop {
            let mut header = String::new();
            ensure!(input.read_line(&mut header)? > 0, "bad headers");
            if header == "\r\n" {
                break;
            }
            let (k, v) = header.split_once(':').context("invalid header")?;
            let k = k.to_ascii_lowercase();
            let v = v.trim();
            match k.as_str() {
                "authorization" => auth = v == format!("Bearer {}", self.key),
                "content-length" => len = Some(v.parse::<usize>()?),
                "anthropic-version" | "anthropic-beta" | "user-agent" | "accept" | "x-app" => {
                    headers.push((k, v.to_owned()))
                }
                _ => (),
            }
        }
        ensure!(auth, "wrong placeholder");
        let n = len.context("missing length")?;
        ensure!(n <= 8 << 20, "body too large");
        input.get_mut().set_limit(n as u64);
        let mut bytes = vec![0; n];
        input.read_exact(&mut bytes)?;
        let mut data: V = serde_json::from_slice(&bytes)?;
        ensure!(data.is_object(), "expected JSON object");
        data["model"] = json!(MODEL);
        let out = serde_json::to_vec(&data)?;
        let max = data["max_tokens"]
            .as_u64()
            .filter(|n| *n > 0)
            .context("missing max_tokens")?;
        let held = max
            .checked_add(out.len() as u64)
            .context("run budget overflow")?;
        self.state.lock().unwrap().hold(held)?;
        let result = self.forward(path, headers, out, s);
        self.state
            .lock()
            .unwrap()
            .finish(held, result.as_ref().ok().copied().flatten());
        result.map(|_| ())
    }
    fn forward(
        &self,
        path: &str,
        headers: Vec<(String, String)>,
        out: Vec<u8>,
        s: &mut TcpStream,
    ) -> Result<Option<u64>> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(600)))
            .build()
            .into();
        let mut req = agent
            .post(format!("{}{path}", self.origin))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .header("Accept-Encoding", "identity");
        for (k, v) in headers {
            req = req.header(k, v)
        }
        let mut res = req.send(out.as_slice()).context("upstream unavailable")?;
        let status = res.status();
        let mime = res
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/json");
        let _ = write!(
            s,
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: {mime}\r\n\r\n"
        );
        let mut stream = res.body_mut().as_reader();
        let mut buf = [0; 8192];
        let mut bytes = vec![];
        loop {
            let n = stream.read(&mut buf)?;
            if n == 0 {
                break;
            }
            ensure!(bytes.len() + n <= 32 << 20, "oversized reply");
            bytes.extend_from_slice(&buf[..n]);
            let _ = s.write_all(&buf[..n]);
        }
        let total = usage(&bytes);
        if status.is_success() && total == 0 {
            println!("no usage readable, charging entire budget");
            Ok(None)
        } else {
            Ok(Some(total))
        }
    }
}
fn usage(bytes: &[u8]) -> u64 {
    let mut counts = [0; 3];
    let mut record = |v: &V| {
        for u in [&v["usage"], &v["message"]["usage"]] {
            for (i, k) in [
                "input_tokens",
                "cache_creation_input_tokens",
                "output_tokens",
            ]
            .iter()
            .enumerate()
            {
                counts[i] = counts[i].max(u[k].as_u64().unwrap_or_default());
            }
        }
    };
    if let Ok(v) = serde_json::from_slice(bytes) {
        record(&v)
    } else {
        for line in bytes.split(|b| *b == b'\n') {
            if let Some(data) = line.strip_prefix(b"data:")
                && let Ok(v) = serde_json::from_slice(data)
            {
                record(&v)
            }
        }
    }
    counts.into_iter().fold(0, u64::saturating_add)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parallel_budget() {
        let mut b = Budget::new(3_000_000);
        assert_eq!((0..8).filter(|_| b.hold(1_000_100).is_ok()).count(), 2);
        b.finish(1_000_100, None);
        assert!(b.hold(1).is_err());
    }
    #[test]
    fn fake_model() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let mut stream = BufReader::new(server.accept().unwrap().0);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(stream.read_line(&mut headers).unwrap() > 0)
            }
            assert!(
                headers
                    .to_lowercase()
                    .contains("authorization: bearer fake")
            );
            let n = headers
                .to_lowercase()
                .lines()
                .find_map(|l| l.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut b = vec![0; n];
            stream.read_exact(&mut b).unwrap();
            assert_eq!(serde_json::from_slice::<V>(&b).unwrap()["model"], MODEL);
            write!(stream.into_inner(),"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\ndata: {{\"usage\":{{\"input_tokens\": 10,\"output_tokens\":1}}}}\n\ndata: {{\"usage\":{{\"output_tokens\":5}}}}\n").unwrap();
        });
        let relay = Relay::start("127.0.0.1:0", "key".into(), "fake".into(), origin, 1000).unwrap();
        let post = |path: &str, n: u64| {
            ureq::post(format!("http://{}{path}", relay.addr))
                .header("Authorization", "Bearer key")
                .send_json(json!({"model":"override","max_tokens":n}))
        };
        assert!(post("/v1/models", 1).is_err());
        assert!(post("/v1/messages", 999).is_err());
        let text = post("/v1/messages?beta=true", 50)
            .unwrap()
            .body_mut()
            .read_to_string()
            .unwrap();
        assert!(text.contains("output_tokens"));
        worker.join().unwrap();
        assert_eq!(relay.spent(), 15)
    }
}
