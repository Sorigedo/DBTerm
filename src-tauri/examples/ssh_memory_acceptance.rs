//! Run only with a disposable fixture; no normal application startup or saved state.
#![allow(dead_code, unused_imports)]
static EXIT_CONFIRMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[path = "../src/commands/mod.rs"]
mod commands;
#[path = "../src/connection_import.rs"]
mod connection_import;
#[path = "../src/db_tunnel.rs"]
mod db_tunnel;
#[path = "../src/keychain.rs"]
mod keychain;
#[path = "../src/models.rs"]
mod models;
#[path = "../src/pty.rs"]
mod pty;
#[path = "../src/ssh/mod.rs"]
mod ssh;
#[path = "../src/storage.rs"]
mod storage;
#[path = "../src/tester.rs"]
mod tester;
#[path = "../src/tracing_utils.rs"]
mod tracing_utils;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use tauri::Manager;
struct Fixture {
    port: u16,
    live: Arc<AtomicUsize>,
    bytes: Arc<AtomicUsize>,
}
struct Peer {
    live: Arc<AtomicUsize>,
    bytes: Arc<AtomicUsize>,
    pending: Vec<u8>,
    tasks: tokio::task::JoinSet<()>,
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}
impl russh::server::Handler for Peer {
    type Error = russh::Error;
    async fn auth_none(&mut self, _: &str) -> Result<russh::server::Auth, Self::Error> {
        Ok(russh::server::Auth::Accept)
    }
    async fn channel_open_session(
        &mut self,
        _: russh::Channel<russh::server::Msg>,
        reply: russh::server::ChannelOpenHandle,
        _: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }
    async fn pty_request(
        &mut self,
        id: russh::ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        s: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        s.channel_success(id)?;
        Ok(())
    }
    async fn shell_request(
        &mut self,
        id: russh::ChannelId,
        s: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        s.channel_success(id)?;
        s.data(id, b"fixture@loopback:~$ ".to_vec())?;
        Ok(())
    }
    async fn data(
        &mut self,
        id: russh::ChannelId,
        data: &[u8],
        s: &mut russh::server::Session,
    ) -> Result<(), Self::Error> {
        self.pending.extend_from_slice(data);
        while let Some(end) = self.pending.iter().position(|b| *b == b'\r' || *b == b'\n') {
            let command = String::from_utf8_lossy(&self.pending.drain(..=end).collect::<Vec<_>>())
                .trim()
                .to_owned();
            if command == "stream" {
                let h = s.handle();
                let bytes = self.bytes.clone();
                self.tasks.spawn(async move {
                    for index in 0..4096 {
                        let mut chunk = format!("\r\nBLOCK-{index:05} ").into_bytes();
                        chunk.resize(16380, b'x');
                        chunk.extend_from_slice(b"\r\n");
                        let count = chunk.len();
                        if h.data(id, chunk).await.is_err() {
                            return;
                        }
                        bytes.fetch_add(count, Ordering::SeqCst);
                        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                    }
                    let _ = h
                        .data(id, b"\r\nSTREAM-DONE\r\nfixture@loopback:~$ ".to_vec())
                        .await;
                });
            } else {
                s.data(
                    id,
                    format!("\r\nREPLY:{command}\r\nfixture@loopback:~$ ").into_bytes(),
                )?;
            }
        }
        Ok(())
    }
}
#[tauri::command]
async fn fixture_connect(
    session_id: String,
    run_id: String,
    app: tauri::AppHandle,
    fixture: tauri::State<'_, Fixture>,
    state: tauri::State<'_, ssh::SshState>,
) -> Result<String, String> {
    let config = models::ConnConfig {
        id: "fixture-memory-only".into(),
        name: "isolated".into(),
        conn_type: models::ConnType::Ssh,
        host: Some("127.0.0.1".into()),
        port: Some(fixture.port),
        username: Some("fixture".into()),
        database: None,
        file_path: None,
        ssh_key_path: None,
        use_ssl: false,
        created_at: 0,
        updated_at: 0,
        color: None,
        extra_json: Some(
            r#"{"authType":"none","hostKeyPolicy":"skip","heartbeatInterval":0}"#.into(),
        ),
        read_only: None,
        env_label: None,
    };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    state.lock().unwrap().insert(
        session_id.clone(),
        ssh::SshHandle {
            tx,
            run_id: run_id.clone(),
            conn_id: config.id.clone(),
        },
    );
    let state = state.inner().clone();
    let run = run_id.clone();
    tokio::spawn(async move {
        ssh::run_session(session_id.clone(), run, config, None, rx, app).await;
        state.lock().unwrap().remove(&session_id);
    });
    Ok(run_id)
}
#[tauri::command]
fn fixture_stats(
    fixture: tauri::State<'_, Fixture>,
    state: tauri::State<'_, ssh::SshState>,
) -> serde_json::Value {
    serde_json::json!({"peers":fixture.live.load(Ordering::SeqCst),"bytesSent":fixture.bytes.load(Ordering::SeqCst),"sessions":state.lock().unwrap().len()})
}
#[tauri::command]
fn acceptance_progress(message: String) {
    eprintln!("probe: {message}");
}
#[tauri::command]
fn acceptance_result(result: serde_json::Value, app: tauri::AppHandle) {
    eprintln!("receipt: {result}");
    app.exit(if result["ok"] == true { 0 } else { 1 });
}
fn main() {
    let url = std::env::var("DBTERM_SSH_FIXTURE_URL").expect("explicit fixture URL");
    assert!(url.starts_with("http://127.0.0.1:"));
    let mut context = tauri::generate_context!();
    context.config_mut().build.dev_url = Some(url.parse().unwrap());
    context.config_mut().identifier = "com.dbterm.acceptance.sshmemory".into();
    tauri::Builder::default().setup(|app|{
  app.manage(Arc::new(Mutex::new(HashMap::new())) as ssh::SshState);
  let fixture=tauri::async_runtime::block_on(async{let listener=tokio::net::TcpListener::bind(("127.0.0.1",0)).await.unwrap();let port=listener.local_addr().unwrap().port();let live=Arc::new(AtomicUsize::new(0));let bytes=Arc::new(AtomicUsize::new(0));let l=live.clone();let b=bytes.clone();
   tokio::spawn(async move{let config=Arc::new(russh::server::Config{keys:vec![russh::keys::PrivateKey::random(&mut russh::keys::key::safe_rng(),russh::keys::Algorithm::Ed25519).unwrap()],auth_rejection_time:std::time::Duration::ZERO,..Default::default()});let mut peers=tokio::task::JoinSet::new();loop{tokio::select!{accepted=listener.accept()=>{let(tcp,_)=accepted.unwrap();l.fetch_add(1,Ordering::SeqCst);let peer=Peer{live:l.clone(),bytes:b.clone(),pending:Vec::new(),tasks:tokio::task::JoinSet::new()};let config=config.clone();peers.spawn(async move{if let Ok(session)=russh::server::run_stream(config,tcp,peer).await{let _=session.await;}});},_=peers.join_next(),if !peers.is_empty()=>{}}}});Fixture{port,live,bytes}});
  app.manage(fixture);Ok(())
 }).on_page_load(|webview,payload|{eprintln!("fixture page {:?}: {}",payload.event(),payload.url());if payload.event()==tauri::webview::PageLoadEvent::Finished{let _=webview.eval("window.addEventListener('error',e=>window.__TAURI_INTERNALS__.invoke('acceptance_progress',{message:'page error '+e.message}));window.addEventListener('unhandledrejection',e=>window.__TAURI_INTERNALS__.invoke('acceptance_progress',{message:'rejection '+String(e.reason)}));window.__TAURI_INTERNALS__.invoke('acceptance_progress',{message:'page loaded '+document.title+' '+document.body.innerText.slice(0,160)});");}}).invoke_handler(tauri::generate_handler![fixture_connect,fixture_stats,commands::ssh::ssh_session_runid,
            commands::ssh::write_to_ssh,commands::ssh::resize_pty,commands::ssh::disconnect_ssh,acceptance_progress,acceptance_result]).run(context).unwrap();
}
