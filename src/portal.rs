use crate::model::PortalSubmission;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;

pub const PORTAL_PORT: u16 = 8080;
const GLITCH_AUDIO: &[u8] = include_bytes!("../assets/glitch_transition.mp3");

const PORTAL_HTML: &str = r#"<!DOCTYPE html>
<html lang="id">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Akses Ditangguhkan</title>
<style>
  body { font-family: system-ui, -apple-system, sans-serif; background: #111827; color: #f3f4f6; margin: 0; padding: 24px; display: flex; justify-content: center; align-items: center; min-height: 100vh; box-sizing: border-box; }
  #intro-screen { position: fixed; inset: 0; display: flex; align-items: center; justify-content: center; text-align: center; padding: 24px; cursor: pointer; background: #111827; z-index: 20; }
  #intro-screen h1 { font-size: clamp(2rem, 8vw, 4.5rem); font-weight: 800; color: #fbbf24; line-height: 1.25; margin: 0; user-select: none; }
  .card { display: none; background: #1f2937; border: 1px solid #374151; border-radius: 12px; padding: 24px; max-width: 440px; width: 100%; box-shadow: 0 10px 25px rgba(0,0,0,0.4); }
  .card h1 { font-size: 1.25rem; margin-top: 0; color: #fbbf24; line-height: 1.4; }
  input[type="text"], textarea { width: 100%; margin-top: 14px; padding: 10px 12px; border-radius: 8px; border: 1px solid #4b5563; background: #111827; color: #f9fafb; font-size: 1rem; box-sizing: border-box; }
  button { margin-top: 20px; width: 100%; padding: 12px; border: none; border-radius: 8px; background: #2563eb; color: white; font-size: 1rem; font-weight: 600; cursor: pointer; }
  button:hover { background: #1d4ed8; }
</style>
</head>
<body>
  <div id="intro-screen" onclick="startPortal()">
    <h1>Ngapain hayo pake hotspot orang. Tau dari mana pwnya</h1>
  </div>
  <audio id="glitch-audio" src="/audio/glitch_transition.mp3" loop preload="auto"></audio>
  <div id="form-screen" class="card">
    <h1>Ngapain hayo pake hotspot orang. Tau dari mana pwnya</h1>
    <form id="portal-form" method="POST" action="/submit">
      <textarea id="q1" name="q1" rows="2" required placeholder="Jawaban 1"></textarea>
      <input id="q2" type="text" name="q2" required placeholder="Jawaban 2" />
      <button type="submit">Kirim Jawaban</button>
    </form>
  </div>
  <script>
    function startPortal() {
      var audio = document.getElementById('glitch-audio');
      audio.loop = true;
      audio.play().catch(function(){});
      document.getElementById('intro-screen').style.display = 'none';
      document.getElementById('form-screen').style.display = 'block';
    }
    document.getElementById('portal-form').addEventListener('submit', function() {
      var audio = document.getElementById('glitch-audio');
      audio.pause();
      audio.currentTime = 0;
    });
  </script>
</body>
</html>"#;

const SUBMITTED_HTML: &str = r#"<!DOCTYPE html>
<html lang="id">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>Jawaban Terkirim</title>
<style>
  body { font-family: system-ui, -apple-system, sans-serif; background: #111827; color: #f3f4f6; margin: 0; padding: 24px; display: flex; justify-content: center; align-items: center; min-height: 100vh; box-sizing: border-box; }
  .card { background: #1f2937; border: 1px solid #374151; border-radius: 12px; padding: 24px; max-width: 440px; width: 100%; text-align: center; }
  h1 { font-size: 1.2rem; color: #34d399; margin-top: 0; }
  p { color: #d1d5db; line-height: 1.5; }
</style>
</head>
<body>
  <div class="card">
    <h1>Jawaban Terkirim</h1>
    <p>Jawaban kamu sudah dikirim ke pemilik hotspot. Tunggu sampai aksesmu dibuka kembali.</p>
  </div>
</body>
</html>"#;

pub fn start_portal_server(
    bind_addr: String,
    gateway_ip: String,
    tx: UnboundedSender<PortalSubmission>,
    log_tx: UnboundedSender<String>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let listener = match TcpListener::bind(&bind_addr).await {
            Ok(l) => l,
            Err(e) => {
                let _ = log_tx.send(format!("[ERROR] Portal server failed to bind {}: {}", bind_addr, e));
                return;
            }
        };
        let _ = log_tx.send(format!("[INFO] Captive portal listening on {}", bind_addr));

        loop {
            let (mut stream, peer_addr) = match listener.accept().await {
                Ok(conn) => conn,
                Err(_) => continue,
            };
            let tx = tx.clone();
            let gateway_ip = gateway_ip.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let n = match tokio::time::timeout(
                    std::time::Duration::from_secs(3),
                    stream.read(&mut buf),
                )
                .await
                {
                    Ok(Ok(n)) if n > 0 => n,
                    _ => return,
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("/");
                let host = req
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("host") {
                            Some(v.trim())
                        } else {
                            None
                        }
                    })
                    .unwrap_or("");

                if method.eq_ignore_ascii_case("GET") && path == "/audio/glitch_transition.mp3" {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
                        GLITCH_AUDIO.len()
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    let _ = stream.write_all(GLITCH_AUDIO).await;
                    let _ = stream.shutdown().await;
                    return;
                }

                let is_probe = matches!(
                    path,
                    "/generate_204"
                        | "/gen_204"
                        | "/hotspot-detect.html"
                        | "/ncsi.txt"
                        | "/connecttest.txt"
                        | "/canonical.html"
                        | "/redirect"
                );
                let host_matches_gateway = host.starts_with(&gateway_ip);

                if method.eq_ignore_ascii_case("GET") && (is_probe || (!host.is_empty() && !host_matches_gateway)) {
                    let redirect = format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://{}:{}/\r\nContent-Length: 0\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
                        gateway_ip, PORTAL_PORT
                    );
                    let _ = stream.write_all(redirect.as_bytes()).await;
                    let _ = stream.shutdown().await;
                    return;
                }

                let body_html = if method.eq_ignore_ascii_case("POST") && path.starts_with("/submit") {
                    let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
                    let (q1, q2) = parse_form_urlencoded(body);
                    let _ = tx.send(PortalSubmission {
                        client_ip: peer_addr.ip().to_string(),
                        answer_why: q1,
                        answer_pw_source: q2,
                    });
                    SUBMITTED_HTML
                } else {
                    PORTAL_HTML
                };

                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{}",
                    body_html.len(),
                    body_html
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    })
}

pub fn decode_url_component(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn parse_form_urlencoded(body: &str) -> (String, String) {
    let mut q1 = String::new();
    let mut q2 = String::new();
    for pair in body.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            let key = decode_url_component(k);
            let val = decode_url_component(v);
            match key.as_str() {
                "q1" => q1 = val,
                "q2" => q2 = val,
                _ => {}
            }
        }
    }
    (q1, q2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_url_component() {
        assert_eq!(decode_url_component("numpang+wifi%21"), "numpang wifi!");
        assert_eq!(decode_url_component("dari%20teman%3F"), "dari teman?");
    }

    #[test]
    fn test_parse_form_urlencoded() {
        let (q1, q2) = parse_form_urlencoded("q1=lagi+download+tugas&q2=dikasih+budi");
        assert_eq!(q1, "lagi download tugas");
        assert_eq!(q2, "dikasih budi");
    }
}
