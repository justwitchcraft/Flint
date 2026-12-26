//! Background blur through the Wayland `ext-background-effect` protocol, used by desktops such as
//! niri. winit only speaks the older KDE protocol, which `set_blur` on its window still covers.

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_compositor::WlCompositor, wl_region::WlRegion, wl_registry::WlRegistry,
    wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};

struct State;

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(State: ignore ExtBackgroundEffectManagerV1);
delegate_noop!(State: ignore ExtBackgroundEffectSurfaceV1);
delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore WlRegion);

pub struct Blur {
    connection: Connection,
    queue: EventQueue<State>,
    compositor: WlCompositor,
    effect: ExtBackgroundEffectSurfaceV1,
}

impl Blur {
    /// Returns `None` outside Wayland or when the desktop does not offer the protocol.
    /// The result must not be used after the window is gone.
    pub fn new(window: &(impl HasWindowHandle + HasDisplayHandle)) -> Option<Self> {
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
            return None;
        };
        let RawWindowHandle::Wayland(surface) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // Safety: both pointers come from the live window, and events use a queue of our own.
        let connection = Connection::from_backend(unsafe {
            Backend::from_foreign_display(display.display.as_ptr().cast())
        });
        let id = unsafe {
            ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()).ok()?
        };
        let surface = WlSurface::from_id(&connection, id).ok()?;
        let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
        let handle = queue.handle();
        let manager: ExtBackgroundEffectManagerV1 = globals.bind(&handle, 1..=1, ()).ok()?;
        let compositor: WlCompositor = globals.bind(&handle, 1..=1, ()).ok()?;
        let effect = manager.get_background_effect(&surface, &handle, ());
        manager.destroy();
        Some(Self { connection, queue, compositor, effect })
    }

    /// Takes effect with the next painted frame.
    pub fn set(&mut self, on: bool) {
        if on {
            let region = self.compositor.create_region(&self.queue.handle(), ());
            // The desktop clips this to the window, so it never needs updating.
            region.add(0, 0, i32::MAX, i32::MAX);
            self.effect.set_blur_region(Some(&region));
            region.destroy();
        } else {
            self.effect.set_blur_region(None);
        }
        let _ = self.connection.flush();
        let _ = self.queue.dispatch_pending(&mut State);
    }
}
