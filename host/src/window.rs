//! Window loop for the host process. It runs on the main thread, as macOS requires.

use std::collections::HashMap;

use tao::{
    dpi::{LogicalSize, PhysicalPosition},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopWindowTarget},
    platform::run_return::EventLoopExtRunReturn,
    window::{Window, WindowBuilder, WindowId},
};
use wry::{WebView, WebViewBuilder};

use crate::protocol::{HostCommand, HostEvent, WindowOptions};

struct WindowEntry {
    id: u32,
    // Declared before `window` so the WebView drops while the window handle is still valid.
    webview: WebView,
    window: Window,
}

/// Handles commands until `HostCommand::Quit` arrives, then returns.
///
/// Send commands through a proxy made with `event_loop.create_proxy()`.
pub fn run(event_loop: &mut EventLoop<HostCommand>, mut emit: impl FnMut(HostEvent)) {
    let mut windows: HashMap<WindowId, WindowEntry> = HashMap::new();

    event_loop.run_return(|event, target, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::UserEvent(command) => match command {
                HostCommand::Create {
                    id,
                    url,
                    title,
                    init_script,
                    options,
                } => match create_window(target, id, url, title, init_script, options) {
                    Ok(entry) => {
                        windows.insert(entry.window.id(), entry);
                        emit(HostEvent::Created { id });
                    }
                    Err(message) => emit(HostEvent::Error { id, message }),
                },
                HostCommand::Show { id } => {
                    if let Some(entry) = find(&windows, id) {
                        entry.window.set_visible(true);
                    }
                }
                HostCommand::Close { id } => {
                    if let Some(window_id) = find(&windows, id).map(|entry| entry.window.id()) {
                        windows.remove(&window_id);
                        emit(HostEvent::Closed { id });
                    }
                }
                HostCommand::Reload { id } => {
                    if let Some(entry) = find(&windows, id) {
                        // Not an `Error` event: the app treats that as the window being gone.
                        if let Err(e) = entry.webview.reload() {
                            eprintln!("lepton-host: failed to reload window {id}: {e}");
                        }
                    }
                }
                HostCommand::OpenDevTools { id } => {
                    if let Some(entry) = find(&windows, id) {
                        entry.webview.open_devtools();
                    }
                }
                HostCommand::Quit => {
                    for (_, entry) in windows.drain() {
                        emit(HostEvent::Closed { id: entry.id });
                    }
                    *control_flow = ControlFlow::Exit;
                }
            },
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some(entry) = windows.remove(&window_id) {
                    emit(HostEvent::Closed { id: entry.id });
                }
            }
            _ => {}
        }
    });
}

fn find(windows: &HashMap<WindowId, WindowEntry>, id: u32) -> Option<&WindowEntry> {
    windows.values().find(|entry| entry.id == id)
}

fn create_window(
    target: &EventLoopWindowTarget<HostCommand>,
    id: u32,
    url: String,
    title: String,
    init_script: Option<String>,
    options: WindowOptions,
) -> Result<WindowEntry, String> {
    let mut window_builder = WindowBuilder::new()
        .with_title(title)
        .with_visible(options.visible)
        .with_decorations(options.decorations);

    if let (Some(width), Some(height)) = (options.width, options.height) {
        window_builder = window_builder.with_inner_size(LogicalSize::new(width, height));
    }

    let window = window_builder
        .build(target)
        .map_err(|e| format!("failed to create window: {e}"))?;

    if options.center {
        center(&window);
    }

    let mut webview_builder = WebViewBuilder::new().with_url(url);

    if let Some(script) = init_script {
        webview_builder = webview_builder.with_initialization_script(script);
    }
    if let Some([r, g, b, a]) = options.background_color {
        webview_builder = webview_builder.with_background_color((r, g, b, a));
    }
    if options.dev_tools.unwrap_or(false) {
        webview_builder = webview_builder.with_devtools(true);
    }

    let webview = webview_builder
        .build(&window)
        .map_err(|e| format!("failed to create webview: {e}"))?;

    Ok(WindowEntry {
        id,
        webview,
        window,
    })
}

fn center(window: &Window) {
    if let Some(monitor) = window.current_monitor() {
        let screen = monitor.size();
        let size = window.outer_size();
        let x = screen.width.saturating_sub(size.width) / 2;
        let y = screen.height.saturating_sub(size.height) / 2;
        window.set_outer_position(PhysicalPosition::new(x, y));
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use tao::{event_loop::EventLoopBuilder, platform::windows::EventLoopBuilderExtWindows};

    /// Needs a desktop session and WebView2, so it only runs when asked for.
    #[test]
    #[ignore = "opens a real window"]
    fn creates_and_closes_a_window() {
        let mut event_loop = EventLoopBuilder::<HostCommand>::with_user_event()
            .with_any_thread(true)
            .build();
        let proxy = event_loop.create_proxy();

        let create = HostCommand::Create {
            id: 7,
            url: "about:blank".to_string(),
            title: "lepton-host test".to_string(),
            init_script: None,
            options: WindowOptions {
                visible: false,
                decorations: true,
                center: true,
                width: Some(400),
                height: Some(300),
                background_color: None,
                dev_tools: None,
            },
        };
        assert!(proxy.send_event(create).is_ok());
        assert!(proxy.send_event(HostCommand::Quit).is_ok());

        let mut events = Vec::new();
        run(&mut event_loop, |event| events.push(event));

        assert_eq!(
            events,
            [HostEvent::Created { id: 7 }, HostEvent::Closed { id: 7 }],
        );
    }
}
