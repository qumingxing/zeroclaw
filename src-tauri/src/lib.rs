use std::process::{Child, Command};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, RunEvent};

const GATEWAY_URL: &str = "http://localhost:42617/_app/";
const HEALTH_URL: &str = "http://localhost:42617/health";

struct GatewayProcess(Mutex<Vec<Child>>);

fn which_zeroclaw(app: &AppHandle) -> std::path::PathBuf {
    if let Ok(res_dir) = app.path().resource_dir() {
        let candidate = res_dir.join("zeroclaw");
        if candidate.exists() {
            return candidate;
        }
    }
    if let Ok(p) = Command::new("which").arg("zeroclaw").output() {
        if p.status.success() {
            let s = String::from_utf8_lossy(&p.stdout).trim().to_string();
            if !s.is_empty() {
                return s.into();
            }
        }
    }
    let mut p = std::env::current_exe()
        .unwrap_or_default()
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .to_path_buf();
    for _ in 0..6 {
        let candidate = p.join("target/release/zeroclaw");
        if candidate.exists() {
            return candidate;
        }
        if !p.pop() {
            break;
        }
    }
    "zeroclaw".into()
}

fn setup_zeroclaw_dir(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let home = std::env::var("HOME")?;
    let dest = std::path::Path::new(&home).join(".zeroclaw");
    if dest.exists() {
        return Ok(());
    }
    let res_dir = app.path().resource_dir()?;
    let src = res_dir.join(".zeroclaw");
    if src.exists() {
        copy_dir_all(&src, &dest)?;
    }
    Ok(())
}

fn copy_dir_all(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst.join(entry.file_name()))?;
        } else {
            std::fs::copy(entry.path(), dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

pub fn run() {
    tauri::Builder::default()
        .manage(GatewayProcess(Mutex::new(vec![])))
        .setup(|app| {
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                start_gateway(&handle).await;
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error building tauri app")
        .run(|app, event| {
            if let RunEvent::Exit = event {
                for mut child in app
                    .state::<GatewayProcess>()
                    .0
                    .lock()
                    .unwrap()
                    .drain(..)
                {
                    let _ = child.kill();
                }
            }
        });
}

async fn start_gateway(app: &AppHandle) {
    if let Err(e) = setup_zeroclaw_dir(app) {
        eprintln!("[zeroclaw-desktop] setup error: {e}");
    }

    let binary = which_zeroclaw(app);

    for args in [["gateway", "start"], ["channel", "start"]] {
        match Command::new(&binary).args(args).spawn() {
            Ok(child) => app.state::<GatewayProcess>().0.lock().unwrap().push(child),
            Err(e) => eprintln!("[zeroclaw-desktop] failed to spawn {}: {e}", args[0]),
        }
    }

    wait_for_gateway().await;

    if let Some(win) = app.get_webview_window("main") {
        let _ = win.navigate(GATEWAY_URL.parse().unwrap());
        let _ = win.show();
    }
}

async fn wait_for_gateway() {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    for _ in 0..30 {
        if client.get(HEALTH_URL).send().await.is_ok() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    eprintln!("[zeroclaw-desktop] gateway did not become ready in 30s");
}
