//! The Menu key, the one between the right Alt and Ctrl of many keyboards:
//! it opens the context menu as Shift+F10 does
//! ([`Intent::ContextMenu`](crate::keys::Intent)).
//!
//! egui has no such key and drops the window system's event for it, so
//! [`run`] runs eframe's application behind a handler of its own that sees
//! every event first and notes this one; the window with the keyboard
//! [`taken`]s the note in its next frame.

use std::cell::OnceCell;
use std::rc::Rc;

use eframe::UserEvent;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::platform::run_on_demand::EventLoopExtRunOnDemand as _;
use winit::window::WindowId;

/// The Menu key was pressed and no window has acted on it yet.
#[derive(Clone, Copy)]
struct Pressed;

fn note() -> egui::Id {
    egui::Id::new("menu-key")
}

/// Whether the Menu key was pressed since the last frame. Only the window
/// that has the keyboard may ask.
pub(crate) fn taken(ctx: &egui::Context) -> bool {
    ctx.data_mut(|d| {
        let pressed = d.get_temp::<Pressed>(note()).is_some();
        d.remove::<Pressed>(note());
        pressed
    })
}

/// eframe's application, and the context its windows share once it is up.
struct Handler<'a> {
    app: eframe::EframeWinitApplication<'a>,
    ctx: Rc<OnceCell<egui::Context>>,
}

impl ApplicationHandler<UserEvent> for Handler<'_> {
    fn window_event(&mut self, on: &ActiveEventLoop, window: WindowId, event: WindowEvent) {
        if let WindowEvent::KeyboardInput {
            event: key,
            is_synthetic: false,
            ..
        } = &event
            && key.state.is_pressed()
            && !key.repeat
            && key.logical_key == Key::Named(NamedKey::ContextMenu)
            && let Some(ctx) = self.ctx.get()
        {
            ctx.data_mut(|d| d.insert_temp(note(), Pressed));
            ctx.request_repaint();
        }
        self.app.window_event(on, window, event);
    }

    fn resumed(&mut self, on: &ActiveEventLoop) {
        self.app.resumed(on);
    }

    fn new_events(&mut self, on: &ActiveEventLoop, cause: StartCause) {
        self.app.new_events(on, cause);
    }

    fn user_event(&mut self, on: &ActiveEventLoop, event: UserEvent) {
        self.app.user_event(on, event);
    }

    fn device_event(&mut self, on: &ActiveEventLoop, device: DeviceId, event: DeviceEvent) {
        self.app.device_event(on, device, event);
    }

    fn about_to_wait(&mut self, on: &ActiveEventLoop) {
        self.app.about_to_wait(on);
    }

    fn suspended(&mut self, on: &ActiveEventLoop) {
        self.app.suspended(on);
    }

    fn exiting(&mut self, on: &ActiveEventLoop) {
        self.app.exiting(on);
    }

    fn memory_warning(&mut self, on: &ActiveEventLoop) {
        self.app.memory_warning(on);
    }
}

/// `eframe::run_native` with the Menu key: runs the application `create`
/// makes until its window closes.
///
/// # Errors
///
/// The event loop's own, and that no window came up. eframe keeps the
/// reason for the latter to itself on this path and logs it.
pub(crate) fn run<'a>(
    title: &str,
    options: eframe::NativeOptions,
    create: eframe::AppCreator<'a>,
) -> eframe::Result {
    // Never dropped, as eframe keeps its own: what a window gave out, a
    // display connection to the clipboard say, may outlive the window.
    let event_loop: &mut EventLoop<UserEvent> =
        Box::leak(Box::new(EventLoop::with_user_event().build()?));
    let ctx = Rc::new(OnceCell::new());
    let shared = Rc::clone(&ctx);
    let create: eframe::AppCreator<'a> = Box::new(move |cc| {
        let app = create(cc)?;
        let _ = shared.set(cc.egui_ctx.clone());
        Ok(app)
    });
    let mut handler = Handler {
        app: eframe::create_native(title, options, create, event_loop),
        ctx,
    };
    event_loop.run_app_on_demand(&mut handler)?;
    if handler.ctx.get().is_none() {
        return Err(eframe::Error::AppCreation(
            "the window or its renderer could not be set up; the log says why".into(),
        ));
    }
    Ok(())
}
