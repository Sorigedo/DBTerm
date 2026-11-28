use super::*;
use russh::server::{Auth, Session};
use std::time::Duration;

struct TestServer;
impl russh::server::Handler for TestServer {
    type Error = russh::Error;
    async fn auth_password(&mut self, _: &str, _: &str) -> Result<Auth, Self::Error> { Ok(Auth::Accept) }
    async fn channel_open_direct_tcpip(&mut self, _: russh::Channel<russh::server::Msg>, _: &str, _: u32, _: &str, _: u32, reply: russh::server::ChannelOpenHandle, _: &mut Session) -> Result<(), Self::Error> {
        reply.accept().await; Ok(())
    }
    async fn data(&mut self, channel: russh::ChannelId, data: &[u8], session: &mut Session) -> Result<(), Self::Error> {
        session.data(channel, data.to_vec()); Ok(())
    }
}

async fn assert_forward_cleanup(dynamic: bool) {
    let ssh_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let ssh_port = ssh_listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (tcp, _) = ssh_listener.accept().await.unwrap();
        let config = Arc::new(russh::server::Config {
            keys: vec![russh::keys::PrivateKey::random(&mut russh::keys::key::safe_rng(), russh::keys::Algorithm::Ed25519).unwrap()],
            auth_rejection_time: Duration::ZERO,
            ..Default::default()
        });
        let session = russh::server::run_stream(config, tcp, TestServer).await.unwrap();
        let _ = session.await;
    });
    let config = serde_json::from_value(serde_json::json!({
        "id": format!("tunnel-lifecycle-{ssh_port}"), "name":"isolated", "type":"ssh",
        "host":"127.0.0.1", "port":ssh_port, "username":"audit", "useSsl":false,
        "createdAt":0, "updatedAt":0,
        "extraJson":serde_json::json!({"hostKeyPolicy":"skip","authType":"password","heartbeatInterval":0}).to_string()
    })).unwrap();
    let (handle, _) = super::super::connect_and_auth(&config, Some("test-only"), None).await.unwrap();
    let reserved = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = reserved.local_addr().unwrap().port(); drop(reserved);
    let tunnel = SshTunnel { bind_ip:"127.0.0.1".into(), bind_port:port, target_ip:"127.0.0.1".into(), target_port:9, ..Default::default() };
    let forward = tokio::spawn(async move {
        if dynamic { run_dynamic_forward(Arc::new(handle), tunnel).await; }
        else { run_local_forward(Arc::new(handle), tunnel).await; }
    });
    let mut tcp = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(tcp) = TcpStream::connect(("127.0.0.1", port)).await { break tcp; }
            tokio::task::yield_now().await;
        }
    }).await.unwrap();
    if dynamic {
        tcp.write_all(&[5, 1, 0]).await.unwrap();
        let mut response = [0; 2]; tcp.read_exact(&mut response).await.unwrap();
        assert_eq!(response, [5, 0]);
    } else {
        tcp.write_all(b"still forwarded").await.unwrap();
        let mut response = [0; 15];
        tokio::time::timeout(Duration::from_secs(3), tcp.read_exact(&mut response)).await.unwrap().unwrap();
        assert_eq!(&response, b"still forwarded");
    }
    forward.abort(); let _ = forward.await;
    let mut byte = [0];
    let closed = tokio::time::timeout(Duration::from_secs(1), tcp.read(&mut byte)).await;
    let port_released = TcpListener::bind(("127.0.0.1", port)).await.is_ok();
    drop(tcp); server.abort(); let _ = server.await;
    assert!(port_released, "closed tunnel kept its listening socket");
    assert!(matches!(closed, Ok(Ok(0)) | Ok(Err(_))), "closed tunnel retained accepted connection/SSH handle: {closed:?}");
}

#[tokio::test]
async fn cancelled_socks_tunnel_releases_pending_handshake() { assert_forward_cleanup(true).await; }
#[tokio::test]
async fn cancelled_local_tunnel_releases_active_forward() { assert_forward_cleanup(false).await; }
