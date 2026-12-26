use crate::{
    api::Api,
    manager::{Input, Manager},
    storage::Store,
    windows,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    env, fs,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::windows::IconExtWindows,
    window::{Icon, Theme, WindowBuilder},
};
use wry::{DragDropEvent, WebContext, WebViewBuilder};

fn page() -> Result<String> {
    let mut nonce = [0; 18];
    getrandom::fill(&mut nonce).map_err(|_| anyhow::anyhow!("Ошибка инициализации окна"))?;
    let nonce = STANDARD.encode(nonce);
    let policy = format!(
        r#"<head><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'nonce-{nonce}'; style-src 'unsafe-inline'; img-src data: https://exp.brmm.ovh; base-uri 'none'; form-action 'none'; object-src 'none'">"#
    );
    let html = include_str!("../ui/index.html")
        .replace("<head>", &policy)
        .replace("/*STYLE*/", include_str!("../ui/style.css"))
        .replace("<script>", &format!(r#"<script nonce="{nonce}">"#))
        .replace("/*SCRIPT*/", include_str!("../ui/app.js"))
        .replace(
            "__HERO__",
            &format!(
                "data:image/jpeg;base64,{}",
                STANDARD.encode(include_bytes!("../assets/background.jpg"))
            ),
        )
        .replace(
            "__SUNSET__",
            &format!(
                "data:image/webp;base64,{}",
                STANDARD.encode(include_bytes!("../assets/Discovery.webp"))
            ),
        );
    ensure!(html.len() < 1_950_000, "Страница превышает лимит WebView2");
    Ok(html)
}

enum Msg {
    Script(String),
    Done(Value),
}
pub fn start() -> Result<()> {
    let root = PathBuf::from(env::var_os("APPDATA").context("Не найдена AppData")?).join("BRMM");
    let store = Store::open(root.clone())?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("rust.lock"))?;
    if let Some(uri) = env::args().nth(1).filter(|s| s.starts_with("brmm://")) {
        ensure!(
            lock.try_lock().is_err(),
            "Сначала начните вход из приложения"
        );
        return windows::forward(&store, &uri);
    }
    lock.try_lock().context("BRMM уже запущен")?;
    let local = PathBuf::from(env::var_os("LOCALAPPDATA").context("Нет локальной AppData")?)
        .join("BRMM/Rust");
    fs::create_dir_all(&local)?;
    let icon = local.join("brmm.ico");
    if !icon.exists() {
        fs::write(&icon, include_bytes!("../assets/brmm.ico"))?
    }
    let manager = Arc::new(Manager {
        store,
        api: Api::new()?,
        scan: Default::default(),
    });
    let event_loop = EventLoopBuilder::<Msg>::with_user_event().build();
    let initial = event_loop
        .primary_monitor()
        .map(|monitor| {
            let size = monitor.size().to_logical::<f64>(monitor.scale_factor());
            LogicalSize::new(
                (size.width - 64.).clamp(900., 1280.),
                (size.height - 110.).clamp(610., 820.),
            )
        })
        .unwrap_or(LogicalSize::new(1100., 700.));
    let window = WindowBuilder::new()
        .with_title("BRMM  ·  Brick Rigs")
        .with_theme(Some(Theme::Dark))
        .with_window_icon(Icon::from_path(icon, None).ok())
        .with_inner_size(initial)
        .with_min_inner_size(LogicalSize::new(900, 610))
        .build(&event_loop)?;
    let mut ctx = WebContext::new(Some(local.join("WebView2")));
    let proxy = event_loop.create_proxy();
    let drag_proxy = proxy.clone();
    let input = Arc::new(Input::default());
    let state = input.clone();
    let drag = state.clone();
    let active = Arc::new(AtomicBool::new(false));
    let busy = active.clone();
    let refreshing = Arc::new(AtomicBool::new(false));
    let initial_document = std::cell::Cell::new(true);
    let view = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_background_color((15, 17, 21, 255))
        .with_devtools(false)
        // NavigateToString can report a data: URI while the document origin is about:blank.
        .with_navigation_handler(move |s| {
            s == "about:blank"
                || (s.starts_with("data:text/html") && initial_document.replace(false))
        })
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_drag_drop_handler(move |event| {
            let js = match event {
                DragDropEvent::Enter { .. } => "window.brmmDrag?.(true)".to_owned(),
                DragDropEvent::Drop { paths, .. } => {
                    let count = paths.len();
                    *drag.dropped.lock().unwrap() = paths;
                    format!("window.brmmDrag?.(false);window.brmmDrop?.({count})")
                }
                DragDropEvent::Leave => "window.brmmDrag?.(false)".to_owned(),
                _ => return true,
            };
            let _ = drag_proxy.send_event(Msg::Script(js));
            true
        })
        .with_ipc_handler(move |r| {
            let Ok(q) = serde_json::from_str::<Value>(r.body()) else {
                return;
            };
            let Some(id) = q["id"].as_u64() else { return };
            if q["cmd"] == "cancelLogin" {
                state.cancelled.store(true, Ordering::SeqCst);
                let _ = proxy.send_event(Msg::Done(json!({"id":id,"data":true})));
                return;
            }
            // Network refresh is independent. Only one operation may edit local data.
            let flag = if q["cmd"] == "refresh" {
                refreshing.clone()
            } else {
                busy.clone()
            };
            if flag.swap(true, Ordering::SeqCst) {
                let _ = proxy.send_event(Msg::Done(
                    json!({"id":id,"error":"Дождитесь завершения текущей операции"}),
                ));
                return;
            }
            if q["cmd"] == "browser" {
                state.cancelled.store(false, Ordering::SeqCst)
            }
            let (manager, proxy, state) = (manager.clone(), proxy.clone(), state.clone());
            thread::spawn(move || {
                let report = |s: &str| {
                    let event = json!({"id":id,"progress":s});
                    let _ = proxy.send_event(Msg::Script(format!("window.receive({event})")));
                };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    manager.handle(&q, &state, &report)
                }));
                let msg = match result {
                    Ok(Ok(data)) => json!({"id":id,"data":data}),
                    Ok(Err(e)) => json!({"id":id,"error":format!("{e:#}")}),
                    Err(_) => json!({"id":id,"error":"Не удалось завершить операцию"}),
                };
                flag.store(false, Ordering::SeqCst);
                let _ = proxy.send_event(Msg::Done(msg));
            });
        })
        .with_html(page()?)
        .build(&window)
        .context(
            "Не удалось создать окно. Проверьте, установлен ли Microsoft Edge WebView2 Runtime.",
        )?;
    let mut closing = false;
    event_loop.run(move |event, _, flow| {
        let _lifetime = (&lock, &window, &ctx);
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Msg::Script(js)) => {
                let _ = view.evaluate_script(&js);
            }
            Event::UserEvent(Msg::Done(reply)) => {
                if closing && !active.load(Ordering::SeqCst) {
                    *flow = ControlFlow::Exit
                } else {
                    let _ = view.evaluate_script(&format!("window.receive({reply})"));
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if active.load(Ordering::SeqCst) {
                    closing = true;
                    input.cancelled.store(true, Ordering::SeqCst);
                    window.set_title("BRMM  ·  Закрытие после завершения операции");
                } else {
                    *flow = ControlFlow::Exit
                }
            }
            _ => (),
        }
    })
}
