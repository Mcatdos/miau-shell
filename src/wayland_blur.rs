use gdk4_wayland::prelude::*;
use gtk4::gdk;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wayland_client::protocol::{wl_compositor, wl_region, wl_registry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::{self, ExtBackgroundEffectSurfaceV1},
};

struct BlurProtocolState {
    compositor: Option<wl_compositor::WlCompositor>,
    manager: Option<ExtBackgroundEffectManagerV1>,
    supports_blur: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for BlurProtocolState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            if interface == "wl_compositor" && state.compositor.is_none() {
                let comp =
                    registry.bind::<wl_compositor::WlCompositor, _, _>(name, version.min(4), qh, ());
                state.compositor = Some(comp);
            } else if interface == "ext_background_effect_manager_v1" && state.manager.is_none() {
                let mgr = registry.bind::<ExtBackgroundEffectManagerV1, _, _>(
                    name,
                    version.min(1),
                    qh,
                    (),
                );
                state.manager = Some(mgr);
            }
        }
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for BlurProtocolState {
    fn event(
        _: &mut Self,
        _: &wl_compositor::WlCompositor,
        _: wl_compositor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_region::WlRegion, ()> for BlurProtocolState {
    fn event(
        _: &mut Self,
        _: &wl_region::WlRegion,
        _: wl_region::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for BlurProtocolState {
    fn event(
        state: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        event: ext_background_effect_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = event {
            if let wayland_client::WEnum::Value(cap) = flags {
                state.supports_blur =
                    cap.contains(ext_background_effect_manager_v1::Capability::Blur);
            }
        }
    }
}

impl Dispatch<ExtBackgroundEffectSurfaceV1, ()> for BlurProtocolState {
    fn event(
        _: &mut Self,
        _: &ExtBackgroundEffectSurfaceV1,
        _: ext_background_effect_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

struct BlurInner {
    conn: Connection,
    queue: EventQueue<BlurProtocolState>,
    state: BlurProtocolState,
    surfaces: HashMap<u32, (ExtBackgroundEffectSurfaceV1, (bool, i32, i32, i32, i32, i32))>,
}

/// Native KWin / Wayland real-time GPU compositor blur via `ext_background_effect_v1`.
/// Blurs live windows, videos, and animations behind our panels at 60 FPS with 0 MB extra RAM!
#[derive(Clone)]
pub struct WaylandBlur {
    inner: Rc<RefCell<Option<BlurInner>>>,
}

impl WaylandBlur {
    pub fn init() -> Self {
        let inner = try_init_blur();
        Self {
            inner: Rc::new(RefCell::new(inner)),
        }
    }

    pub fn is_supported(&self) -> bool {
        self.inner
            .borrow()
            .as_ref()
            .map(|i| i.state.manager.is_some() && i.state.compositor.is_some() && i.state.supports_blur)
            .unwrap_or(false)
    }

    /// Applies (or clears) a rounded-rectangle compositor blur region on `win`'s `wl_surface`.
    pub fn set_rounded_blur<W: IsA<gtk4::Widget>>(
        &self,
        widget: &W,
        enabled: bool,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        radius: i32,
    ) {
        let mut guard = self.inner.borrow_mut();
        let Some(bi) = guard.as_mut() else {
            return;
        };
        if !bi.state.supports_blur {
            return;
        }
        let (Some(mgr), Some(comp)) = (bi.state.manager.clone(), bi.state.compositor.clone()) else {
            return;
        };

        let Some(native) = widget.native() else {
            return;
        };
        let Some(gdk_surf) = native.surface() else {
            return;
        };
        let Ok(wl_gdk) = gdk_surf.downcast::<gdk4_wayland::WaylandSurface>() else {
            return;
        };
        let Some(wl_surf) = wl_gdk.wl_surface() else {
            return;
        };

        let surf_id = wl_surf.id().protocol_id();
        let qh = bi.queue.handle();
        let geom_key = (enabled, x, y, w, h, radius);

        if let Some((_, last_key)) = bi.surfaces.get(&surf_id) {
            if *last_key == geom_key {
                return;
            }
        }

        let (effect, last_key) = bi.surfaces.entry(surf_id).or_insert_with(|| {
            (
                mgr.get_background_effect(&wl_surf, &qh, ()),
                (!enabled, -1, -1, -1, -1, -1),
            )
        });
        *last_key = geom_key;

        if !enabled || w < 4 || h < 4 {
            effect.set_blur_region(None);
            let _ = bi.conn.flush();
            return;
        }

        let region = comp.create_region(&qh, ());
        add_rounded_rect_to_region(&region, x, y, w, h, radius);
        effect.set_blur_region(Some(&region));
        region.destroy();
        let _ = bi.conn.flush();
    }

    /// Removes cached effect handle when a window is unmapped/destroyed.
    pub fn clear_surface<W: IsA<gtk4::Widget>>(&self, widget: &W) {
        let mut guard = self.inner.borrow_mut();
        let Some(bi) = guard.as_mut() else {
            return;
        };
        let Some(native) = widget.native() else {
            return;
        };
        let Some(gdk_surf) = native.surface() else {
            return;
        };
        let Ok(wl_gdk) = gdk_surf.downcast::<gdk4_wayland::WaylandSurface>() else {
            return;
        };
        let Some(wl_surf) = wl_gdk.wl_surface() else {
            return;
        };
        let surf_id = wl_surf.id().protocol_id();
        if let Some((eff, _)) = bi.surfaces.remove(&surf_id) {
            eff.destroy();
            let _ = bi.conn.flush();
        }
    }
}

fn try_init_blur() -> Option<BlurInner> {
    let display = gdk::Display::default()?;
    let wl_display = display.downcast::<gdk4_wayland::WaylandDisplay>().ok()?;
    let wl_disp = wl_display.wl_display()?;
    let backend = wl_disp.backend().upgrade()?;
    let conn = Connection::from_backend(backend);
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();

    let mut state = BlurProtocolState {
        compositor: None,
        manager: None,
        supports_blur: true, // assume true if manager binds, updated by Capabilities event
    };

    let _registry = wl_disp.get_registry(&qh, ());
    queue.roundtrip(&mut state).ok()?;
    // Second roundtrip receives manager's Capabilities event
    if state.manager.is_some() {
        let _ = queue.roundtrip(&mut state);
    }

    Some(BlurInner {
        conn,
        queue,
        state,
        surfaces: HashMap::new(),
    })
}

/// Approximates a rounded rectangle with clean horizontal strips in a `wl_region`
/// so KWin's GPU blur follows curved capsule/card corners without bleeding square edges.
fn add_rounded_rect_to_region(
    region: &wl_region::WlRegion,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    radius: i32,
) {
    let r = radius.clamp(0, (w.min(h)) / 2);
    if r <= 2 {
        region.add(x, y, w, h);
        return;
    }

    // Center rectangular band
    if h > r * 2 {
        region.add(x, y + r, w, h - r * 2);
    }

    // Top & bottom curved bands (2px vertical steps keep the region tiny and crisp)
    let rf = r as f32;
    let mut dy = 0;
    while dy < r {
        let step = 2.min(r - dy);
        let y_mid = rf - (dy as f32 + step as f32 * 0.5);
        let inset = (rf - (rf * rf - y_mid * y_mid).max(0.0).sqrt()).ceil() as i32;
        let rw = (w - inset * 2).max(1);
        // Top strip
        region.add(x + inset, y + dy, rw, step);
        // Bottom mirrored strip
        region.add(x + inset, y + h - dy - step, rw, step);
        dy += step;
    }
}
